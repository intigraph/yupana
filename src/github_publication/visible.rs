//! The text a reader sees, collected in the order in which it is displayed.
use super::claim::{attributes, leads_to_project, table_attributes, REFERENCE, SURE, UNSURE};
use super::lookalike::turns_text;

/// Elements with text smaller than the text around them, in HTML and Markdown.
/// From the style sheet that GitHub publishes (`@primer/css` 22.3.5) and the
/// defaults of browsers.
pub(super) const SMALLER: [&str; 11] = [
    "code", "h4", "h5", "h6", "kbd", "pre", "samp", "small", "sub", "sup", "tt",
];

/// So many of them around one text leave it readable: at 75% each, 16 pixels
/// become 9. A third one leaves less than 7.
const SMALLEST: usize = 2;

#[derive(Default)]
pub(super) struct Visible {
    text: String,
    /// The open elements that make the text smaller.
    smaller: usize,
}

/// Every method returns None when the body has to be refused.
impl Visible {
    pub(super) fn push(&mut self, text: &str) -> Option<()> {
        if text.contains(turns_text) {
            return None;
        }
        let plain = |c: char| if c.is_control() && c != '\n' { ' ' } else { c };
        self.text.extend(text.chars().map(plain));
        Some(())
    }

    /// An element of `SMALLER` starts. Its text may be too small to be seen.
    pub(super) fn shrink(&mut self) -> Option<()> {
        self.smaller += 1;
        (self.smaller <= SMALLEST).then_some(())
    }

    /// It ends.
    pub(super) fn grow(&mut self) {
        self.smaller = self.smaller.saturating_sub(1);
    }

    /// From here to the matching `sure`, the text is in view in some cases only:
    /// in an open `<details>`, or in place of a missing image. Or it is struck out.
    pub(super) fn unsure(&mut self) {
        self.text.push(UNSURE);
    }

    pub(super) fn sure(&mut self) {
        self.text.push(SURE);
    }

    pub(super) fn push_unsure(&mut self, text: &str) -> Option<()> {
        self.unsure();
        self.push(text)?;
        self.sure();
        Some(())
    }

    /// Something here leads to `url`. True when that is the project.
    pub(super) fn refer(&mut self, url: &str) -> Option<bool> {
        let project = leads_to_project(url);
        if project {
            self.refer_to_project();
        }
        (!url.contains(turns_text)).then_some(project)
    }

    pub(super) fn refer_to_project(&mut self) {
        self.text.push(REFERENCE);
    }

    /// The current position, for `table`.
    pub(super) fn position(&self) -> usize {
        self.text.len()
    }

    /// Everything since `start` was one table.
    pub(super) fn table(&self, start: usize) -> Option<()> {
        (!table_attributes(&self.text[start..])).then_some(())
    }

    pub(super) fn finish(&self) -> Option<()> {
        (!attributes(&self.text)).then_some(())
    }
}

/// Judge a text that is not in line with the rest: a comment or a tooltip.
pub(super) fn aside(text: &str) -> Option<()> {
    let mut alone = Visible::default();
    alone.push(text)?;
    alone.finish()
}
