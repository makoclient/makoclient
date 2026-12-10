use super::play::clientbound::Commands;
use super::play::{COMMAND_NODE_ARGUMENT, COMMAND_NODE_LITERAL, CommandNode, CommandProperties};

const PARSER_BOOL: i32 = 0;
const PARSER_FLOAT: i32 = 1;
const PARSER_DOUBLE: i32 = 2;
const PARSER_INT: i32 = 3;
const PARSER_LONG: i32 = 4;
const PARSER_STRING: i32 = 5;
const PARSER_BLOCK_POS: i32 = 8;
const PARSER_COLUMN_POS: i32 = 9;
const PARSER_VEC3: i32 = 10;
const PARSER_VEC2: i32 = 11;
const PARSER_MESSAGE: i32 = 20;
const PARSER_ROTATION: i32 = 29;
const STRING_QUOTABLE: i32 = 1;
const STRING_GREEDY: i32 = 2;
const MAX_STEPS: usize = 64;

pub fn signable_arguments(commands: &Commands, line: &str) -> Vec<(String, String)> {
    let nodes = &commands.nodes;
    let mut signed = Vec::new();
    let Some(mut node) = usize::try_from(commands.root)
        .ok()
        .and_then(|index| nodes.get(index))
    else {
        return signed;
    };
    let mut cursor = 0;
    for _ in 0..MAX_STEPS {
        if cursor >= line.len() {
            break;
        }
        let children = match node.redirect {
            Some(target) => match usize::try_from(target).ok().and_then(|i| nodes.get(i)) {
                Some(target) => &target.children,
                None => break,
            },
            None => &node.children,
        };
        let rest = &line[cursor..];
        let word_end = rest.find(' ').unwrap_or(rest.len());
        let word = &rest[..word_end];
        let child = |index: i32| usize::try_from(index).ok().and_then(|i| nodes.get(i));
        let literal = children.iter().filter_map(|&c| child(c)).find(|candidate| {
            candidate.kind == COMMAND_NODE_LITERAL && candidate.name.as_deref() == Some(word)
        });
        let (next, consumed) = match literal {
            Some(next) => (next, word_end),
            None => {
                let argument = children.iter().filter_map(|&c| child(c)).find_map(|next| {
                    if next.kind != COMMAND_NODE_ARGUMENT {
                        return None;
                    }
                    consume(next, rest).map(|consumed| (next, consumed))
                });
                match argument {
                    Some(found) => found,
                    None => break,
                }
            }
        };
        if next.parser == Some(PARSER_MESSAGE)
            && let Some(name) = &next.name
        {
            signed.push((name.clone(), rest[..consumed].to_string()));
        }
        cursor += consumed;
        if cursor < line.len() {
            if line.as_bytes()[cursor] != b' ' {
                break;
            }
            cursor += 1;
        }
        node = next;
    }
    signed
}

fn consume(node: &CommandNode, rest: &str) -> Option<usize> {
    let parser = node.parser?;
    match parser {
        PARSER_MESSAGE => Some(rest.len()),
        PARSER_STRING => match node.properties {
            CommandProperties::StringMode(STRING_GREEDY) => Some(rest.len()),
            CommandProperties::StringMode(STRING_QUOTABLE) if rest.starts_with(['"', '\'']) => {
                quoted_len(rest)
            }
            _ => token_len(rest),
        },
        PARSER_BOOL => token_len(rest).filter(|&n| matches!(&rest[..n], "true" | "false")),
        PARSER_INT | PARSER_LONG => token_len(rest).filter(|&n| rest[..n].parse::<i64>().is_ok()),
        PARSER_FLOAT | PARSER_DOUBLE => {
            token_len(rest).filter(|&n| rest[..n].parse::<f64>().is_ok())
        }
        PARSER_BLOCK_POS | PARSER_VEC3 => tokens_len(rest, 3),
        PARSER_COLUMN_POS | PARSER_VEC2 | PARSER_ROTATION => tokens_len(rest, 2),
        _ => token_len(rest),
    }
}

fn tokens_len(rest: &str, count: usize) -> Option<usize> {
    let mut end = token_len(rest)?;
    for _ in 1..count {
        if rest.as_bytes().get(end) != Some(&b' ') {
            return None;
        }
        end += 1;
        end += token_len(&rest[end..])?;
    }
    Some(end)
}

