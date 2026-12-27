use crate::spawner::{RESTART_DELAY, SpawnerSpin};
use rustc_hash::FxHashMap;

use crate::{BlockState, ColumnPos, SECTION_SIZE, Section, SkullOwner};

pub const CHEST: u16 = 54;
pub const TRAPPED_CHEST: u16 = 146;
pub const ENDER_CHEST: u16 = 130;
pub const STANDING_SIGN: u16 = 63;
pub const WALL_SIGN: u16 = 68;
pub const SKULL: u16 = 144;
pub const STANDING_BANNER: u16 = 176;
pub const WALL_BANNER: u16 = 177;
pub const BEACON: u16 = 138;
pub const MOB_SPAWNER: u16 = 52;
pub const ENCHANTING_TABLE: u16 = 116;
pub const END_PORTAL: u16 = 119;
pub const FLOWER_POT: u16 = 140;

pub const LID_STEP: f32 = 0.1;
pub const MAX_PATTERNS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileKind {
    Chest,
    TrappedChest,
    EnderChest,
    Sign,
    Skull,
    Banner,
    Beacon,
    Spawner,
    EnchantingTable,
    EndPortal,
    FlowerPot,
}

pub const fn kind_of(id: u16) -> Option<TileKind> {
    Some(match id {
        CHEST => TileKind::Chest,
        TRAPPED_CHEST => TileKind::TrappedChest,
        ENDER_CHEST => TileKind::EnderChest,
        STANDING_SIGN | WALL_SIGN => TileKind::Sign,
        SKULL => TileKind::Skull,
        STANDING_BANNER | WALL_BANNER => TileKind::Banner,
        BEACON => TileKind::Beacon,
        MOB_SPAWNER => TileKind::Spawner,
        ENCHANTING_TABLE => TileKind::EnchantingTable,
        END_PORTAL => TileKind::EndPortal,
        FLOWER_POT => TileKind::FlowerPot,
        _ => return None,
    })
}

