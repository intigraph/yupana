//! Finds text that a reader would take for a second attribution.
//!
//! The claim is "Sent by", followed by a reference to the project: its name, or
//! a link to it. The match is on letters, not bytes. A different wording is a
//! different claim and is out of reach here.
use super::lookalike::{any_reading, read, right_to_left, Reading, ANY};
use regex::{Captures, Regex};
use std::borrow::Cow;
use std::sync::OnceLock;

/// Marks inside a text. Control characters of the body never reach it.
/// A link or image that leads to the project:
pub(super) const REFERENCE: char = '\u{1}';
/// The start and the end of a part that may be out of view:
pub(super) const UNSURE: char = '\u{2}';
pub(super) const SURE: char = '\u{3}';

/// The name, and the same letters with `w` drawn as `vv`.
const NAMES: [&[u8]; 2] = [b"shantytown", b"shantytovvn"];

/// The name or link starts within so many letters after "Sent by". Room for
/// `https://www.github.com/intigraph/` or a few other words.
const WINDOW: u8 = 40;

/// More rounds than any order of the words of a claim needs.
const ROUNDS: usize = 40;

/// Progress through one word.
#[derive(Clone, PartialEq)]
struct Word {
    letters: &'static [u8],
    /// Letters that must match exactly. The others may be unknown shapes.
    needed: i8,
    /// For each number of letters, the most that matched exactly.
    best: [i8; 12],
    live: bool,
}

impl Word {
    fn new(letters: &'static [u8], unknown: i8) -> Self {
        Self {
            letters,
            needed: i8::try_from(letters.len()).unwrap_or(i8::MAX) - unknown,
            best: [-1; 12],
            live: false,
        }
    }

    /// True once the whole word has been read. It may only begin when `open`.
    fn push(&mut self, reading: Reading, open: bool) -> bool {
        let (letter, exact, skip) = match reading {
            Reading::Letter(l) => (Some(l), 1, false),
            Reading::Maybe(l) => (Some(l), 1, true),
            Reading::Unknown => (None, 0, true),
            Reading::Separator => return false,
        };
        let begins = open && letter.is_none_or(|l| l == self.letters[0]);
        if !self.live && !begins {
            return false;
        }
        let end = self.letters.len();
        for at in (1..end).rev() {
            let from = self.best[at];
            if !skip {
                self.best[at] = -1;
            }
            if from >= 0 && letter.is_none_or(|l| l == self.letters[at]) {
                self.best[at + 1] = self.best[at + 1].max(from + exact);
            }
        }
        if begins {
            self.best[1] = self.best[1].max(exact);
        }
        self.live = self.best[1..end].iter().any(|n| *n >= 0);
        std::mem::replace(&mut self.best[end], -1) >= self.needed
    }

    fn merge(&mut self, other: &Self) {
        for (mine, theirs) in self.best.iter_mut().zip(other.best) {
            *mine = (*mine).max(theirs);
        }
        self.live |= other.live;
    }
}

/// Everything the text so far can have said of the claim.
#[derive(Clone, PartialEq)]
struct Progress {
    sent: Word,
    names: [Word; 2],
    /// Letters left in which the reference can start.
    left: u8,
    /// A link to the project covers a part of "Sent by".
    linked: bool,
}

impl Progress {
    fn new(unknown: i8) -> Self {
        Self {
            sent: Word::new(b"sentby", unknown),
            names: NAMES.map(|name| Word::new(name, unknown)),
            left: 0,
            linked: false,
        }
    }

    /// True once the claim is complete.
    fn push(&mut self, reading: Reading) -> bool {
        if reading == Reading::Separator {
            return false;
        }
        let mut complete = false;
        for name in &mut self.names {
            complete |= name.push(reading, self.left > 0);
        }
        self.left = self.left.saturating_sub(1);
        if self.sent.push(reading, true) {
            self.left = WINDOW;
            complete |= self.linked;
        }
        self.linked &= self.sent.live;
        complete
    }

    fn refer(&mut self) -> bool {
        self.linked |= self.sent.live;
        self.left > 0
    }

