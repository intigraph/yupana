//! The text a reader sees, collected in the order in which it is displayed.
use super::claim::{attributes, leads_to_project, table_attributes, REFERENCE, SURE, UNSURE};
use super::lookalike::turns_text;

#[derive(Default)]
pub(super) struct Visible(String);

/// Every method returns None when the body has to be refused.
impl Visible {
    pub(super) fn push(&mut self, text: &str) -> Option<()> {
        if text.contains(turns_text) {
            return None;
        }
        let plain = |c: char| if c.is_control() && c != '\n' { ' ' } else { c };
        self.0.extend(text.chars().map(plain));
        Some(())
    }

    /// From here to the matching `sure`, the text is in view in some cases only:
    /// in an open `<details>`, or in place of a missing image. Or it is struck out.
    pub(super) fn unsure(&mut self) {
        self.0.push(UNSURE);
    }

    pub(super) fn sure(&mut self) {
        self.0.push(SURE);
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
        self.0.push(REFERENCE);
    }

    /// The current position, for `table`.
    pub(super) fn position(&self) -> usize {
        self.0.len()
    }

    /// Everything since `start` was one table.
    pub(super) fn table(&self, start: usize) -> Option<()> {
        (!table_attributes(&self.0[start..])).then_some(())
    }

    pub(super) fn finish(&self) -> Option<()> {
        (!attributes(&self.0)).then_some(())
    }
}

/// Judge a text that is not in line with the rest: a comment or a tooltip.
pub(super) fn aside(text: &str) -> Option<()> {
    let mut alone = Visible::default();
    alone.push(text)?;
    alone.finish()
}
