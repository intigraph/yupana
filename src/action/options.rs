//! Decode option positions without interpreting option values as more flags.

use std::collections::BTreeMap;

pub(super) struct Options<'a> {
    pub operands: Vec<&'a str>,
    pub values: BTreeMap<&'a str, &'a str>,
}

pub(super) fn parse<'a>(
    words: &[&'a str],
    valued: &[&str],
    switches: &[&str],
) -> Option<Options<'a>> {
    let mut result = Options {
        operands: Vec::new(),
        values: BTreeMap::new(),
    };
    let mut index = 0;
    while let Some(word) = words.get(index) {
        if *word == "--" {
            result.operands.extend_from_slice(&words[index + 1..]);
            break;
        }
        if !word.starts_with('-') || *word == "-" {
            result.operands.push(word);
        } else if let Some((key, value)) = word.split_once('=') {
            if !valued.contains(&key) {
                return None;
            }
            result.values.insert(key, value);
        } else if valued.contains(word) {
            index += 1;
            result.values.insert(word, words.get(index)?);
        } else if !switches.contains(word) {
            return None;
        }
        index += 1;
    }
    Some(result)
}

impl Options<'_> {
    pub fn value(&self, flags: &[&str]) -> Option<&str> {
        flags.iter().find_map(|key| self.values.get(key).copied())
    }
}
