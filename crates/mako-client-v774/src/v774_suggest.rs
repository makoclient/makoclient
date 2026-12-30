//! The server's command tree and the list of suggestions above the chat input.

use mako_protocol::v774::play::{CommandNode, CommandProperties};

/// A hostile tree can branch and redirect without end.
pub(crate) const MAX_VISITS: usize = 512;
pub(crate) const MAX_DEPTH: usize = 64;
const SHOWN: usize = 10;
pub(crate) const GAMEMODES: [&str; 4] = ["adventure", "creative", "spectator", "survival"];

pub struct CommandTree {
    pub(crate) nodes: Vec<CommandNode>,
    pub(crate) root: usize,
}

impl CommandTree {
    pub fn new(nodes: Vec<CommandNode>, root: i32) -> Self {
        let root = usize::try_from(root).unwrap_or(usize::MAX);
        Self { nodes, root }
    }
}

/// How many bytes of `rest` the argument takes when more of the line follows it.
pub(crate) fn argument_length(node: &CommandNode, rest: &str) -> Option<usize> {
    let words = match node.parser? {
        8 | 10 => 3,
        9 | 11 | 29 => 2,
        5 if node.properties == CommandProperties::StringMode(2) => return None,
        // Parser ids as the wiki's Command Data page numbers them: of these, only the message
        // (20) and the greedy string (5) take the whole rest of the line. A component, style or
        // NBT value with spaces is one argument through its brackets.
        20 => return None,
        _ => 1,
    };
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut seen = 0;
    for (at, c) in rest.char_indices() {
        if escaped {
            escaped = false;
        } else if let Some(open) = quote {
            match c {
                '\\' => escaped = true,
                c if c == open => quote = None,
                _ => {}
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '[' | '{' => depth += 1,
                ']' | '}' => depth = depth.saturating_sub(1),
                ' ' if depth == 0 => {
                    seen += 1;
                    if seen == words {
                        return Some(at);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// The open list over the chat input.
pub struct SuggestList {
    /// The whole input line the entries were computed for.
    pub original: String,
    /// The replaced part of it, in UTF-16 units.
    pub start: usize,
    pub length: usize,
    pub items: Vec<String>,
    pub selected: usize,
    /// The first row shown.
    pub offset: usize,
    /// Tab wrote the selected entry into the line.
    pub applied: bool,
    /// The widest entry, measured when first drawn.
    pub width: Option<f32>,
}

impl SuggestList {
    /// Entries that start with the typed word (or with it after `minecraft:`) come first.
    pub fn new(original: String, start: usize, length: usize, mut items: Vec<String>) -> Self {
        let word: String = char::decode_utf16(original.encode_utf16().skip(start).take(length))
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
            .to_lowercase();
        let namespaced = format!("minecraft:{word}");
        items.sort_by_key(|item| {
            let item = item.to_lowercase();
            !(item.starts_with(&word) || item.starts_with(&namespaced))
        });
        Self {
            original,
            start,
            length,
            items,
            selected: 0,
            offset: 0,
            applied: false,
            width: None,
        }
    }

    pub fn shown(&self) -> usize {
        self.items.len().min(SHOWN)
    }

    /// Whether there is something to show: a single entry that is what already stands there
    /// opens no list (recorded: a fully typed `/gamemode creative`, with or without Tab).
    pub fn offers(&self) -> bool {
        let units = self
            .original
            .encode_utf16()
            .skip(self.start)
            .take(self.length);
        !(self.items.len() == 1 && units.eq(self.items[0].encode_utf16()))
    }

    /// Moves the selection, wrapping, and keeps it in view.
    pub fn select(&mut self, step: isize) {
        let len = self.items.len() as isize;
        self.selected = (self.selected as isize + step).rem_euclid(len) as usize;
        self.reveal();
    }

    pub fn reveal(&mut self) {
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + SHOWN {
            self.offset = self.selected + 1 - SHOWN;
        }
    }

    pub fn scroll(&mut self, rows: isize) {
        let most = self.items.len().saturating_sub(SHOWN);
        self.offset = self.offset.saturating_add_signed(rows).min(most);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v774_command_line::KnownNames;
    use crate::v774_offers::{Names, Offers};
    use mako_protocol::v774::play::{
        COMMAND_NODE_ARGUMENT, COMMAND_NODE_LITERAL, COMMAND_NODE_ROOT,
    };

    fn node(kind: u8, name: &str, parser: Option<i32>, children: &[i32]) -> CommandNode {
        CommandNode {
            kind,
            executable: true,
            restricted: false,
            children: children.to_vec(),
            redirect: None,
            name: (!name.is_empty()).then(|| name.to_string()),
            parser,
            properties: CommandProperties::None,
            suggestion: None,
        }
    }

    fn tree() -> CommandTree {
        let (word, arg) = (COMMAND_NODE_LITERAL, COMMAND_NODE_ARGUMENT);
        let mut tp = node(word, "tp", None, &[]);
        tp.redirect = Some(3);
        CommandTree::new(
            vec![
                node(COMMAND_NODE_ROOT, "", None, &[1, 2, 3, 6]),
                node(word, "give", None, &[5]),
                node(word, "gamemode", None, &[]),
                node(word, "teleport", None, &[4]),
                node(arg, "location", Some(10), &[5]),
                node(arg, "item", Some(14), &[]),
                tp,
            ],
            0,
        )
    }

    fn offers(tree: &CommandTree, line: &str) -> Offers {
        tree.offers(&KnownNames::default(), &Names::default(), line)
    }

    #[test]
    fn command_words_fit_at_the_start() {
        let next = offers(&tree(), "/g");
        assert_eq!(next.items, ["gamemode", "give"]);
        assert_eq!((next.start, next.ask), (1, false));
        assert!(offers(&tree(), "/x").items.is_empty());
        assert_eq!(offers(&tree(), "g"), Offers::default());
    }

    #[test]
    fn a_marked_argument_asks_the_server_and_long_ones_take_their_words() {
        let mut tree = tree();
        assert!(!offers(&tree, "/give diam").ask);
        tree.nodes[5].suggestion = Some("minecraft:ask_server".into());
        assert!(offers(&tree, "/give diam").ask);
        let next = offers(&tree, "/tp 1 2 ");
        assert_eq!((next.start, next.ask), (4, false));
        assert_eq!(next.items, ["1 2 ~"]);
        assert!(offers(&tree, "/tp 1 2 3 sto").ask);
        assert!(offers(&tree, "/give stone[a=1, b=2").ask);
    }

    #[test]
    fn only_a_message_or_a_greedy_string_takes_the_rest_of_the_line() {
        let next = |parser| {
            let arg = COMMAND_NODE_ARGUMENT;
            let tree = CommandTree::new(
                vec![
                    node(COMMAND_NODE_ROOT, "", None, &[1]),
                    node(COMMAND_NODE_LITERAL, "say", None, &[2]),
                    node(arg, "value", Some(parser), &[3]),
                    node(COMMAND_NODE_LITERAL, "loud", None, &[]),
                ],
                0,
            );
            offers(&tree, "/say {text: a} l")
        };
        assert_eq!(next(20).items, Vec::<String>::new());
        for parser in [18, 19, 21, 22, 23] {
            assert_eq!(next(parser).items, ["loud"], "parser {parser}");
        }
    }

    #[test]
    fn game_modes_are_completed_without_the_server() {
        let tree = CommandTree::new(
            vec![
                node(COMMAND_NODE_ROOT, "", None, &[1]),
                node(COMMAND_NODE_LITERAL, "gamemode", None, &[2]),
                node(COMMAND_NODE_ARGUMENT, "gamemode", Some(42), &[]),
            ],
            0,
        );
        let next = offers(&tree, "/gamemode ");
        assert_eq!(next.items.len(), 4);
        assert_eq!((next.start, next.ask), (10, false));
        let typed = offers(&tree, "/gamemode s");
        assert_eq!(typed.items, ["spectator", "survival"]);
    }

    #[test]
    fn a_word_that_is_already_typed_opens_no_list() {
        let list =
            |line: &str, length| SuggestList::new(line.into(), 10, length, vec!["creative".into()]);
        assert!(!list("/gamemode creative", 8).offers());
        assert!(list("/gamemode c", 1).offers());
    }

    #[test]
    fn a_tree_that_loops_ends() {
        let mut root = node(COMMAND_NODE_ROOT, "", None, &[0, 0, 7, -1]);
        root.redirect = Some(0);
        let loops = CommandTree::new(vec![root], 0);
        assert!(offers(&loops, "/a b c ").items.is_empty());
        offers(&CommandTree::new(Vec::new(), -1), "/a");
    }

    #[test]
    fn the_list_puts_prefix_matches_first_and_scrolls_with_the_selection() {
        let items = ["apple", "golden_apple", "minecraft:go"].map(String::from);
        let list = SuggestList::new("/give go".into(), 6, 2, items.to_vec());
        assert_eq!(list.items, ["golden_apple", "minecraft:go", "apple"]);
        let many = (0..15).map(|n| format!("{n:02}")).collect();
        let mut list = SuggestList::new(String::new(), 0, 0, many);
        list.select(-1);
        assert_eq!((list.selected, list.offset), (14, 5));
        list.select(1);
        assert_eq!((list.selected, list.offset), (0, 0));
        list.scroll(9);
        assert_eq!(list.offset, 5);
    }
}
