//! Decode option positions without interpreting option values as more flags.

pub(super) struct Options<'a> {
    pub operands: Vec<&'a str>,
    pub values: Vec<(&'a str, &'a str)>,
}

pub(super) fn parse<'a>(
    words: &[&'a str],
    valued: &[&str],
    switches: &[&str],
) -> Option<Options<'a>> {
    let mut result = Options {
        operands: Vec::new(),
        values: Vec::new(),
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
            result.values.push((key, value));
        } else if valued.contains(word) {
            index += 1;
            result.values.push((word, words.get(index)?));
        } else if !switches.contains(word) {
            return None;
        }
        index += 1;
    }
    Some(result)
}

impl Options<'_> {
    pub fn value(&self, flags: &[&str]) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find_map(|(key, value)| flags.contains(key).then_some(*value))
    }
}
