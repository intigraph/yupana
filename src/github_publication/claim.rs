//! Finds text that a reader would take for a second attribution.
//!
//! The claim is "Sent by", followed by a reference to the project: its name, or
//! a link to it. The match is on letters, not bytes. A different wording is a
//! different claim and is out of reach here.
use super::lookalike::{any_reading, read, right_to_left, takes_no_room, Reading, ANY};
use regex::Regex;
use std::sync::OnceLock;

/// Marks inside a text. Control characters of the body never reach it.
/// A link or image that leads to the project:
pub(super) const REFERENCE: char = '\u{1}';
/// The start and the end of a part that may be out of view:
pub(super) const UNSURE: char = '\u{2}';
pub(super) const SURE: char = '\u{3}';
/// The start and the end of a paragraph that may have a formula:
const FORMULA: char = '\u{4}';
const PROSE: char = '\u{5}';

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
    /// The last thing in view was a robot, or a house, as in the footer.
    robot: bool,
    house: bool,
}

impl Progress {
    fn new(unknown: i8) -> Self {
        Self {
            sent: Word::new(b"sentby", unknown),
            names: NAMES.map(|name| Word::new(name, unknown)),
            left: 0,
            linked: false,
            robot: false,
            house: false,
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

    /// Read one character as it is displayed. True once the claim is complete,
    /// or when a robot and a house stand side by side.
    fn see(&mut self, c: char) -> bool {
        let pair = match c {
            '🤖' => {
                self.robot = true;
                self.house
            }
            '🏠' | '🏡' | '🏘' | '🏚' => {
                self.house = true;
                self.robot
            }
            // Nothing between them that a reader sees, or that a formula shows.
            c if takes_no_room(c) || r"$\{}~".contains(c) => false,
            c if c.is_alphanumeric() || c.is_ascii_punctuation() => {
                (self.robot, self.house) = (false, false);
                false
            }
            _ => false,
        };
        pair || any_reading(c, |reading| self.push(reading))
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
        self.robot |= other.robot;
        self.house |= other.house;
    }

    /// Add `other` as a piece that can come before any other piece. The emoji
    /// count only in the order in which they are written.
    fn collect(&mut self, other: &Self) {
        self.merge(other);
        (self.robot, self.house) = (false, false);
    }
}

/// Look for the claim in `text`. With `cut`, the pieces between the characters
/// it selects may be displayed in any order.
///
/// Where GitHub may draw a part differently or not at all, both readings go on
/// from there as one `Progress`. So they count in every combination, and the
/// work does not grow with the number of combinations.
fn claims(text: &str, cut: Option<fn(char) -> bool>) -> bool {
    // Over several pieces, letters of unknown shape would add up to anything.
    let mut reached = Progress::new(if cut.is_some() { 1 } else { 3 });
    for _ in 0..ROUNDS {
        let before = reached.clone();
        let mut now = reached.clone();
        let mut in_view = Vec::new();
        // Before each `$` so far: a formula can start there.
        let mut dollars = reached.clone();
        // Before the last colon, and where the name after it starts.
        let mut colon: Option<(Progress, usize)> = None;
        // Before each word of this formula.
        let mut words: Option<Progress> = None;
        for (at, c) in text.char_indices() {
            if cut.is_some_and(|cut| cut(c)) {
                reached.collect(&now);
                now = reached.clone();
            }
            if let Some(words) = &mut words {
                if !matches!(read(c), Reading::Letter(_) | Reading::Unknown) {
                    words.merge(&now);
                    now = words.clone();
                }
            }
            if !(c.is_ascii_alphanumeric() || ":_+-".contains(c)) {
                colon = None;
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
                FORMULA => {
                    words = Some(now.clone());
                    false
                }
                PROSE => {
                    words = None;
                    false
                }
                '$' => {
                    let start = now.clone();
                    let complete = now.see(c);
                    now.merge(&dollars);
                    dollars.merge(&start);
                    complete
                }
                ':' => {
                    let start = now.clone();
                    let mut complete = now.see(c);
                    if let Some((mut drawn, name)) = colon.take().filter(|(_, n)| *n < at) {
                        complete |= drawn.see(picture(&text[name..at]));
                        now.merge(&drawn);
                    }
                    colon = Some((start, at + 1));
                    complete
                }
                c => now.see(c),
            };
            if complete {
                return true;
            }
        }
        reached.collect(&now);
        if cut.is_none() || reached == before {
            return false;
        }
    }
    true // Not settled, so not certain.
}

/// What GitHub draws for `:name:`.
fn picture(name: &str) -> char {
    match name.to_ascii_lowercase().as_str() {
        "robot" => '🤖',
        "house" | "houses" | "house_with_garden" | "derelict_house" => '🏠',
        _ => ANY,
    }
}

/// True when `part` may have a formula with commands or comments. GitHub keeps
/// each formula within one paragraph.
fn has_command(part: &str) -> bool {
    static COMMAND: OnceLock<Regex> = OnceLock::new();
    COMMAND
        .get_or_init(|| {
            Regex::new(r"(?s)\\[A-Za-z,;:! ]|\$.*%")
                .unwrap_or_else(|_| unreachable!("fixed pattern"))
        })
        .is_match(part)
}

/// The paragraphs of `text`, with the blank lines after them.
fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    static PARAGRAPH: OnceLock<Regex> = OnceLock::new();
    PARAGRAPH
        .get_or_init(|| {
            Regex::new(r"(?s).+?(?:\n\s*\n|\z)").unwrap_or_else(|_| unreachable!("fixed pattern"))
        })
        .find_iter(text)
        .map(|found| found.as_str())
}

/// Mark the paragraphs in which a formula can hide or shrink any word.
fn marked(text: &str) -> String {
    let mut marked = String::with_capacity(text.len());
    for part in paragraphs(text) {
        if has_command(part) {
            marked.push(FORMULA);
            marked.push_str(part);
            marked.push(PROSE);
        } else {
            marked.push_str(part);
        }
    }
    marked
}

/// True when a reader may see an attribution in `text`.
pub(super) fn attributes(text: &str) -> bool {
    let any_order = |text: &str| {
        claims(
            text,
            Some(|c| right_to_left(c) || read(c) == Reading::Separator),
        )
    };
    claims(&marked(text), None)
        || (text.contains(right_to_left) && any_order(text))
        // The commands of a formula can also move its words.
        || paragraphs(text).any(|part| has_command(part) && any_order(part))
}

/// The same for a table. Its cells, one on each line of `text`, are read along
/// the rows or along the columns.
pub(super) fn table_attributes(text: &str) -> bool {
    claims(&marked(text), Some(|c| c == '\n'))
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
