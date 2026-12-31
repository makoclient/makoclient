use rustc_hash::FxHashSet;

pub mod banner_look;
pub mod biome;
pub mod blocks;
pub mod border;
pub mod breaks;
mod columns;
pub mod dragon;
pub mod entities;
pub mod flow;
pub mod hanging;
pub mod inventory;
pub mod item_data;
pub mod light;
pub mod maps;
pub mod model_state;
pub mod pistons;
pub mod players;
pub mod scoreboard;
pub mod sizes;
pub mod smoothing;
pub mod sound_type;
mod states;
pub mod tiles;

pub use banner_look::{BannerLook, MAX_BANNER_LAYERS};
pub use border::{Border, BorderMotion};
pub use breaks::BlockBreaks;
use columns::Columns;
pub use columns::takes_random_ticks;
pub use dragon::{DragonTrail, MOB_ENDER_DRAGON};
pub use entities::{
    EQUIPMENT_SLOTS, Entities, Entity, EntityKind, FLAG_BURNING, FixedPos, META_SLOTS, MetaValue,
    NO_ENTITY, OBJECT_ARMOR_STAND, OBJECT_FIREWORK, OBJECT_ITEM, OBJECT_ITEM_FRAME,
    PAINTING_TITLES, SKIN_PART_CAPE, SKIN_PARTS_ALL, SLOT_BOOTS, SLOT_CHESTPLATE, SLOT_HELD,
    SLOT_HELMET, SLOT_LEGGINGS, STAND_DEFAULT_POSE, STAND_PARTS, Worn, angle_degrees,
    painting_motive,
};
pub use hanging::{HangingBox, OBJECT_LEASH_KNOT};
pub use inventory::{Effect, Effects, Enchantment, Inventory, ItemStack};
pub use light::LightData;
pub use maps::{MAP_PIXELS, MAP_SIZE, MapData, MapIcon, MapPatch, Maps};
pub use players::{
    PlayerInfo, PlayerList, PlayerListUpdate, ProfileProperty, SkinModel, SkinTextures, SkullOwner,
};
pub use scoreboard::Scoreboard;
pub use sizes::{EntitySize, mob_size, object_size};
pub use smoothing::Smoothed;
use states::States;
pub use states::{BlockIter, Blocks};
pub use tiles::{ChestSound, Lid, StoredCommand, Tile, TileData, TileKind, Tiles};

pub const SECTION_SIZE: usize = 16;
pub const SECTION_VOLUME: usize = SECTION_SIZE * SECTION_SIZE * SECTION_SIZE;
pub const SECTIONS_PER_COLUMN: usize = 16;
pub const WORLD_HEIGHT: i32 = (SECTION_SIZE * SECTIONS_PER_COLUMN) as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlockState(pub u16);

impl BlockState {
    pub const AIR: Self = Self(0);

    pub const fn new(id: u16, meta: u8) -> Self {
        Self((id << 4) | (meta as u16 & 0xF))
    }

    pub const fn id(self) -> u16 {
        self.0 >> 4
    }

    pub const fn meta(self) -> u8 {
        (self.0 & 0xF) as u8
    }

