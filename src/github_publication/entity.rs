//! Character references in raw HTML, such as `&nbsp;` and `&#160;`.
use std::collections::HashMap;
use std::sync::OnceLock;

/// What HTML shows for the numbers 128 to 159, which are control characters.
const WINDOWS_1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";

/// Replace character references, with or without the final semicolon.
pub(super) fn decode(text: &str) -> String {
    static NAMED: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let named = NAMED.get_or_init(|| {
        entities::ENTITIES
            .iter()
            .map(|e| (e.entity, e.characters))
            .collect()
    });
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (decoded, length) = reference(rest, named).unwrap_or_else(|| ("&".into(), 1));
        out.push_str(&decoded);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

fn reference(text: &str, named: &HashMap<&str, &str>) -> Option<(String, usize)> {
    let run = |from: usize, ok: fn(&char) -> bool| {
        from + text[from..]
            .chars()
            .take_while(ok)
            .map(char::len_utf8)
            .sum::<usize>()
    };
    if text[1..].starts_with('#') {
        let hex = text[2..].starts_with(['x', 'X']);
        let start = if hex { 3 } else { 2 };
        let end = run(
            start,
            if hex {
                char::is_ascii_hexdigit
            } else {
                char::is_ascii_digit
            },
        );
        let code = u32::from_str_radix(&text[start..end], if hex { 16 } else { 10 }).ok();
        let decoded = match code {
            Some(code @ 0x80..=0x9F) => WINDOWS_1252.chars().nth(code as usize - 0x80),
            Some(0) | None => None,
            Some(code) => char::from_u32(code),
        }
        .unwrap_or('\u{FFFD}');
        let end = end + usize::from(text[end..].starts_with(';'));
        return (end > start).then(|| (decoded.to_string(), end));
    }
    let end = run(1, char::is_ascii_alphanumeric);
    if text[end..].starts_with(';') {
        if let Some(found) = named.get(&text[..=end]) {
            return Some(((*found).to_string(), end + 1));
        }
    }
    // Old names work without a semicolon, as the longest known start of the run.
    (3..=end.min(7))
        .rev()
        .find_map(|n| named.get(&text[..n]).map(|found| ((*found).to_string(), n)))
}
