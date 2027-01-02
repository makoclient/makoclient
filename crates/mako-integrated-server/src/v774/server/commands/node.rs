//! The parts of the tree the client completes against.

use mako_protocol::v774::play::CommandProperties;

/// One node of the tree the client completes against.
pub(super) struct Node {
    pub(super) name: &'static str,
    pub(super) parser: Option<(i32, CommandProperties)>,
    pub(super) runs: bool,
    pub(super) children: Vec<Node>,
}

pub(super) fn word(name: &'static str, runs: bool, children: Vec<Node>) -> Node {
    Node {
        name,
        parser: None,
        runs,
        children,
    }
}

pub(super) fn argument(
    name: &'static str,
    parser: i32,
    properties: CommandProperties,
    runs: bool,
    children: Vec<Node>,
) -> Node {
    Node {
        name,
        parser: Some((parser, properties)),
        runs,
        children,
    }
}

/// The parser numbers of the game's registry `command_argument_type`.
pub(super) mod parser {
    pub(in super::super) const INTEGER: i32 = 3;
    pub(in super::super) const ENTITY: i32 = 6;
    pub(in super::super) const BLOCK_POS: i32 = 8;
    pub(in super::super) const VEC3: i32 = 10;
    pub(in super::super) const BLOCK_STATE: i32 = 12;
    pub(in super::super) const BLOCK_PREDICATE: i32 = 13;
    pub(in super::super) const ITEM_STACK: i32 = 14;
    pub(in super::super) const ITEM_PREDICATE: i32 = 15;
    pub(in super::super) const MESSAGE: i32 = 20;
    pub(in super::super) const ROTATION: i32 = 29;
    pub(in super::super) const GAME_MODE: i32 = 42;
    pub(in super::super) const TIME: i32 = 43;
    pub(in super::super) const RESOURCE: i32 = 46;
}

/// Flags of the entity parser: only one, only players.
pub(super) const ONE: u8 = 1;
pub(super) const PLAYERS: u8 = 2;

pub(super) fn players(runs: bool, children: Vec<Node>) -> Node {
    let properties = CommandProperties::Entity(PLAYERS);
    argument("targets", parser::ENTITY, properties, runs, children)
}

pub(super) fn message(name: &'static str) -> Node {
    let none = CommandProperties::None;
    argument(name, parser::MESSAGE, none, true, Vec::new())
}

pub(super) fn leaves(names: &[&'static str]) -> Vec<Node> {
    names
        .iter()
        .map(|name| word(name, true, Vec::new()))
        .collect()
}

pub(super) fn least(low: i32) -> CommandProperties {
    CommandProperties::Int {
        min: Some(low),
        max: None,
    }
}

pub(super) fn count(name: &'static str, low: i32) -> Node {
    argument(name, parser::INTEGER, least(low), true, Vec::new())
}