    pub const fn is_air(self) -> bool {
        self.id() == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnPos {
    pub x: i32,
    pub z: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SectionPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

#[derive(Debug, Clone)]
pub struct Section {
    states: States,
    non_air: u16,
    block_light: LightData,
    sky_light: LightData,
}

impl Section {
    pub fn empty() -> Self {
        Self::empty_lit(0)
    }

    pub fn empty_lit(sky_light: u8) -> Self {
        Self {
            states: States::One(BlockState::AIR),
            non_air: 0,
            block_light: LightData::Uniform(0),
            sky_light: LightData::Uniform(sky_light),
        }
    }

    pub fn from_states(blocks: Box<[BlockState; SECTION_VOLUME]>) -> Self {
        Self::pack(&blocks)
    }

    /// Like `from_states`, from an array the caller keeps and can fill again.
    pub fn pack(blocks: &[BlockState; SECTION_VOLUME]) -> Self {
        let rows = blocks.as_chunks::<SECTION_SIZE>().0;
        Self::from_rows(|row| rows[row])
    }

    /// From block states as chunk packets carry them: two bytes each, low byte first.
    pub fn from_wire(bytes: &[u8; SECTION_VOLUME * 2]) -> Self {
        let rows = bytes.as_chunks::<{ SECTION_SIZE * 2 }>().0;
        Self::from_rows(|row| {
            let pairs = rows[row].as_chunks::<2>().0;
            std::array::from_fn(|x| BlockState(u16::from_le_bytes(pairs[x])))
        })
    }

    fn from_rows(row_at: impl Fn(usize) -> [BlockState; SECTION_SIZE]) -> Self {
        let (states, non_air) = States::pack(row_at);
        Self {
            states,
            non_air,
            block_light: LightData::Uniform(0),
            sky_light: LightData::Uniform(0),
        }
    }

    /// The same blocks without the light. The blocks are shared until one of the two changes them.
    pub fn blocks_only(&self) -> Self {
        Self {
            states: self.states.clone(),
            non_air: self.non_air,
            block_light: LightData::Uniform(0),
            sky_light: LightData::Uniform(0),
        }
    }

    pub fn same_blocks(&self, other: &Self) -> bool {
        self.non_air == other.non_air && self.states.same(&other.states)
    }

    pub fn block_light(&self) -> &LightData {
        &self.block_light
    }

    pub fn sky_light(&self) -> &LightData {
        &self.sky_light
    }

    pub fn set_light(&mut self, block_light: LightData, sky_light: LightData) {
        self.block_light = block_light;
        self.sky_light = sky_light;
    }

    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        (y << 8) | (z << 4) | x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockState {
        *self.states.at(Self::index(x, y, z))
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, state: BlockState) {
        let index = Self::index(x, y, z);
        let old = *self.states.at(index);
        if old == state {
            return;
        }
        match (old.is_air(), state.is_air()) {
            (true, false) => self.non_air += 1,
            (false, true) => self.non_air -= 1,
            _ => {}
        }
        self.states.set(index, state);
    }

    pub fn is_empty(&self) -> bool {
        self.non_air == 0
    }

    pub fn blocks(&self) -> Blocks<'_> {
        Blocks::new(&self.states)
    }

    /// The sixteen states along x at this height and depth.
    pub fn row(&self, y: usize, z: usize) -> [BlockState; SECTION_SIZE] {
        self.states.row(Self::index(0, y, z))
    }

    pub fn states(&self) -> BlockIter<'_> {
        self.states.iter()
    }

    pub fn copy_states(&self, out: &mut [BlockState; SECTION_VOLUME]) {
        self.states.copy_to(out);
    }

    /// Whether a state that passes `wanted` can be in here. `false` is certain; `true` may be
    /// about a state that was replaced since the section was packed.
    pub fn may_contain(&self, wanted: impl FnMut(BlockState) -> bool) -> bool {
        self.states.may_contain(wanted)
    }
}

#[derive(Debug, Clone)]
pub struct Column {
    pub sections: [Option<Section>; SECTIONS_PER_COLUMN],
    pub biomes: Option<Box<[u8; 256]>>,
}

impl Column {
    pub fn empty() -> Self {
        Self {
            sections: std::array::from_fn(|_| None),
            biomes: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Medium {
    #[default]
    Air,
    Water,
    Lava,
}

#[derive(Debug, Default)]
pub struct World {
    columns: Columns,
    pub entities: Entities,
    pub players: PlayerList,
    pub inventory: Inventory,
    pub effects: Effects,
    pub scoreboard: Scoreboard,
    skyless: bool,
    pub breaks: BlockBreaks,
    pub tiles: Tiles,
    pub moving: pistons::MovingBlocks,
    pub maps: Maps,
    pub border: Border,
    edited: FxHashSet<ColumnPos>,
    changes: Option<Vec<[i32; 3]>>,
    revision_clock: u32,
    queues: light::Queues,
}

fn next_revision(clock: u32) -> u32 {
    clock.checked_add(1).unwrap_or(1)
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_column(&mut self, pos: ColumnPos, column: Column) {
        let kept = self.tiles.column_data(pos);
        self.tiles.remove_column(pos);
        for (y, section) in column.sections.iter().enumerate() {
            if let Some(section) = section {
                self.tiles.add_section(pos.x, y as i32, pos.z, section);
            }
        }
        self.tiles.restore_data(kept);
        self.revision_clock = next_revision(self.revision_clock);
        self.columns.insert(pos, self.revision_clock, column);
    }

    pub fn column_revision(&self, pos: ColumnPos) -> u32 {
        self.columns.loaded(pos).map_or(0, |loaded| loaded.revision)
    }

    pub fn take_column(&mut self, pos: ColumnPos) -> Option<Column> {
        self.columns.remove(pos)
    }

    pub fn remove_column(&mut self, pos: ColumnPos) -> Option<Column> {
        self.edited.remove(&pos);
        self.tiles.remove_column(pos);
        self.columns.remove(pos)
    }

    pub fn is_edited(&self, pos: ColumnPos) -> bool {
        self.edited.contains(&pos)
    }

    pub fn take_edited_columns(&mut self) -> Vec<ColumnPos> {
        self.edited.drain().collect()
    }

    pub fn track_changes(&mut self) {
        self.changes.get_or_insert_with(Vec::new);
    }

    pub fn take_changes(&mut self, out: &mut Vec<[i32; 3]>) {
        if let Some(changes) = &mut self.changes {
            out.append(changes);
        }
    }

    #[inline]
    pub fn column(&self, pos: ColumnPos) -> Option<&Column> {
        self.columns.get(pos)
    }

    pub fn columns(&self) -> impl Iterator<Item = (&ColumnPos, &Column)> {
        self.columns.iter()
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    /// The column and one bit per section that can hold a block with random ticks.
    #[inline]
    pub fn ticking_sections(&self, pos: ColumnPos) -> Option<(&Column, u16)> {
        let loaded = self.columns.loaded(pos)?;
        Some((&loaded.column, loaded.ticking))
    }

    #[inline]
    pub fn section(&self, pos: SectionPos) -> Option<&Section> {
        if !(0..SECTIONS_PER_COLUMN as i32).contains(&pos.y) {
            return None;
        }
        self.columns.get(ColumnPos { x: pos.x, z: pos.z })?.sections[pos.y as usize].as_ref()
    }

    #[inline]
    pub fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        if !(0..WORLD_HEIGHT).contains(&y) {
            return BlockState::AIR;
        }
        let pos = SectionPos {
            x: x >> 4,
            y: y >> 4,
            z: z >> 4,
        };
        self.section(pos).map_or(BlockState::AIR, |s| {
            s.get((x & 15) as usize, (y & 15) as usize, (z & 15) as usize)
        })
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> Option<SectionPos> {
        if !(0..WORLD_HEIGHT).contains(&y) {
            return None;
        }
        let sky = self.default_sky_light();
        let pos = ColumnPos {
            x: x >> 4,
            z: z >> 4,
        };
        let loaded = self.columns.loaded_mut(pos)?;
        self.revision_clock = next_revision(self.revision_clock);
        loaded.revision = self.revision_clock;
        loaded.ticking |= u16::from(takes_random_ticks(state)) << (y >> 4);
        let section = loaded.column.sections[(y >> 4) as usize]
            .get_or_insert_with(|| Section::empty_lit(sky));
        let (lx, ly, lz) = ((x & 15) as usize, (y & 15) as usize, (z & 15) as usize);
        let old = section.get(lx, ly, lz);
        section.set(lx, ly, lz, state);
        if tiles::kind_of(old.id()).is_some() || tiles::kind_of(state.id()).is_some() {
            self.tiles.set_block([x, y, z], state);
        }
        if let Some(changes) = &mut self.changes {
            changes.push([x, y, z]);
        }
        self.edited.insert(pos);
        Some(SectionPos {
            x: x >> 4,
            y: y >> 4,
            z: z >> 4,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_revisions_change_with_edits_and_vanish_with_the_column() {
        let pos = ColumnPos { x: 0, z: 0 };
        let mut world = World::new();
        assert_eq!(world.column_revision(pos), 0);
        world.insert_column(pos, Column::empty());
        let first = world.column_revision(pos);
        assert_ne!(first, 0);
        world.set_block(1, 2, 3, BlockState::new(1, 0));
        let second = world.column_revision(pos);
        assert!(second != 0 && second != first);
        world.insert_column(pos, Column::empty());
        assert_ne!(world.column_revision(pos), second);
        world.remove_column(pos);
        assert_eq!(world.column_revision(pos), 0);
    }

    #[test]
    fn block_state_packs_id_and_meta() {
        let s = BlockState::new(35, 14);
        assert_eq!((s.id(), s.meta()), (35, 14));
        assert!(!s.is_air());
        assert!(BlockState::AIR.is_air());
    }

    #[test]
    fn set_and_get_block_across_sections() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: -1, z: 2 }, Column::empty());
        let stone = BlockState::new(1, 0);
        let dirty = world.set_block(-5, 70, 40, stone);
        assert_eq!(dirty, Some(SectionPos { x: -1, y: 4, z: 2 }));
        assert_eq!(world.block(-5, 70, 40), stone);
        assert_eq!(world.block(-5, 71, 40), BlockState::AIR);
        assert_eq!(world.block(0, 70, 0), BlockState::AIR);
        assert_eq!(world.set_block(0, 300, 0, stone), None);
    }

    #[test]
    fn a_section_ticks_from_the_first_block_that_can() {
        let mut world = World::new();
        let pos = ColumnPos { x: 0, z: 0 };
        assert!(world.ticking_sections(pos).is_none());
        let mut column = Column::empty();
        let mut section = Section::empty();
        section.set(3, 4, 5, BlockState::new(1, 0));
        column.sections[2] = Some(section.clone());
        section.set(3, 5, 5, BlockState::new(2, 0));
        column.sections[4] = Some(section);
        world.insert_column(pos, column);
        let ticking = |world: &World| world.ticking_sections(pos).unwrap().1;
        assert_eq!(ticking(&world), 1 << 4);
        world.set_block(1, 255, 1, BlockState::new(1, 0));
        assert_eq!(ticking(&world), 1 << 4);
        world.set_block(1, 255, 1, BlockState::new(18, 0));
        assert_eq!(ticking(&world), 1 << 4 | 1 << 15);
        world.insert_column(pos, Column::empty());
        assert_eq!(ticking(&world), 0);
        world.insert_column(ColumnPos { x: 7, z: 7 }, Column::empty());
        assert_eq!(world.column_count(), world.columns().count());
        assert_eq!(world.column_count(), 2);
    }

    #[test]
    fn edits_are_reported_once_per_column() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.insert_column(ColumnPos { x: 1, z: 0 }, Column::empty());
        assert!(world.take_edited_columns().is_empty());
        let stone = BlockState::new(1, 0);
        world.set_block(1, 70, 1, stone);
        world.set_block(2, 70, 2, stone);
        assert_eq!(world.take_edited_columns(), vec![ColumnPos { x: 0, z: 0 }]);
        assert!(world.take_edited_columns().is_empty());
        world.set_block(17, 70, 1, stone);
        world.remove_column(ColumnPos { x: 1, z: 0 });
        assert!(world.take_edited_columns().is_empty());
    }

    #[test]
    fn changes_are_recorded_only_after_tracking_starts() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        let stone = BlockState::new(1, 0);
        let mut seen = Vec::new();
        world.set_block(1, 70, 1, stone);
        world.take_changes(&mut seen);
        assert!(seen.is_empty());
        world.track_changes();
        world.set_block(2, 70, 2, stone);
        world.set_block(3, 71, 3, BlockState::AIR);
        world.take_changes(&mut seen);
        assert_eq!(seen, vec![[2, 70, 2], [3, 71, 3]]);
        seen.clear();
        world.take_changes(&mut seen);
        assert!(seen.is_empty());
    }

    #[test]
    fn column_update_keeps_tile_data_for_unchanged_blocks() {
        let pos = ColumnPos { x: 0, z: 0 };
        let mut world = World::new();
        world.insert_column(pos, Column::empty());
        world.set_block(1, 70, 1, BlockState::new(63, 4));
        world.set_block(2, 70, 2, BlockState::new(63, 4));
        let lines = ["a".to_string(), String::new(), String::new(), String::new()];
        world.tiles.set_data(
            [1, 70, 1],
            tiles::TileData::Sign {
                lines: lines.clone(),
            },
        );
        world.tiles.set_data(
            [2, 70, 2],
            tiles::TileData::Sign {
                lines: lines.clone(),
            },
        );
        let mut column = world.take_column(pos).unwrap();
        column.sections[4]
            .as_mut()
            .unwrap()
            .set(2, 6, 2, BlockState::new(1, 0));
        world.insert_column(pos, column);
        assert_eq!(
            world.tiles.get([1, 70, 1]).map(|t| &t.data),
            Some(&tiles::TileData::Sign { lines })
        );
        assert!(world.tiles.get([2, 70, 2]).is_none());
    }

    #[test]
    fn section_tracks_non_air_count() {
        let mut s = Section::empty();
        assert!(s.is_empty());
        s.set(1, 2, 3, BlockState::new(1, 0));
        assert!(!s.is_empty());
        s.set(1, 2, 3, BlockState::AIR);
        assert!(s.is_empty());
    }

    #[test]
    fn a_section_reads_the_same_from_states_and_from_wire_bytes() {
        let states: Box<[BlockState; SECTION_VOLUME]> =
            Box::new(std::array::from_fn(|i| BlockState::new(i as u16 / 40, 3)));
        let mut bytes = Box::new([0u8; SECTION_VOLUME * 2]);
        for (pair, state) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(states.iter()) {
            *pair = state.0.to_le_bytes();
        }
        let from_wire = Section::from_wire(&bytes);
        let mut copy = Box::new([BlockState::AIR; SECTION_VOLUME]);
        from_wire.copy_states(&mut copy);
        assert!(copy == states);
        assert!(from_wire.row(5, 9)[..] == states[Section::index(0, 5, 9)..][..SECTION_SIZE]);
        assert!(from_wire.may_contain(|state| state.id() == 100));
        assert!(!from_wire.may_contain(|state| state.id() == 103));
        let from_states = Section::from_states(states);
        assert!(from_states.states().eq(from_wire.states()));
        assert_eq!(from_states.non_air, from_wire.non_air);
        assert_eq!(usize::from(from_states.non_air), SECTION_VOLUME - 40);
    }
}
