//! The configured exemption list, applied to repo-relative paths.

use std::path::Path;

use super::Exemption;

/// The usable exemption entries.
pub(super) struct Exemptions(pub Vec<(glob::Pattern, Exemption)>);

impl Exemptions {
    /// An entry that cannot be applied is reported and exempts nothing.
    pub fn compile(entries: &[Exemption], notes: &mut Vec<String>) -> Self {
        let mut usable = Vec::new();
        for entry in entries {
            if entry.reason.trim().is_empty() {
                notes.push(format!("exemption `{}` has no reason; ignored", entry.glob));
                continue;
            }
            match glob::Pattern::new(&entry.glob) {
                Ok(pattern) => usable.push((pattern, entry.clone())),
                Err(e) => notes.push(format!("exemption `{}` ignored: {e}", entry.glob)),
            }
        }
        Self(usable)
    }

    pub fn matching(&self, path: &Path) -> Option<usize> {
        let options = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: true,
            require_literal_leading_dot: false,
        };
        self.0
            .iter()
            .position(|(pattern, _)| pattern.matches_path_with(path, options))
    }
}
