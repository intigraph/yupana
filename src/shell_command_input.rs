//! What a command's own redirections give it: the file on its standard input,
//! and the arguments that the grammar hangs on a redirection.

use tree_sitter::Node;

use super::{decode_word, dynamic, paths, PathWord};

#[derive(Debug, Clone, Default)]
pub(crate) struct Input {
    /// The target of `< file`. The last one wins, as in a shell.
    pub file: Option<PathWord>,
    /// Arguments written after a redirection, as in `cmd < file --flag`, and
    /// whether each holds an expansion. They are absent from `Command::words`.
    pub late_words: Vec<(String, bool)>,
}

/// `carried` is the statement that redirects a list this command ends.
pub(super) fn read(command: Node<'_>, carried: Option<Node<'_>>, bytes: &[u8]) -> Input {
    let mut input = Input::default();
    let parent = command
        .parent()
        .filter(|parent| parent.kind() == "redirected_statement");
    for owner in [Some(command), parent, carried].into_iter().flatten() {
        let mut cursor = owner.walk();
        for redirect in owner.named_children(&mut cursor) {
            match redirect.kind() {
                "file_redirect" => input.file_redirect(redirect, bytes),
                "heredoc_redirect" => {
                    let mut cursor = redirect.walk();
                    for word in redirect.children_by_field_name("argument", &mut cursor) {
                        input.late(word, bytes);
                    }
                }
                _ => {}
            }
        }
    }
    input
}

impl Input {
    fn file_redirect(&mut self, redirect: Node<'_>, bytes: &[u8]) {
        let descriptor = redirect
            .child_by_field_name("descriptor")
            .and_then(|node| node.utf8_text(bytes).ok());
        let mut cursor = redirect.walk();
        let reads = redirect
            .children(&mut cursor)
            .any(|child| child.kind() == "<");
        let mut targets = redirect.children_by_field_name("destination", &mut cursor);
        let target = targets.next();
        if reads && matches!(descriptor, None | Some("0")) {
            self.file = target.map(|node| paths::decode(node, bytes));
        }
        for word in targets {
            self.late(word, bytes);
        }
    }

    fn late(&mut self, word: Node<'_>, bytes: &[u8]) {
        let mut words = Vec::new();
        decode_word(word, bytes, &mut words, &mut false);
        let expands = dynamic(word);
        self.late_words
            .extend(words.into_iter().map(|word| (word, expands)));
    }
}