fn token_len(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut quote = 0u8;
    let mut escaped = false;
    let mut end = 0;
    while end < bytes.len() {
        let byte = bytes[end];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
        } else {
            match byte {
                b' ' if depth == 0 => break,
                b'"' | b'\'' => quote = byte,
                b'[' | b'{' | b'(' => depth += 1,
                b']' | b'}' | b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        end += 1;
    }
    (end > 0).then_some(end)
}

fn quoted_len(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let quote = *bytes.first()?;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == quote {
            return Some(index + 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        kind: u8,
        name: &str,
        children: &[i32],
        redirect: Option<i32>,
        parser: Option<i32>,
        properties: CommandProperties,
    ) -> CommandNode {
        CommandNode {
            kind,
            executable: true,
            restricted: false,
            children: children.to_vec(),
            redirect,
            name: (!name.is_empty()).then(|| name.to_string()),
            parser,
            properties,
            suggestion: None,
        }
    }

    fn literal(name: &str, children: &[i32], redirect: Option<i32>) -> CommandNode {
        node(
            COMMAND_NODE_LITERAL,
            name,
            children,
            redirect,
            None,
            CommandProperties::None,
        )
    }

    fn argument(name: &str, parser: i32, children: &[i32]) -> CommandNode {
        node(
            COMMAND_NODE_ARGUMENT,
            name,
            children,
            None,
            Some(parser),
            CommandProperties::None,
        )
    }

    fn tree() -> Commands {
        Commands {
            root: 0,
            nodes: vec![
                node(
                    0,
                    "",
                    &[1, 2, 4, 7, 10, 12, 14],
                    None,
                    None,
                    CommandProperties::None,
                ),
                literal("say", &[3], None),
                literal("msg", &[5], None),
                argument("message", PARSER_MESSAGE, &[]),
                literal("execute", &[8], None),
                node(
                    COMMAND_NODE_ARGUMENT,
                    "targets",
                    &[6],
                    None,
                    Some(6),
                    CommandProperties::Entity(0),
                ),
                argument("message", PARSER_MESSAGE, &[]),
                literal("tp", &[9], None),
                literal("run", &[], Some(0)),
                argument("location", PARSER_VEC3, &[]),
                literal("loop", &[11], None),
                literal("loop", &[11], Some(10)),
                literal("give", &[13], None),
                argument("amount", PARSER_INT, &[3]),
                literal("title", &[15], None),
                node(
                    COMMAND_NODE_ARGUMENT,
                    "text",
                    &[3],
                    None,
                    Some(PARSER_STRING),
                    CommandProperties::StringMode(STRING_QUOTABLE),
                ),
            ],
        }
    }

    fn signed(line: &str) -> Vec<(String, String)> {
        signable_arguments(&tree(), line)
    }

    fn pair(name: &str, value: &str) -> (String, String) {
        (name.to_string(), value.to_string())
    }

    #[test]
    fn a_message_argument_takes_the_rest_of_the_line() {
        assert_eq!(signed("say hi there"), [pair("message", "hi there")]);
        assert_eq!(signed("say  two spaces"), [pair("message", " two spaces")]);
    }

    #[test]
    fn arguments_before_the_message_are_skipped_by_their_parser() {
        assert_eq!(
            signed("msg Alex hello world"),
            [pair("message", "hello world")]
        );
        assert_eq!(
            signed("msg @a[name=\"a b\",limit=1] hi"),
            [pair("message", "hi")]
        );
        assert_eq!(signed("give 5 hello"), [pair("message", "hello")]);
        assert_eq!(
            signed("title \"two words\" hello"),
            [pair("message", "hello")]
        );
    }

    #[test]
    fn redirects_follow_into_the_target_commands() {
        assert_eq!(signed("execute run say hi"), [pair("message", "hi")]);
        assert_eq!(
            signed("execute run execute run say hi"),
            [pair("message", "hi")]
        );
    }

    #[test]
    fn commands_without_a_message_argument_sign_nothing() {
        assert!(signed("tp 1 2 3").is_empty());
        assert!(signed("tp ~ ~1 ~-2").is_empty());
        assert!(signed("help").is_empty());
        assert!(signed("").is_empty());
        assert!(signed("say").is_empty());
        assert!(signed("say ").is_empty());
        assert!(signed("give notanumber hello").is_empty());
        assert!(signed("tp 1 2").is_empty());
    }

    #[test]
    fn hostile_trees_and_lines_end_quickly() {
        let looping = "loop ".repeat(10_000);
        assert!(signed(&looping).is_empty());
        let broken = Commands {
            root: 9,
            nodes: tree().nodes,
        };
        assert!(signable_arguments(&broken, "say hi").is_empty());
        let dangling = Commands {
            root: 0,
            nodes: vec![literal("say", &[40], Some(40))],
        };
        assert!(signable_arguments(&dangling, "say hi").is_empty());
        assert!(signed("msg @a[name=\"unterminated hi").is_empty());
    }
}