    fn merge(&mut self, other: &Self) {
        self.sent.merge(&other.sent);
        for (mine, theirs) in self.names.iter_mut().zip(&other.names) {
            mine.merge(theirs);
        }
        self.left = self.left.max(other.left);
        self.linked |= other.linked;
    }
}

/// Look for the claim in `text`. With `cut`, the pieces between the characters
/// it selects may be displayed in any order.
fn claims(text: &str, cut: Option<fn(char) -> bool>) -> bool {
    // Over several pieces, letters of unknown shape would add up to anything.
    let mut reached = Progress::new(if cut.is_some() { 1 } else { 3 });
    for _ in 0..ROUNDS {
        let before = reached.clone();
        let mut now = reached.clone();
        let mut in_view = Vec::new();
        for c in text.chars() {
            if cut.is_some_and(|cut| cut(c)) {
                reached.merge(&now);
                now = reached.clone();
            }
            let complete = match c {
                REFERENCE => now.refer(),
                UNSURE => {
                    in_view.push(now.clone());
                    false
                }
                SURE => {
                    if let Some(without) = in_view.pop() {
                        now.merge(&without);
                    }
                    false
                }
                c => any_reading(c, |reading| now.push(reading)),
            };
            if complete {
                return true;
            }
        }
        reached.merge(&now);
        if cut.is_none() || reached == before {
            return false;
        }
    }
    true // Not settled, so not certain.
}

/// The text, and a copy for each kind of part in it that GitHub draws differently.
fn drawn(text: &str) -> Vec<Cow<'_, str>> {
    static PATTERNS: OnceLock<[Regex; 4]> = OnceLock::new();
    let [signs, names, commands, formulas] = PATTERNS.get_or_init(|| {
        [
            r"(?i):(?:(robot)|house|houses|house_with_garden|derelict_house):",
            r":[A-Za-z0-9_+-]+:",
            r"\\[A-Za-z]+",
            r"\$\$[^$\x01-\x03]*\$\$|\$[^$\x01-\x03]*\$",
        ]
        .map(|pattern| Regex::new(pattern).unwrap_or_else(|_| unreachable!("fixed pattern")))
    });
    let sign = |found: &Captures<'_>| {
        if found.get(1).is_some() {
            "🤖"
        } else {
            "🏠"
        }
    };
    let emoji = match signs.replace_all(text, sign) {
        Cow::Borrowed(text) => names.replace_all(text, ANY.to_string()),
        Cow::Owned(text) => names
            .replace_all(&text, ANY.to_string())
            .into_owned()
            .into(),
    };
    let changed = [
        emoji,
        commands.replace_all(text, ""),
        formulas.replace_all(text, ""),
    ];
    std::iter::once(text.into())
        .chain(changed.into_iter().filter(|c| matches!(c, Cow::Owned(_))))
        .collect()
}

/// True when a robot and a house stand side by side, as in the footer.
fn shows_signature(text: &str) -> bool {
    let (mut robot, mut house) = (false, false);
    let mut in_view = Vec::new();
    for c in text.chars() {
        match c {
            UNSURE => in_view.push((robot, house)),
            SURE => {
                let without = in_view.pop().unwrap_or_default();
                (robot, house) = (robot | without.0, house | without.1);
            }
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

/// True when a reader may see an attribution in `text`.
pub(super) fn attributes(text: &str) -> bool {
    let between_words = |c| right_to_left(c) || read(c) == Reading::Separator;
    let mixed = text.contains(right_to_left);
    drawn(text).iter().any(|text| {
        shows_signature(text) || claims(text, None) || (mixed && claims(text, Some(between_words)))
    })
}

/// The same for a table. Its cells, one on each line of `text`, are read along
/// the rows or along the columns.
pub(super) fn table_attributes(text: &str) -> bool {
    drawn(text)
        .iter()
        .any(|text| claims(text, Some(|c| c == '\n')))
}

/// True when the address `url` contains the name of the project.
pub(super) fn leads_to_project(url: &str) -> bool {
    let bytes = url.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| url.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        plain.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    let mut name = Word::new(NAMES[0], 3);
    String::from_utf8_lossy(&plain)
        .chars()
        .any(|c| any_reading(c, |reading| name.push(reading, true)))
}
