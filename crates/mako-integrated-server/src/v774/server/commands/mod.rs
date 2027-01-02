//! What a player can type after the slash in an own world: one file for each group of commands.
//! Which words there are, and what they may be followed by, is the game's own command report; every
//! answer is recorded (`1.21.11-own-commands`, run 52155847355).

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::{
    COMMAND_NODE_ARGUMENT, COMMAND_NODE_LITERAL, COMMAND_NODE_ROOT, CommandNode, CommandProperties,
};

mod block;
mod entities;
mod experience;
mod fill;
mod info;
mod item;
mod items;
mod mode;
mod node;
mod place;
mod setblock;
mod talk;
mod teleport;
mod time;
mod who;
mod words;

use self::node::Node;
use self::words::{Parsed, Refusal, Words, refusal_lines, wrong};
use super::State;
use crate::v774::commands::tr;
use crate::v774::session::{Output, SessionError};

const GROUPS: &[&[Entry]] = &[
    entities::ENTRIES,
    experience::ENTRIES,
    fill::ENTRIES,
    info::ENTRIES,
    items::ENTRIES,
    mode::ENTRIES,
    setblock::ENTRIES,
    talk::ENTRIES,
    teleport::ENTRIES,
    time::ENTRIES,
];

struct Entry {
    /// The command and its other names.
    names: &'static [&'static str],
    /// Whether it is there without the right to use commands.
    everybody: bool,
    tree: fn(&'static str) -> Node,
    /// Understands what stands behind the name. It changes nothing.
    read: fn(&mut Words<'_>, &State) -> Parsed<Ready>,
}

/// An understood command, which can run more than once.
type Ready = Box<dyn Fn(&mut State, &Source, &mut Output) -> Result<Answer, SessionError> + Send>;

type Answer = Result<Vec<Nbt>, Refusal>;

/// Who runs a command.
struct Source {
    player: u64,
}

impl Source {
    fn here(&self, state: &State) -> [f64; 3] {
        state
            .peers
            .get(&self.player)
            .map_or([0.0; 3], |peer| peer.session.position())
    }

    /// Yaw and pitch.
    fn look(&self, state: &State) -> (f32, f32) {
        state.peers.get(&self.player).map_or((0.0, 0.0), |peer| {
            (peer.session.yaw(), peer.session.pitch())
        })
    }
}

fn done(lines: Vec<Nbt>) -> Result<Answer, SessionError> {
    Ok(Ok(lines))
}

fn one(line: Nbt) -> Result<Answer, SessionError> {
    done(vec![line])
}

fn refuse(key: &str, with: Vec<Nbt>) -> Refusal {
    Refusal {
        reason: tr(key, with),
        at: None,
    }
}

/// The commands there are; without the right to use commands only those for everybody.
fn entries(full_rights: bool) -> impl Iterator<Item = &'static Entry> {
    let all = GROUPS.iter().copied().flatten();
    all.filter(move |entry| full_rights || entry.everybody)
}

impl State {
    /// Runs a typed command and answers the player `id` in the chat.
    pub(super) fn run_command(
        &mut self,
        id: u64,
        typed: &str,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let answer = match self.understand(id, typed) {
            Ok(run) => run(self, &Source { player: id }, out)?,
            Err(refusal) => Err(refusal),
        };
        let lines = answer.unwrap_or_else(|refusal| refusal_lines(typed, &refusal));
        for content in lines {
            out.send(&play_cb::SystemChat {
                content,
                action_bar: false,
            })?;
        }
        Ok(())
    }

    /// Understands a typed command, without its slash.
    fn understand(&self, id: u64, typed: &str) -> Parsed<Ready> {
        let allowed = self
            .peers
            .get(&id)
            .is_some_and(|peer| peer.session.may_command());
        let mut words = Words::new(typed, allowed);
        let (_, name) = words.take().unwrap_or((0, ""));
        let entry = entries(allowed)
            .find(|entry| entry.names.contains(&name))
            .ok_or_else(|| wrong("command.unknown.command", Vec::new(), 0))?;
        let ready = (entry.read)(&mut words, self)?;
        words.finish()?;
        Ok(ready)
    }
}

/// The tree of all commands, for the client's colours, suggestions and its question which text
/// it signs.
pub(in crate::v774) fn tree(full_rights: bool) -> play_cb::Commands {
    fn add(nodes: &mut Vec<CommandNode>, node: Node) -> i32 {
        let children = node
            .children
            .into_iter()
            .map(|child| add(nodes, child))
            .collect();
        let (parser, properties) = node.parser.unzip();
        nodes.push(CommandNode {
            kind: if parser.is_some() {
                COMMAND_NODE_ARGUMENT
            } else {
                COMMAND_NODE_LITERAL
            },
            executable: node.runs,
            restricted: false,
            children,
            redirect: None,
            name: Some(node.name.into()),
            parser,
            properties: properties.unwrap_or(CommandProperties::None),
            suggestion: None,
        });
        nodes.len() as i32 - 1
    }
    let mut nodes = Vec::new();
    let children = entries(full_rights)
        .flat_map(|entry| entry.names.iter().map(|name| (entry.tree)(name)))
        .map(|node| add(&mut nodes, node))
        .collect();
    nodes.push(CommandNode {
        kind: COMMAND_NODE_ROOT,
        executable: false,
        restricted: false,
        children,
        redirect: None,
        name: None,
        parser: None,
        properties: CommandProperties::None,
        suggestion: None,
    });
    let root = nodes.len() as i32 - 1;
    play_cb::Commands { nodes, root }
}