pub const fn has_lid(kind: TileKind) -> bool {
    matches!(
        kind,
        TileKind::Chest | TileKind::TrappedChest | TileKind::EnderChest
    )
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum TileData {
    #[default]
    None,
    Sign {
        lines: [String; 4],
    },
    Skull {
        kind: u8,
        rotation: u8,
        owner: Option<SkullOwner>,
    },
    Banner {
        base: u8,
        patterns: Vec<(String, u8)>,
    },
    Beacon {
        levels: i32,
    },
    Spawner {
        mob: String,
        /// Ticks until it spawns the next mobs.
        delay: i32,
    },
    FlowerPot {
        contents: u8,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub kind: TileKind,
    pub block: BlockState,
    pub data: TileData,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lid {
    pub users: u8,
    pub angle: f32,
    pub previous: f32,
}

impl Lid {
    pub fn step(&mut self) {
        self.previous = self.angle;
        let opening = self.users > 0;
        if (opening && self.angle < 1.0) || (!opening && self.angle > 0.0) {
            let delta = if opening { LID_STEP } else { -LID_STEP };
            self.angle = (self.angle + delta).clamp(0.0, 1.0);
        }
    }

    pub fn at_rest(&self) -> bool {
        self.users == 0 && self.angle == 0.0 && self.previous == 0.0
    }

    pub fn smoothed(&self, partial: f32) -> f32 {
        self.previous + (self.angle - self.previous) * partial
    }
}

pub fn lid_rotation(smoothed: f32) -> f32 {
    let open = 1.0 - smoothed;
    (1.0 - open * open * open) * std::f32::consts::FRAC_PI_2
}

pub const MAX_PENDING_SOUNDS: usize = 64;
const CLOSE_POINT: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChestSound {
    pub at: [f64; 3],
    pub opened: bool,
}

fn sound_origin(tiles: &FxHashMap<[i32; 3], Tile>, at: [i32; 3]) -> Option<[f64; 3]> {
    let block = tiles.get(&at)?.block.id();
    let mut centre = [
        f64::from(at[0]) + 0.5,
        f64::from(at[1]) + 0.5,
        f64::from(at[2]) + 0.5,
    ];
    if block == ENDER_CHEST {
        return Some(centre);
    }
    let same = |dx: i32, dz: i32| {
        tiles
            .get(&[at[0] + dx, at[1], at[2] + dz])
            .is_some_and(|tile| tile.block.id() == block)
    };
    if same(-1, 0) || same(0, -1) {
        return None;
    }
    if same(1, 0) {
        centre[0] += 0.5;
    }
    if same(0, 1) {
        centre[2] += 0.5;
    }
    Some(centre)
}

/// A spawner works while a player is this close.
const SPAWNER_RANGE: f64 = 16.0;

#[derive(Debug, Default)]
pub struct Tiles {
    tiles: FxHashMap<[i32; 3], Tile>,
    lids: FxHashMap<[i32; 3], Lid>,
    spins: FxHashMap<[i32; 3], SpawnerSpin>,
    by_column: FxHashMap<ColumnPos, Vec<[i32; 3]>>,
    sounds: Vec<ChestSound>,
    version: u64,
}

const fn tile_column(at: [i32; 3]) -> ColumnPos {
    ColumnPos {
        x: at[0] >> 4,
        z: at[2] >> 4,
    }
}

impl Tiles {
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn get(&self, at: [i32; 3]) -> Option<&Tile> {
        self.tiles.get(&at)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[i32; 3], &Tile)> {
        self.tiles.iter()
    }

    pub fn flower_pots(&self) -> impl Iterator<Item = ([i32; 3], u8)> + '_ {
        self.tiles.iter().filter_map(|(at, tile)| match tile.data {
            TileData::FlowerPot { contents } if tile.kind == TileKind::FlowerPot => {
                Some((*at, contents))
            }
            _ => None,
        })
    }

    pub fn lid(&self, at: [i32; 3]) -> Option<&Lid> {
        self.lids.get(&at)
    }

    pub fn animating(&self) -> impl Iterator<Item = (&[i32; 3], &Lid)> {
        self.lids.iter().filter(|(_, lid)| !lid.at_rest())
    }

    pub fn animating_count(&self) -> usize {
        self.lids.values().filter(|lid| !lid.at_rest()).count()
    }

    pub fn set_block(&mut self, at: [i32; 3], state: BlockState) -> bool {
        match kind_of(state.id()) {
            Some(kind) => {
                let keep = self
                    .tiles
                    .get(&at)
                    .filter(|tile| tile.kind == kind && tile.block.id() == state.id());
                let data = keep.map(|tile| tile.data.clone()).unwrap_or_default();
                let tile = Tile {
                    kind,
                    block: state,
                    data,
                };
                if self.tiles.get(&at) == Some(&tile) {
                    return false;
                }
                if self.tiles.insert(at, tile).is_none() {
                    self.by_column.entry(tile_column(at)).or_default().push(at);
                }
                if !has_lid(kind) {
                    self.lids.remove(&at);
                }
                if kind == TileKind::Spawner {
                    self.spins.entry(at).or_default();
                }
                self.version += 1;
                true
            }
            None => self.remove(at),
        }
    }

    pub fn remove(&mut self, at: [i32; 3]) -> bool {
        self.lids.remove(&at);
        let removed = self.tiles.remove(&at).is_some();
        if removed {
            let col = tile_column(at);
            if let Some(positions) = self.by_column.get_mut(&col) {
                if let Some(idx) = positions.iter().position(|&p| p == at) {
                    positions.swap_remove(idx);
                }
                if positions.is_empty() {
                    self.by_column.remove(&col);
                }
            }
            self.version += 1;
        }
        removed
    }

    pub fn spin(&self, at: [i32; 3]) -> SpawnerSpin {
        self.spins.get(&at).copied().unwrap_or_default()
    }

    pub fn spawner_spawned(&mut self, at: [i32; 3]) {
        self.spins.entry(at).or_default().delay = RESTART_DELAY;
    }

    /// Turns the mobs in the spawners that have a player in reach, and names those to `on_turn`.
    pub fn tick_spawners(&mut self, players: &[[f64; 3]], mut on_turn: impl FnMut([i32; 3])) {
        let in_reach = |centre: [f64; 3]| {
            players.iter().any(|at| {
                let away: f64 = at.iter().zip(centre).map(|(a, b)| (a - b).powi(2)).sum();
                away < SPAWNER_RANGE * SPAWNER_RANGE
            })
        };
        let tiles = &self.tiles;
        self.spins
            .retain(|at, _| tiles.get(at).is_some_and(|t| t.kind == TileKind::Spawner));
        for (at, spin) in &mut self.spins {
            if in_reach(at.map(|v| f64::from(v) + 0.5)) {
                spin.tick();
                on_turn(*at);
            }
        }
    }

    pub fn set_data(&mut self, at: [i32; 3], data: TileData) -> bool {
        if let TileData::Spawner { delay, .. } = data
            && self.tiles.get(&at).is_some_and(|tile| tile.data != data)
        {
            self.spins.entry(at).or_default().delay = delay;
        }
        match self.tiles.get_mut(&at) {
            Some(tile) if tile.data != data => {
                tile.data = data;
                self.version += 1;
                true
            }
            _ => false,
        }
    }

    pub fn open_lid(&mut self, at: [i32; 3], users: u8) -> bool {
        match self.tiles.get(&at) {
            Some(tile) if has_lid(tile.kind) => {
                if users == 0 && !self.lids.contains_key(&at) {
                    return true;
                }
                let lid = self.lids.entry(at).or_default();
                let was_resting = lid.at_rest();
                lid.users = users;
                if was_resting != lid.at_rest() {
                    self.version += 1;
                }
                true
            }
            _ => false,
        }
    }

    pub fn drain_sounds(&mut self) -> std::vec::Drain<'_, ChestSound> {
        self.sounds.drain(..)
    }

    pub fn tick(&mut self) {
        let before = self.lids.len();
        let tiles = &self.tiles;
        let sounds = &mut self.sounds;
        self.lids.retain(|&at, lid| {
            let starting = lid.users > 0 && lid.angle == 0.0;
            let was = lid.angle;
            lid.step();
            let closing = lid.angle < CLOSE_POINT && was >= CLOSE_POINT;
            if (starting || closing)
                && sounds.len() < MAX_PENDING_SOUNDS
                && let Some(origin) = sound_origin(tiles, at)
            {
                sounds.push(ChestSound {
                    at: origin,
                    opened: starting,
                });
            }
            !lid.at_rest()
        });
        if self.lids.len() != before {
            self.version += 1;
        }
    }

    pub fn add_section(
        &mut self,
        section_x: i32,
        section_y: i32,
        section_z: i32,
        section: &Section,
    ) {
        if section.is_empty() {
            return;
        }
        let base = [
            section_x * SECTION_SIZE as i32,
            section_y * SECTION_SIZE as i32,
            section_z * SECTION_SIZE as i32,
        ];
        for (index, state) in section.blocks().iter().enumerate() {
            if kind_of(state.id()).is_none() {
                continue;
            }
            let at = [
                base[0] + (index & 15) as i32,
                base[1] + (index >> 8) as i32,
                base[2] + ((index >> 4) & 15) as i32,
            ];
            self.set_block(at, *state);
        }
    }

    pub fn remove_column(&mut self, pos: ColumnPos) {
        let Some(positions) = self.by_column.remove(&pos) else {
            return;
        };
        let mut any = false;
        for at in positions {
            any |= self.tiles.remove(&at).is_some();
            self.lids.remove(&at);
        }
        if any {
            self.version += 1;
        }
    }

    pub fn column_data(&self, pos: ColumnPos) -> Vec<([i32; 3], u16, TileData)> {
        let Some(positions) = self.by_column.get(&pos) else {
            return Vec::new();
        };
        positions
            .iter()
            .filter_map(|at| {
                let tile = self.tiles.get(at)?;
                (tile.data != TileData::None).then(|| (*at, tile.block.id(), tile.data.clone()))
            })
            .collect()
    }

    pub fn restore_data(&mut self, kept: Vec<([i32; 3], u16, TileData)>) {
        for (at, id, data) in kept {
            if self
                .tiles
                .get(&at)
                .is_some_and(|tile| tile.block.id() == id)
            {
                self.set_data(at, data);
            }
        }
    }

    pub fn clear(&mut self) {
        if !self.tiles.is_empty() {
            self.version += 1;
        }
        self.tiles.clear();
        self.lids.clear();
        self.by_column.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: [i32; 3] = [4, 65, -9];

    #[test]
    fn tile_blocks_are_indexed_and_removed() {
        let mut tiles = Tiles::default();
        assert!(tiles.set_block(AT, BlockState::new(CHEST, 2)));
        assert_eq!(tiles.get(AT).map(|t| t.kind), Some(TileKind::Chest));
        assert!(!tiles.set_block(AT, BlockState::new(CHEST, 2)));
        assert!(tiles.set_block(AT, BlockState::new(CHEST, 3)));
        assert!(tiles.set_block(AT, BlockState::new(1, 0)));
        assert!(tiles.get(AT).is_none());
        assert!(!tiles.set_block(AT, BlockState::AIR));
    }

    #[test]
    fn data_survives_orientation_changes_but_not_other_blocks() {
        let mut tiles = Tiles::default();
        tiles.set_block(AT, BlockState::new(STANDING_SIGN, 4));
        let lines = ["a".to_string(), String::new(), String::new(), String::new()];
        assert!(tiles.set_data(
            AT,
            TileData::Sign {
                lines: lines.clone()
            }
        ));
        assert!(!tiles.set_data(
            AT,
            TileData::Sign {
                lines: lines.clone()
            }
        ));
        tiles.set_block(AT, BlockState::new(STANDING_SIGN, 5));
        assert_eq!(
            tiles.get(AT).map(|t| &t.data),
            Some(&TileData::Sign { lines })
        );
        tiles.set_block(AT, BlockState::new(WALL_SIGN, 2));
        assert_eq!(tiles.get(AT).map(|t| &t.data), Some(&TileData::None));
    }

    #[test]
    fn version_changes_only_with_content() {
        let mut tiles = Tiles::default();
        let start = tiles.version();
        tiles.set_block(AT, BlockState::new(ENDER_CHEST, 2));
        let built = tiles.version();
        assert_ne!(start, built);
        tiles.set_block(AT, BlockState::new(ENDER_CHEST, 2));
        assert_eq!(tiles.version(), built);
        tiles.open_lid(AT, 1);
        let opened = tiles.version();
        assert_ne!(opened, built);
        tiles.tick();
        tiles.tick();
        assert_eq!(tiles.version(), opened);
        tiles.open_lid(AT, 0);
        for _ in 0..12 {
            tiles.tick();
        }
        assert_ne!(tiles.version(), opened);
    }

    #[test]
    fn lid_opens_in_ten_ticks_and_closes_again() {
        let mut tiles = Tiles::default();
        tiles.set_block(AT, BlockState::new(CHEST, 2));
        assert!(tiles.open_lid(AT, 1));
        for _ in 0..4 {
            tiles.tick();
        }
        let lid = *tiles.lid(AT).unwrap();
        assert!((lid.angle - 0.4).abs() < 1e-6);
        assert!((lid.previous - 0.3).abs() < 1e-6);
        for _ in 0..20 {
            tiles.tick();
        }
        assert_eq!(tiles.lid(AT).unwrap().angle, 1.0);
        tiles.open_lid(AT, 0);
        for _ in 0..12 {
            tiles.tick();
        }
        assert!(tiles.lid(AT).is_none());
        assert_eq!(tiles.animating_count(), 0);
    }

    #[test]
    fn the_lid_sounds_play_at_the_start_and_at_the_halfway_point() {
        let mut tiles = Tiles::default();
        tiles.set_block(AT, BlockState::new(CHEST, 2));
        tiles.open_lid(AT, 1);
        tiles.tick();
        let opened: Vec<_> = tiles.drain_sounds().collect();
        assert_eq!(opened.len(), 1);
        assert!(opened[0].opened);
        assert_eq!(opened[0].at, [4.5, 65.5, -8.5]);
        for _ in 0..15 {
            tiles.tick();
        }
        assert_eq!(tiles.drain_sounds().count(), 0);
        tiles.open_lid(AT, 0);
        let mut closes = Vec::new();
        while tiles.animating_count() > 0 {
            tiles.tick();
            closes.extend(tiles.drain_sounds());
        }
        assert_eq!(closes.len(), 1);
        assert!(!closes[0].opened);
    }

    #[test]
    fn closing_sound_follows_the_lid_angle_not_the_packet() {
        let mut tiles = Tiles::default();
        tiles.set_block(AT, BlockState::new(CHEST, 2));
        tiles.open_lid(AT, 1);
        for _ in 0..4 {
            tiles.tick();
        }
        tiles.drain_sounds().for_each(drop);
        tiles.open_lid(AT, 0);
        tiles.tick();
        assert_eq!(tiles.drain_sounds().count(), 0);
        tiles.open_lid(AT, 1);
        for _ in 0..6 {
            tiles.tick();
        }
        assert_eq!(tiles.drain_sounds().count(), 0);
    }

    #[test]
    fn a_double_chest_makes_one_sound_between_its_halves() {
        let mut tiles = Tiles::default();
        let other = [AT[0] + 1, AT[1], AT[2]];
        tiles.set_block(AT, BlockState::new(CHEST, 2));
        tiles.set_block(other, BlockState::new(CHEST, 2));
        tiles.open_lid(AT, 1);
        tiles.open_lid(other, 1);
        tiles.tick();
        let sounds: Vec<_> = tiles.drain_sounds().collect();
        assert_eq!(sounds.len(), 1);
        assert_eq!(sounds[0].at, [5.0, 65.5, -8.5]);
    }

    #[test]
    fn ender_chests_always_sound_at_their_own_centre() {
        let mut tiles = Tiles::default();
        let other = [AT[0] + 1, AT[1], AT[2]];
        tiles.set_block(AT, BlockState::new(ENDER_CHEST, 2));
        tiles.set_block(other, BlockState::new(ENDER_CHEST, 2));
        tiles.open_lid(AT, 1);
        tiles.open_lid(other, 1);
        tiles.tick();
        assert_eq!(tiles.drain_sounds().count(), 2);
    }

    #[test]
    fn only_containers_get_lids() {
        let mut tiles = Tiles::default();
        tiles.set_block(AT, BlockState::new(STANDING_SIGN, 0));
        assert!(!tiles.open_lid(AT, 1));
        assert!(!tiles.open_lid([0, 0, 0], 1));
    }

    #[test]
    fn lid_rotation_is_smoothed_like_the_chest_model() {
        assert_eq!(lid_rotation(0.0), 0.0);
        assert!((lid_rotation(1.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!(lid_rotation(0.5) > 0.5 * std::f32::consts::FRAC_PI_2);
        let lid = Lid {
            users: 1,
            angle: 0.5,
            previous: 0.3,
        };
        assert!((lid.smoothed(0.5) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn sections_and_columns_are_scanned() {
        let mut section = Section::empty();
        section.set(1, 2, 3, BlockState::new(CHEST, 2));
        section.set(0, 0, 0, BlockState::new(1, 0));
        let mut tiles = Tiles::default();
        tiles.add_section(-1, 4, 2, &section);
        assert_eq!(tiles.len(), 1);
        assert!(tiles.get([-16 + 1, 64 + 2, 32 + 3]).is_some());
        tiles.add_section(5, 0, 5, &Section::empty());
        assert_eq!(tiles.len(), 1);
        tiles.remove_column(ColumnPos { x: 0, z: 0 });
        assert_eq!(tiles.len(), 1);
        tiles.remove_column(ColumnPos { x: -1, z: 2 });
        assert!(tiles.is_empty());
    }

    #[test]
    fn column_index_stays_consistent_across_updates_and_clear() {
        let mut tiles = Tiles::default();
        let a = [17, 64, -3];
        let b = [18, 64, -3];
        let c = [-1, 64, 0];
        tiles.set_block(a, BlockState::new(STANDING_SIGN, 0));
        tiles.set_block(b, BlockState::new(CHEST, 2));
        tiles.set_block(c, BlockState::new(STANDING_SIGN, 1));
        let lines = [
            "hi".to_string(),
            String::new(),
            String::new(),
            String::new(),
        ];
        assert!(tiles.set_data(
            a,
            TileData::Sign {
                lines: lines.clone()
            }
        ));
        let col = ColumnPos { x: 1, z: -1 };
        let data = tiles.column_data(col);
        assert_eq!(data.len(), 1);
        assert_eq!(data[0].0, a);

        tiles.set_block(b, BlockState::AIR);
        assert_eq!(tiles.len(), 2);
        assert!(tiles.set_block(a, BlockState::new(STANDING_SIGN, 2)));
        assert_eq!(tiles.column_data(col).len(), 1);

        tiles.remove_column(col);
        assert_eq!(tiles.len(), 1);
        assert!(tiles.column_data(col).is_empty());
        assert!(tiles.get(c).is_some());

        tiles.clear();
        assert!(tiles.is_empty());
        assert!(tiles.column_data(ColumnPos { x: -1, z: 0 }).is_empty());
    }
}
