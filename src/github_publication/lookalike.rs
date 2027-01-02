//! Finds text that a reader would take for a second attribution.
//!
//! The match is on letters, not bytes. Spacing, punctuation, invisible
//! characters, emoji, case and accents do not count, and lookalike letters count
//! as the letter they imitate. A different wording is a different claim and is
//! out of reach here.
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

/// The claim itself, and the same letters with `w` drawn as `vv`.
const CLAIMS: [&[u8]; 2] = [b"sentbyshantytown", b"sentbyshantytovvn"];

/// Letters that may be unknown shapes before a match stops being a match.
const UNKNOWN: i8 = 3;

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
#[derive(Clone, Copy)]
enum Reading {
    /// A letter that the reader cannot take for another one.
    Letter(u8),
    /// A digit or symbol: the letter it imitates, or a separator.
    Maybe(u8),
    /// An unknown letter: any letter, or a separator.
    Unknown,
    /// Spacing, punctuation, emoji, accents and invisible characters.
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

fn read(c: char) -> Reading {
    if c.is_ascii_alphabetic() {
        return Reading::Letter(c.to_ascii_lowercase() as u8);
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
        None if !c.is_ascii() && c.is_alphabetic() => Reading::Unknown,
        None => Reading::Separator,
    }
}

/// For each prefix of one claim, the most letters that matched exactly.
struct Scan {
    claim: &'static [u8],
    best: [i8; 18],
    live: bool,
}

impl Scan {
    fn new(claim: &'static [u8]) -> Self {
        let mut best = [-1; 18];
        best[0] = 0;
        Self {
            claim,
            best,
            live: false,
        }
    }

    /// True once the whole claim has been read.
    fn push(&mut self, reading: Reading) -> bool {
        let (letter, exact, skip) = match reading {
            Reading::Letter(l) => (Some(l), 1, false),
            Reading::Maybe(l) => (Some(l), 1, true),
            Reading::Unknown => (None, 0, true),
            Reading::Separator => return false,
        };
        if !self.live && letter.is_some_and(|l| l != self.claim[0]) {
            return false;
        }
        self.live = false;
        for at in (0..self.claim.len()).rev() {
            let from = self.best[at];
            if at > 0 && !skip {
                self.best[at] = -1;
            }
            if from >= 0 && letter.is_none_or(|l| l == self.claim[at]) {
                self.best[at + 1] = self.best[at + 1].max(from + exact);
            }
        }
        self.live = self.best[1..self.claim.len()].iter().any(|n| *n >= 0);
        let needed = i8::try_from(self.claim.len()).unwrap_or(i8::MAX) - UNKNOWN;
        std::mem::replace(&mut self.best[self.claim.len()], -1) >= needed
    }
}

/// True when the letters of `text` contain the claim of an attribution.
pub(super) fn claims_attribution(text: &str) -> bool {
    let mut scans = CLAIMS.map(Scan::new);
    for original in text.chars() {
        // A listed shape wins over its parts, so that a letter is read once.
        if original.is_ascii() || shapes().contains_key(&original) {
            let reading = read(original);
            if scans.iter_mut().any(|s| s.push(reading)) {
                return true;
            }
            continue;
        }
        for part in std::iter::once(original).nfkd() {
            let reading = read(part);
            if scans.iter_mut().any(|s| s.push(reading)) {
                return true;
            }
        }
    }
    false
}

/// True when a robot and a house stand side by side, as in the footer.
pub(super) fn shows_signature(text: &str) -> bool {
    let named = text.contains(":robot:") || text.contains(":house");
    let text = if named {
        text.replace(":robot:", "🤖")
            .replace(":house:", "🏠")
            .replace(":house_with_garden:", "🏡")
            .replace(":houses:", "🏘")
            .into()
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let (mut robot, mut house) = (false, false);
    for c in text.chars() {
        match c {
            '🤖' => robot = true,
            '🏠' | '🏡' | '🏘' | '🏚' => house = true,
            c if c.is_alphanumeric() || c.is_ascii_punctuation() => (robot, house) = (false, false),
            _ => {}
        }
        if robot && house {
            return true;
        }
    }
    false
}
