//! Reads characters the way a person reads them.
//!
//! Spacing, punctuation, invisible characters, emoji, case and accents do not
//! count, and lookalike letters count as the letter they imitate.
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Stands for a picture or symbol that can be any letter.
pub(super) const ANY: char = '\u{E000}';

/// Shapes read as one of the letters of the claim: the single-character Unicode
/// confusables of each letter, the letters named after it, and a few symbols.
/// Compatibility forms (fullwidth, circled, mathematical) and accents are not
/// listed, because decomposition already removes them.
const SHAPES: [(u8, &str); 10] = [
    (b'a', "4@ȺɐɑΑαΛΔАаᎪᗅᴀᵄᶏẚ⍺ⱥⱯꓮ𐊠𖽀"),
    (b'b', "86ßƀƁƂƃƄɃɓʙΒβВвЬьъᏏᏴᑲᖯᗷᴃᴯᵬᶀꓐꞖꞗꞴ𐊂𐊡𐌁𐞄𐞅"),
    (b'e', "3€ƎƐǝɆɇɘɛɜɝɞʚΕεЕеЄєҽᎬᴇᴈᴲᵋᵌᶒᶓᶔᶟ℮⋿ⱸⱻⴹꓰꞫꬲꬳꬴ𐊆𐞎𐞏𑢦𑢮"),
    (b'h', "#ĦħɥɦʜʮʯʱΗНнҺһЂђЋћհᎻᏂᕼᶣⱧⱨⲎꓧꞍꞕꞪꟸ𐋏𐞕𐞖"),
    (b'n', "ƝƞǋȠȵɲɳɴΝηИиПпոռᴎᴻᵰᶇᶮᶯᶰⲚꓠꞐꞑꞤꞥꬻ𐔓𝼧"),
    (
        b'o',
        "0ØøƆƟǾǿɔɵΟοσОоѲѳՕօ۵०০੦૦ଠ୦௦ం౦ಂ೦ംഠ൦ං๐໐ဝ၀ჿዐᴏᴐᴑᴒᴓᴖᴗᵓᵔᵕᶗᶱⱺⲞⲟⵔ〇○●◯⭕⚪⚫🅾ꓳꝊꝋꝌꝍꬽꬾꬿ𐊒𐊫𐐄𐐬𐓂𐓪𐔖𐞢𑓐𑢵𑣈𑣗𑣠𝼛🯰",
    ),
    (b's', "5$§ƽȿʂЅѕՏᏕᏚᵴᶊᶳẜẝⱾꓢꜱꞨꞩꟅꟉꟊꮪ𐊖𐐠𐑈𐞺𑣁𖼺𝼞𝼩"),
    (b't', "7+†ŦŧƫƬƭƮȶȾʇʈΤτТтᎢᴛᵵᶵ⊤⟙ⱦⲦꓔꞱ𐊗𐊱𐌕𐞯𑢼𖼊𝼉𝼍𝼪🝨"),
    (b'w', "ɯʍωШшѠѡԜԝաᎳᏔᴡⱲⱳꓪꭩꮃ𑜊𑜎𑜏𑣦𑣯"),
    (b'y', "¥ƳƴɎɏɣʎʏΥυγϒУуЎўҮүҰұЧчყᎩᎽᶌỾỿℽⲨꓬꭚ𐊲𐞠𐞡𐞲𑢤𑣜𖽃𝼆"),
];

/// How one character may be read.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Reading {
    /// A letter that the reader cannot take for another one.
    Letter(u8),
    /// A digit or symbol: the letter it imitates, or a separator.
    Maybe(u8),
    /// An unknown letter: any letter, or a separator.
    Unknown,
    /// Spacing, punctuation, emoji, and everything that `takes_no_room`.
    Separator,
}

fn shapes() -> &'static HashMap<char, u8> {
    static MAP: OnceLock<HashMap<char, u8>> = OnceLock::new();
    MAP.get_or_init(|| {
        SHAPES
            .iter()
            .flat_map(|(letter, shapes)| shapes.chars().map(|c| (c, *letter)))
            .collect()
    })
}

pub(super) fn read(c: char) -> Reading {
    if c.is_ascii_alphabetic() {
        return Reading::Letter(c.to_ascii_lowercase() as u8);
    }
    if takes_no_room(c) {
        return Reading::Separator;
    }
    let code = u32::from(c);
    // Letters drawn as emoji, which have no decomposition.
    for first in [0x1F150, 0x1F170, 0x1F1E6] {
        if let Some(index) = code.checked_sub(first).filter(|i| *i < 26) {
            return Reading::Maybe(b'a' + u8::try_from(index).unwrap_or_default());
        }
    }
    match shapes().get(&c) {
        Some(letter) if c.is_alphabetic() => Reading::Letter(*letter),
        Some(letter) => Reading::Maybe(*letter),
        None if !c.is_ascii() && (c.is_alphabetic() || ('\u{E000}'..='\u{F8FF}').contains(&c)) => {
            Reading::Unknown
        }
        None => Reading::Separator,
    }
}

/// Call `found` with each reading of `c` until it returns true.
pub(super) fn any_reading(c: char, mut found: impl FnMut(Reading) -> bool) -> bool {
    // A listed shape wins over its parts, so that a letter is read once.
    if c.is_ascii() || shapes().contains_key(&c) {
        return found(read(c));
    }
    std::iter::once(c).nfkd().any(|part| found(read(part)))
}

/// Characters that put no letter on the line, although Unicode counts some of
/// them as letters. They cannot keep two words apart:
/// - the property `Default_Ignorable_Code_Point`, from `DerivedCoreProperties.txt`
///   of Unicode 16.0, which a test below compares with the `regex` crate;
/// - blank characters outside it: the Braille blank, the Egyptian blanks and the
///   null notehead, from the names in `UnicodeData.txt` of Unicode 16.0;
/// - combining marks, which are drawn on the letter before them.
pub(super) fn takes_no_room(c: char) -> bool {
    is_combining_mark(c)
        || matches!(c,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{FFF0}'..='\u{FFF8}' | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
        || matches!(c, '\u{2800}' | '\u{13441}' | '\u{13442}' | '\u{1D159}')
}

/// Letters that are written from right to left: the blocks that Unicode keeps
/// for them. Around such letters, the other words can be displayed in another
/// order.
pub(super) fn right_to_left(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}'
        | '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

/// The Unicode property `Bidi_Control`: invisible, and able to turn the order of
/// the text around them.
pub(super) fn turns_text(c: char) -> bool {
    matches!(c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ignorable_character_takes_no_room() {
        let ignorable = regex::Regex::new(r"^\p{Default_Ignorable_Code_Point}$").unwrap();
        let mut others = Vec::new();
        for c in '\0'..=char::MAX {
            let listed = takes_no_room(c);
            if ignorable.is_match(c.encode_utf8(&mut [0; 4])) {
                assert!(listed && read(c) == Reading::Separator, "{c:?}");
            } else if listed && !is_combining_mark(c) {
                others.push(u32::from(c));
            }
        }
        assert_eq!(others, [0x2800, 0x13441, 0x13442, 0x1D159]);
    }
}
