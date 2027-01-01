use std::sync::Arc;

use mako_protocol::v774::PlayEvent;
use mako_protocol::v774::hud::NumberFormat;
use mako_protocol::v774::hud::clientbound::{
    BossBarAction, BossEvent, ChangeDifficulty, ClearTitles, InitializeBorder, ObjectiveAction,
    ResetScore, ServerData, SetActionBarText, SetBorderCenter, SetBorderLerpSize, SetBorderSize,
    SetBorderWarningDelay, SetBorderWarningDistance, SetDisplayObjective, SetObjective,
    SetPlayerTeam, SetScore, SetSubtitleText, SetTitleText, SetTitlesAnimation, TabList,
    TeamAction, TeamParameters, TickingState as TickingStatePacket, TickingStep,
};
use mako_protocol::v774::nbt::Nbt;
use rustc_hash::{FxHashMap, FxHashSet};

pub const DISPLAY_SLOT_LIST: i32 = 0;
pub const DISPLAY_SLOT_SIDEBAR: i32 = 1;
pub const DISPLAY_SLOT_BELOW_NAME: i32 = 2;
/// Slots 3 to 18 show the sidebar only to members of the team with that
/// colour (Minecraft Wiki, Scoreboard: display slots `sidebar.team.<color>`).
pub const DISPLAY_SLOT_TEAM_FIRST: i32 = 3;
const TEAM_COLOURS: i32 = 16;

const DEFAULT_BORDER_DIAMETER: f64 = 59_999_968.0;
const DEFAULT_BORDER_PORTAL: i32 = 29_999_984;
const DEFAULT_FADE_IN: i32 = 10;
const DEFAULT_STAY: i32 = 70;
const DEFAULT_FADE_OUT: i32 = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct BossBar {
    pub uuid: u128,
    pub title: Nbt,
    pub health: f32,
    pub color: i32,
    pub dividers: i32,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreEntry {
    pub score: i32,
    pub display: Option<Nbt>,
    pub number_format: Option<NumberFormat>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Objective {
    pub name: String,
    pub display_name: Nbt,
    pub render_type: i32,
    pub number_format: Option<NumberFormat>,
    pub scores: FxHashMap<String, ScoreEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Team {
    pub name: String,
    pub display_name: Nbt,
    pub flags: u8,
    pub name_tag_visibility: i32,
    pub collision_rule: i32,
    pub color: i32,
    pub prefix: Nbt,
    pub suffix: Nbt,
    pub members: Vec<String>,
}

impl Team {
    fn from_parameters(name: String, params: &TeamParameters, members: Vec<String>) -> Self {
        Self {
            name,
            display_name: params.display_name.clone(),
            flags: params.flags,
            name_tag_visibility: params.name_tag_visibility,
            collision_rule: params.collision_rule,
            color: params.color,
            prefix: params.prefix.clone(),
            suffix: params.suffix.clone(),
            members,
        }
    }

    fn apply_parameters(&mut self, params: &TeamParameters) {
        self.display_name = params.display_name.clone();
        self.flags = params.flags;
        self.name_tag_visibility = params.name_tag_visibility;
        self.collision_rule = params.collision_rule;
        self.color = params.color;
        self.prefix = params.prefix.clone();
        self.suffix = params.suffix.clone();
    }
}

#[derive(Debug, Clone, Default)]
pub struct Scoreboard {
    objectives: FxHashMap<String, Objective>,
    display_slots: FxHashMap<i32, String>,
    teams: FxHashMap<String, Team>,
    /// The name of the one team each member is in. Name tags ask for it in every frame, and teams can
    /// have thousands of members.
    team_by_member: FxHashMap<String, Arc<str>>,
    generation: u64,
    tag_generation: u64,
}

impl Scoreboard {
    /// Changes with every packet that touches objectives, scores, display
    /// slots or teams, so drawn layouts can be cached until it moves.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Changes with every packet that may change a name tag: those of teams and of what stands
    /// below the names, but not the scores of a sidebar, which many servers send all the time.
    pub fn tag_generation(&self) -> u64 {
        self.tag_generation
    }

    fn touch(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    fn touch_tags(&mut self) {
        self.tag_generation = self.tag_generation.wrapping_add(1);
    }

    fn touch_scores_of(&mut self, objective: &str) {
        self.touch();
        let below = self.display_slots.get(&DISPLAY_SLOT_BELOW_NAME);
        if below.is_some_and(|name| name == objective) {
            self.touch_tags();
        }
    }

    pub fn apply_objective(&mut self, p: &SetObjective) {
        self.touch_scores_of(&p.name);
        match &p.action {
            ObjectiveAction::Create {
                display_name,
                render_type,
                number_format,
            } => {
                self.objectives.insert(
                    p.name.clone(),
                    Objective {
                        name: p.name.clone(),
                        display_name: display_name.clone(),
                        render_type: *render_type,
                        number_format: number_format.clone(),
                        scores: FxHashMap::default(),
                    },
                );
            }
            ObjectiveAction::Remove => {
                self.objectives.remove(&p.name);
                self.display_slots.retain(|_, obj| obj != &p.name);
            }
            ObjectiveAction::Update {
                display_name,
                render_type,
                number_format,
            } => {
                if let Some(obj) = self.objectives.get_mut(&p.name) {
                    obj.display_name = display_name.clone();
                    obj.render_type = *render_type;
                    obj.number_format = number_format.clone();
                }
            }
        }
    }

    pub fn apply_display(&mut self, p: &SetDisplayObjective) {
        self.touch();
        if p.slot == DISPLAY_SLOT_BELOW_NAME {
            self.touch_tags();
        }
        if p.objective.is_empty() {
            self.display_slots.remove(&p.slot);
        } else {
            self.display_slots.insert(p.slot, p.objective.clone());
        }
    }

    pub fn apply_score(&mut self, p: &SetScore) -> bool {
        self.touch_scores_of(&p.objective);
        let Some(obj) = self.objectives.get_mut(&p.objective) else {
            return false;
        };
        obj.scores.insert(
            p.owner.clone(),
            ScoreEntry {
                score: p.score,
                display: p.display.clone(),
                number_format: p.number_format.clone(),
            },
        );
        true
    }

    pub fn reset_score(&mut self, p: &ResetScore) {
        match &p.objective {
            Some(name) => {
                self.touch_scores_of(name);
                if let Some(obj) = self.objectives.get_mut(name) {
                    obj.scores.remove(&p.owner);
                }
            }
            None => {
                self.touch();
                self.touch_tags();
                for obj in self.objectives.values_mut() {
                    obj.scores.remove(&p.owner);
                }
            }
        }
    }

    pub fn apply_team(&mut self, p: &SetPlayerTeam) {
        self.touch();
        self.touch_tags();
        match &p.action {
            TeamAction::Create {
                parameters,
                players,
            } => {
                self.remove_team(&p.name);
                let members = self.join(&p.name, players);
                self.teams.insert(
                    p.name.clone(),
                    Team::from_parameters(p.name.clone(), parameters, members),
                );
            }
            TeamAction::Remove => self.remove_team(&p.name),
            TeamAction::Update(parameters) => {
                if let Some(team) = self.teams.get_mut(&p.name) {
                    team.apply_parameters(parameters);
                }
            }
            TeamAction::AddPlayers(players) => {
                if !self.teams.contains_key(&p.name) {
                    return;
                }
                let joined = self.join(&p.name, players);
                if let Some(team) = self.teams.get_mut(&p.name) {
                    team.members.extend(joined);
                }
            }
            TeamAction::RemovePlayers(players) => {
                let Some(team) = self.teams.get_mut(&p.name) else {
                    return;
                };
                let index = &mut self.team_by_member;
                let before = index.len();
                for player in players {
                    if index.get(player).is_some_and(|name| **name == *p.name) {
                        index.remove(player);
                    }
                }
                if index.len() < before {
                    team.members.retain(|member| index.contains_key(member));
                }
            }
        }
    }

    fn remove_team(&mut self, name: &str) {
        for member in self.teams.remove(name).into_iter().flat_map(|t| t.members) {
            self.team_by_member.remove(&member);
        }
    }

    /// Takes `players` out of their other teams and returns those who were not in the team `name` yet.
    fn join(&mut self, name: &str, players: &[String]) -> Vec<String> {
        let name: Arc<str> = name.into();
        let mut joined = Vec::new();
        let mut left = FxHashSet::default();
        for player in players {
            match self.team_by_member.get_mut(player) {
                Some(old) if *old == name => continue,
                Some(old) => {
                    left.insert(std::mem::replace(old, name.clone()));
                }
                None => {
                    self.team_by_member.insert(player.clone(), name.clone());
                }
            }
            joined.push(player.clone());
        }
        let index = &self.team_by_member;
        for old in left {
            if let Some(team) = self.teams.get_mut(&*old) {
                team.members
                    .retain(|member| index.get(member).is_some_and(|name| *name == old));
            }
        }
        joined
    }

    pub fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.get(name)
    }

    pub fn display_objective(&self, slot: i32) -> Option<&Objective> {
        let name = self.display_slots.get(&slot)?;
        self.objectives.get(name)
    }

    pub fn sidebar(&self) -> Option<&Objective> {
        self.display_objective(DISPLAY_SLOT_SIDEBAR)
    }

    /// The sidebar `member` sees: the slot of their team's colour wins over
    /// the shared sidebar slot.
    pub fn sidebar_for(&self, member: &str) -> Option<&Objective> {
        self.team_of(member)
            .filter(|team| (0..TEAM_COLOURS).contains(&team.color))
            .and_then(|team| self.display_objective(DISPLAY_SLOT_TEAM_FIRST + team.color))
            .or_else(|| self.sidebar())
    }

    pub fn team(&self, name: &str) -> Option<&Team> {
        self.teams.get(name)
    }

    pub fn team_names(&self) -> impl Iterator<Item = &str> {
        self.teams.keys().map(String::as_str)
    }

    pub fn team_of(&self, member: &str) -> Option<&Team> {
        self.teams.get(&**self.team_by_member.get(member)?)
    }

    pub fn clear(&mut self) {
        self.touch();
        self.touch_tags();
        self.objectives.clear();
        self.display_slots.clear();
        self.teams.clear();
        self.team_by_member.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TitleState {
    pub title: Option<Nbt>,
    pub subtitle: Option<Nbt>,
    pub action_bar: Option<Nbt>,
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
}

impl Default for TitleState {
    fn default() -> Self {
        Self {
            title: None,
            subtitle: None,
            action_bar: None,
            fade_in: DEFAULT_FADE_IN,
            stay: DEFAULT_STAY,
            fade_out: DEFAULT_FADE_OUT,
        }
    }
}

impl TitleState {
    pub fn clear(&mut self, reset_times: bool) {
        self.title = None;
        self.subtitle = None;
        self.action_bar = None;
        if reset_times {
            self.fade_in = DEFAULT_FADE_IN;
            self.stay = DEFAULT_STAY;
            self.fade_out = DEFAULT_FADE_OUT;
        }
    }
}

/// How the world border moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderMove {
    Stands,
    Shrinks,
    Grows,
}

/// The world border as the client shows it. It moves by ticks, not by the clock, and the time in
/// the packets is in ticks (`1.21.11-border`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldBorder {
    pub center: [f64; 2],
    /// The diameter the move began with.
    from: f64,
    /// The diameter it ends with, or has when it stands.
    target: f64,
    /// The ticks the move takes; none when it stands.
    duration: i64,
    elapsed: i64,
    pub portal_teleport_boundary: i32,
    pub warning_blocks: i32,
    /// In the unit of the packet.
    pub warning_time: i32,
}

impl Default for WorldBorder {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            from: DEFAULT_BORDER_DIAMETER,
            target: DEFAULT_BORDER_DIAMETER,
            duration: 0,
            elapsed: 0,
            portal_teleport_boundary: DEFAULT_BORDER_PORTAL,
            warning_blocks: 5,
            warning_time: 15,
        }
    }
}

impl WorldBorder {
    /// Takes a packet about the border. `false` for any other one.
    pub fn apply(&mut self, event: &PlayEvent) -> bool {
        match event {
            PlayEvent::InitializeBorder(p) => self.apply_initialize(p),
            PlayEvent::BorderCenter(p) => self.apply_center(p),
            PlayEvent::BorderLerpSize(p) => self.apply_lerp_size(p),
            PlayEvent::BorderSize(p) => self.apply_size(p),
            PlayEvent::BorderWarningDelay(p) => self.apply_warning_delay(p),
            PlayEvent::BorderWarningDistance(p) => self.apply_warning_distance(p),
            _ => return false,
        }
        true
    }

    pub fn apply_initialize(&mut self, p: &InitializeBorder) {
        self.center = [p.center_x, p.center_z];
        self.resize(p.old_diameter, p.new_diameter, p.lerp_time);
        self.portal_teleport_boundary = p.portal_teleport_boundary;
        self.warning_blocks = p.warning_blocks;
        self.warning_time = p.warning_time;
    }

    pub fn apply_center(&mut self, p: &SetBorderCenter) {
        self.center = [p.x, p.z];
    }

    pub fn apply_lerp_size(&mut self, p: &SetBorderLerpSize) {
        self.resize(p.old_diameter, p.new_diameter, p.lerp_time);
    }

    pub fn apply_size(&mut self, p: &SetBorderSize) {
        self.resize(p.diameter, p.diameter, 0);
    }

    pub fn apply_warning_delay(&mut self, p: &SetBorderWarningDelay) {
        self.warning_time = p.warning_time;
    }

    pub fn apply_warning_distance(&mut self, p: &SetBorderWarningDistance) {
        self.warning_blocks = p.warning_blocks;
    }

    fn resize(&mut self, from: f64, target: f64, ticks: i64) {
        let moves = ticks > 0 && from != target;
        self.from = if moves { from } else { target };
        self.target = target;
        self.duration = if moves { ticks } else { 0 };
        self.elapsed = 0;
    }

    /// One tick of the client.
    pub fn tick(&mut self) {
        if self.duration == 0 {
            return;
        }
        self.elapsed += 1;
        if self.elapsed >= self.duration {
            self.resize(self.target, self.target, 0);
        }
    }

    fn size_after(&self, ticks: i64) -> f64 {
        if self.duration == 0 {
            return self.target;
        }
        let progress = ticks.max(0) as f64 / self.duration as f64;
        self.from + progress * (self.target - self.from)
    }

    /// The diameter: 0 is the one of the tick before, 1 the one of this tick.
    pub fn size(&self, partial: f32) -> f64 {
        let (before, now) = (
            self.size_after(self.elapsed - 1),
            self.size_after(self.elapsed),
        );
        before + f64::from(partial) * (now - before)
    }

    /// The smallest x and z and the largest x and z inside, never beyond the limit of the server
    /// (`border_limit` in `1.21.11-network`).
    pub fn edges(&self, partial: f32) -> [f64; 4] {
        let half = self.size(partial) / 2.0;
        let limit = f64::from(self.portal_teleport_boundary);
        let [x, z] = self.center;
        [x - half, z - half, x + half, z + half].map(|edge| edge.max(-limit).min(limit))
    }

    pub fn moves(&self) -> BorderMove {
        match self.duration {
            0 => BorderMove::Stands,
            _ if self.target < self.from => BorderMove::Shrinks,
            _ => BorderMove::Grows,
        }
    }

    /// How much the diameter changes in a tick, never negative.
    pub fn speed(&self) -> f64 {
        match self.duration {
            0 => 0.0,
            ticks => (self.target - self.from).abs() / ticks as f64,
        }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    /// The ticks until it stands.
    pub fn ticks_left(&self) -> i64 {
        self.duration - self.elapsed
    }

    /// How red the edge of the screen gets for a player at a place: nothing from the warning
    /// distance on, 1 at the border and outside. A moving border also warns that many ticks ahead,
    /// but not of more than it still has to go (`1.21.11-shots-border2`, `-border4`, `-border8`).
    /// Outside it is 1 even without any warning distance, and on the edge then 0 (`-border10`).
    pub fn warning(&self, at: [f64; 2]) -> f32 {
        let ahead =
            (self.speed() * f64::from(self.warning_time)).min((self.target - self.size(1.0)).abs());
        let within = ahead.max(f64::from(self.warning_blocks));
        let distance = self.distance_to(at, 1.0);
        if distance < within {
            if distance > 0.0 {
                (1.0 - distance / within) as f32
            } else {
                1.0
            }
        } else {
            0.0
        }
    }

    /// How far the nearest edge is from a place, negative outside.
    pub fn distance_to(&self, [x, z]: [f64; 2], partial: f32) -> f64 {
        let [min_x, min_z, max_x, max_z] = self.edges(partial);
        (x - min_x).min(max_x - x).min(z - min_z).min(max_z - z)
    }
}

/// How fast the server ticks (`/tick rate`), and whether its world stands still (`/tick freeze`).
/// Measured on the real client (runs 52300922664, 52302366612 and 52302561224).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickingState {
    rate: f32,
    frozen: bool,
    /// The seconds a frozen world still runs (`/tick step`).
    stepping: f32,
}

/// The client's ticks a second: a faster server doesn't make them faster.
const TICK_RATE: f32 = 20.0;

impl Default for TickingState {
    fn default() -> Self {
        Self {
            rate: TICK_RATE,
            frozen: false,
            stepping: 0.0,
        }
    }
}

impl TickingState {
    pub fn apply_state(&mut self, p: &TickingStatePacket) {
        // Less than one tick a second is more than `/tick rate` allows.
        self.rate = if p.tick_rate.is_finite() {
            p.tick_rate.clamp(1.0, TICK_RATE)
        } else {
            TICK_RATE
        };
        self.frozen = p.is_frozen;
        if !p.is_frozen {
            self.stepping = 0.0;
        }
    }

    pub fn apply_step(&mut self, p: &TickingStep) {
        self.stepping = p.steps.max(0) as f32 / TICK_RATE;
    }

    /// The time that `seconds` are for the player and the screen, which run on in a frozen world.
    pub fn own(&self, seconds: f32) -> f32 {
        seconds * (self.rate / TICK_RATE)
    }

    pub fn still(&self) -> bool {
        self.frozen && self.stepping <= 0.0
    }

    /// The part of that time that the world runs for.
    pub fn world(&mut self, own: f32) -> f32 {
        if !self.frozen {
            return own;
        }
        let run = own.min(self.stepping);
        self.stepping -= run;
        run
    }
}

#[derive(Debug, Clone, Default)]
pub struct UiState {
    pub scoreboard: Scoreboard,
    pub boss_bars: Vec<BossBar>,
    pub titles: TitleState,
    pub tab_header: Option<Nbt>,
    pub tab_footer: Option<Nbt>,
    pub difficulty: i32,
    pub difficulty_locked: bool,
    pub border: WorldBorder,
    pub ticking: TickingState,
    pub server_motd: Option<Nbt>,
    pub server_icon: Option<Vec<u8>>,
    /// Moves with every boss bar packet.
    pub boss_generation: u64,
    /// Moves with every tab list header and footer packet.
    pub tab_generation: u64,
}

impl UiState {
    /// Forgets what the server showed. The counters go on, so that whoever compares them sees the
    /// change.
    pub fn clear(&mut self) {
        let scoreboard = self.scoreboard.generation.wrapping_add(1);
        *self = Self {
            boss_generation: self.boss_generation.wrapping_add(1),
            tab_generation: self.tab_generation.wrapping_add(1),
            ..Self::default()
        };
        self.scoreboard.generation = scoreboard;
    }

    pub fn apply_boss_event(&mut self, p: &BossEvent) {
        self.boss_generation = self.boss_generation.wrapping_add(1);
        match &p.action {
            BossBarAction::Add {
                title,
                health,
                color,
                dividers,
                flags,
            } => {
                let bar = BossBar {
                    uuid: p.uuid,
                    title: title.clone(),
                    health: *health,
                    color: *color,
                    dividers: *dividers,
                    flags: *flags,
                };
                if let Some(slot) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    *slot = bar;
                } else {
                    self.boss_bars.push(bar);
                }
            }
            BossBarAction::Remove => {
                self.boss_bars.retain(|b| b.uuid != p.uuid);
            }
            BossBarAction::UpdateHealth(health) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.health = *health;
                }
            }
            BossBarAction::UpdateTitle(title) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.title = title.clone();
                }
            }
            BossBarAction::UpdateStyle { color, dividers } => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.color = *color;
                    bar.dividers = *dividers;
                }
            }
            BossBarAction::UpdateFlags(flags) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.flags = *flags;
                }
            }
        }
    }

    pub fn boss_bar(&self, uuid: u128) -> Option<&BossBar> {
        self.boss_bars.iter().find(|b| b.uuid == uuid)
    }

    pub fn apply_difficulty(&mut self, p: &ChangeDifficulty) {
        self.difficulty = p.difficulty;
        self.difficulty_locked = p.locked;
    }

    pub fn apply_clear_titles(&mut self, p: &ClearTitles) {
        self.titles.clear(p.reset_times);
    }

    pub fn apply_title(&mut self, p: &SetTitleText) {
        self.titles.title = Some(p.text.clone());
    }

    pub fn apply_subtitle(&mut self, p: &SetSubtitleText) {
        self.titles.subtitle = Some(p.text.clone());
    }

    pub fn apply_action_bar(&mut self, p: &SetActionBarText) {
        self.titles.action_bar = Some(p.text.clone());
    }

    pub fn apply_title_times(&mut self, p: &SetTitlesAnimation) {
        self.titles.fade_in = p.fade_in;
        self.titles.stay = p.stay;
        self.titles.fade_out = p.fade_out;
    }

    pub fn apply_tab_list(&mut self, p: &TabList) {
        self.tab_generation = self.tab_generation.wrapping_add(1);
        self.tab_header = Some(p.header.clone());
        self.tab_footer = Some(p.footer.clone());
    }

    pub fn apply_ticking_state(&mut self, p: &TickingStatePacket) {
        self.ticking.apply_state(p);
    }

    pub fn apply_ticking_step(&mut self, p: &TickingStep) {
        self.ticking.apply_step(p);
    }

    pub fn apply_server_data(&mut self, p: &ServerData) {
        self.server_motd = Some(p.motd.clone());
        self.server_icon = p.icon.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_world_stands_still_and_runs_for_the_steps() {
        let mut ticking = TickingState::default();
        let state = |tick_rate, is_frozen| TickingStatePacket {
            tick_rate,
            is_frozen,
        };
        assert_eq!((ticking.own(0.1), ticking.world(0.1)), (0.1, 0.1));
        ticking.apply_state(&state(20.0, true));
        assert_eq!((ticking.own(0.1), ticking.world(0.1)), (0.1, 0.0));
        ticking.apply_step(&TickingStep { steps: 10 });
        let run: f32 = (0..40).map(|_| ticking.world(0.03)).sum();
        assert!((run - 0.5).abs() < 1e-5, "{run}");
        assert_eq!(ticking.world(0.03), 0.0);
        ticking.apply_step(&TickingStep { steps: -3 });
        assert_eq!(ticking.world(0.03), 0.0);
        ticking.apply_step(&TickingStep { steps: 10 });
        ticking.apply_state(&state(20.0, false));
        assert_eq!(ticking.world(1.0), 1.0);
        ticking.apply_state(&state(20.0, true));
        assert_eq!(ticking.world(1.0), 0.0);
    }

    /// 100, 200 and 1000 ms a tick at the rates 10, 5 and 1, 50 ms at 30, 40 and 100.
    #[test]
    fn slow_servers_slow_the_client_and_fast_ones_do_not() {
        let mut ticking = TickingState::default();
        for (tick_rate, millis) in [
            (10.0, 100.0),
            (5.0, 200.0),
            (1.0, 1000.0),
            (30.0, 50.0),
            (40.0, 50.0),
            (100.0, 50.0),
            (f32::NAN, 50.0),
        ] {
            ticking.apply_state(&TickingStatePacket {
                tick_rate,
                is_frozen: false,
            });
            assert!((ticking.own(millis / 1000.0) - 0.05).abs() < 1e-6);
        }
    }

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    #[test]
    fn scoreboard_tracks_objectives_scores_display_and_teams() {
        let mut sb = Scoreboard::default();
        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Create {
                display_name: text("Kills"),
                render_type: 0,
                number_format: Some(NumberFormat::Blank),
            },
        });
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: "kills".into(),
        });
        assert!(sb.apply_score(&SetScore {
            owner: "Steve".into(),
            objective: "kills".into(),
            score: 12,
            display: Some(text("Hero")),
            number_format: None,
        }));
        assert!(sb.apply_score(&SetScore {
            owner: "Alex".into(),
            objective: "kills".into(),
            score: 8,
            display: None,
            number_format: None,
        }));
        assert!(!sb.apply_score(&SetScore {
            owner: "Ghost".into(),
            objective: "missing".into(),
            score: 1,
            display: None,
            number_format: None,
        }));

        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Update {
                display_name: text("Top Kills"),
                render_type: 1,
                number_format: None,
            },
        });
        let sidebar = sb.sidebar().unwrap();
        assert_eq!(sidebar.display_name, text("Top Kills"));
        assert_eq!(sidebar.scores["Steve"].score, 12);

        sb.reset_score(&ResetScore {
            owner: "Alex".into(),
            objective: Some("kills".into()),
        });
        assert!(!sb.objective("kills").unwrap().scores.contains_key("Alex"));
        sb.reset_score(&ResetScore {
            owner: "Steve".into(),
            objective: None,
        });
        assert!(sb.objective("kills").unwrap().scores.is_empty());

        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: String::new(),
        });
        assert!(sb.sidebar().is_none());

        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Remove,
        });
        assert!(sb.objective("kills").is_none());

        let red = TeamParameters {
            display_name: text("Red"),
            flags: 0x01,
            name_tag_visibility: 0,
            collision_rule: 1,
            color: 12,
            prefix: text("[R]"),
            suffix: text(""),
        };
        let blue = TeamParameters {
            display_name: text("Blue"),
            flags: 0x02,
            name_tag_visibility: 0,
            collision_rule: 0,
            color: 9,
            prefix: text("[B]"),
            suffix: text(""),
        };
        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Create {
                parameters: Box::new(red),
                players: vec!["Steve".into(), "Steve".into(), "Alex".into()],
            },
        });
        sb.apply_team(&SetPlayerTeam {
            name: "blue".into(),
            action: TeamAction::Create {
                parameters: Box::new(blue.clone()),
                players: vec!["Alex".into()],
            },
        });
        assert_eq!(sb.team("red").unwrap().members, ["Steve"]);
        assert_eq!(sb.team_of("Alex").unwrap().name, "blue");

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::AddPlayers(vec!["Alex".into()]),
        });
        assert_eq!(sb.team_of("Alex").unwrap().name, "red");
        assert!(sb.team("blue").unwrap().members.is_empty());

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::RemovePlayers(vec!["Steve".into()]),
        });
        assert_eq!(sb.team("red").unwrap().members, ["Alex"]);

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Update(Box::new(blue)),
        });
        assert_eq!(sb.team("red").unwrap().color, 9);
        assert_eq!(sb.team("red").unwrap().members, ["Alex"]);

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Remove,
        });
        assert!(sb.team("red").is_none());
        sb.clear();
        assert!(sb.team("blue").is_none());
    }

    #[test]
    fn ui_state_tracks_boss_bars_titles_border_ticking_and_tab() {
        let mut ui = UiState::default();
        let b1 = 10u128;
        let b2 = 20u128;
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::Add {
                title: text("Dragon"),
                health: 1.0,
                color: 5,
                dividers: 0,
                flags: 0x04,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b2,
            action: BossBarAction::Add {
                title: text("Wither"),
                health: 0.5,
                color: 2,
                dividers: 3,
                flags: 0,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateHealth(0.6),
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateTitle(text("Enraged")),
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateStyle {
                color: 4,
                dividers: 2,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateFlags(0x07),
        });
        assert_eq!(ui.boss_bars.len(), 2);
        let first = ui.boss_bar(b1).unwrap();
        assert_eq!(first.title, text("Enraged"));
        assert_eq!(first.health, 0.6);
        assert_eq!((first.color, first.dividers, first.flags), (4, 2, 0x07));
        ui.apply_boss_event(&BossEvent {
            uuid: b2,
            action: BossBarAction::Remove,
        });
        assert_eq!(ui.boss_bars.len(), 1);

        ui.apply_title(&SetTitleText {
            text: text("Fight!"),
        });
        ui.apply_subtitle(&SetSubtitleText { text: text("Go") });
        ui.apply_action_bar(&SetActionBarText { text: text("10s") });
        ui.apply_title_times(&SetTitlesAnimation {
            fade_in: 2,
            stay: 30,
            fade_out: 4,
        });
        ui.apply_clear_titles(&ClearTitles { reset_times: false });
        assert_eq!(ui.titles.title, None);
        assert_eq!(ui.titles.fade_in, 2);
        ui.apply_clear_titles(&ClearTitles { reset_times: true });
        assert_eq!(ui.titles, TitleState::default());

        ui.border.apply_initialize(&InitializeBorder {
            center_x: 100.0,
            center_z: -50.0,
            old_diameter: 1000.0,
            new_diameter: 500.0,
            lerp_time: 10_000,
            portal_teleport_boundary: 1024,
            warning_blocks: 12,
            warning_time: 20,
        });
        ui.border.apply_center(&SetBorderCenter { x: 0.0, z: 0.0 });
        ui.border.apply_lerp_size(&SetBorderLerpSize {
            old_diameter: 500.0,
            new_diameter: 100.0,
            lerp_time: 5_000,
        });
        ui.border
            .apply_warning_delay(&SetBorderWarningDelay { warning_time: 5 });
        ui.border
            .apply_warning_distance(&SetBorderWarningDistance { warning_blocks: 3 });
        assert_eq!(ui.border.target(), 100.0);
        assert_eq!(ui.border.moves(), BorderMove::Shrinks);
        ui.border.apply_size(&SetBorderSize { diameter: 64.0 });
        assert_eq!(ui.border.size(0.0), 64.0);
        assert_eq!(ui.border.moves(), BorderMove::Stands);

        ui.apply_difficulty(&ChangeDifficulty {
            difficulty: 3,
            locked: true,
        });
        assert_eq!((ui.difficulty, ui.difficulty_locked), (3, true));
        ui.apply_ticking_state(&TickingStatePacket {
            tick_rate: 40.0,
            is_frozen: true,
        });
        ui.apply_ticking_step(&TickingStep { steps: 5 });
        assert_eq!(
            (ui.ticking.rate, ui.ticking.frozen, ui.ticking.stepping),
            (20.0, true, 0.25)
        );
        ui.apply_tab_list(&TabList {
            header: text("Top"),
            footer: text("Bottom"),
        });
        ui.apply_server_data(&ServerData {
            motd: text("Mako"),
            icon: Some(vec![1, 2, 3]),
        });
        assert_eq!(ui.tab_header, Some(text("Top")));
        assert_eq!(ui.tab_footer, Some(text("Bottom")));
        assert_eq!(ui.server_motd, Some(text("Mako")));
        assert_eq!(ui.server_icon.as_deref(), Some(&[1, 2, 3][..]));
    }

    #[test]
    fn the_border_warns_as_the_real_client_does() {
        let border = |warning_blocks, warning_time, from: f64, target: f64, lerp_time, ticks| {
            let mut border = WorldBorder::default();
            border.apply_initialize(&InitializeBorder {
                center_x: -459.5,
                center_z: 0.5,
                old_diameter: from,
                new_diameter: target,
                lerp_time,
                portal_teleport_boundary: DEFAULT_BORDER_PORTAL,
                warning_blocks,
                warning_time,
            });
            for _ in 0..ticks {
                border.tick();
            }
            border
        };
        // By distance at the east side, the strength measured in the pictures (oracle runs
        // 52210231271 and 52213571330).
        for (blocks, size, x, recorded) in [
            (10, 1000.0, 31.5, 0.094),
            (10, 1000.0, 32.5, 0.191),
            (10, 1000.0, 35.5, 0.490),
            (10, 1000.0, 37.5, 0.689),
            (10, 1000.0, 39.5, 0.887),
            (10, 1000.0, 41.0, 1.0),
            (10, 1000.0, 30.5, 0.0),
            (10, 991.0, 30.5, 0.447),
            (50, 991.0, 30.5, 0.886),
            (6, 991.0, 30.5, 0.081),
            (5, 991.0, 30.5, 0.0),
        ] {
            let ours = border(blocks, 0, size, size, 0, 0).warning([x, 0.5]);
            assert!(
                (ours - recorded).abs() < 0.015,
                "{blocks} {size} {x}: {ours}"
            );
        }
        // At the other sides (oracle run 52302224061).
        for (center, size, at, recorded) in [
            ([496.5, 0.5], 1000.0, [0.1, 0.5], 0.639),
            ([496.5, 0.5], 1000.0, [0.9, 0.5], 0.557),
            ([496.5, 0.5], 1000.0, [-0.9, 0.5], 0.735),
            ([0.5, 496.5], 1000.0, [0.5, 0.1], 0.639),
            ([0.5, 496.5], 1000.0, [0.5, -0.9], 0.737),
            ([0.5, -495.5], 1000.0, [0.5, 0.1], 0.555),
            ([0.5, -495.5], 1000.0, [0.5, -0.9], 0.457),
            ([496.5, 0.5], 1001.0, [0.9, 0.5], 0.509),
        ] {
            let mut side = border(10, 0, size, size, 0, 0);
            side.center = center;
            let ours = side.warning(at);
            assert!((ours - recorded).abs() < 0.01, "{center:?} {at:?}: {ours}");
        }
        // Without a warning distance (oracle run 52339208630): the west side 5 and 0.5 blocks away,
        // right on it, and 0.5, 5 and 50 blocks outside; then with a warning time or a move.
        for (center, target, takes, time, recorded) in [
            (495.5, 1000.0, 0, 0, 0.0),
            (500.0, 1000.0, 0, 0, 0.0),
            (500.5, 1000.0, 0, 0, 0.0),
            (501.0, 1000.0, 0, 0, 1.0),
            (505.5, 1000.0, 0, 0, 1.0),
            (550.5, 1000.0, 0, 0, 1.0),
            (505.5, 1000.0, 0, 15, 1.0),
            (505.5, 900.0, 8000, 0, 1.0),
            (505.5, 1100.0, 8000, 0, 1.0),
            (505.5, 900.0, 8000, 15, 1.0),
            (495.5, 900.0, 8000, 15, 0.0),
        ] {
            let mut edge = border(0, time, 1000.0, target, takes, 4);
            edge.center = [center, 0.5];
            let ours = edge.warning([0.5, 0.5]);
            assert_eq!(ours, recorded, "{center} {target} {time}");
        }
        // Whatever a server sends, the strength is a number.
        let odd = [0.0, -1.0, 1e300, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
        for (from, target) in odd.into_iter().flat_map(|a| odd.map(|b| (a, b))) {
            for (blocks, time, takes) in [(0, 0, 0), (-5, -5, 100), (i32::MAX, i32::MAX, 1)] {
                for x in [0.5, 1e9, f64::NAN] {
                    let ours = border(blocks, time, from, target, takes, 1).warning([x, 0.5]);
                    assert!(
                        (0.0..=1.0).contains(&ours),
                        "{from} {target} {blocks}: {ours}"
                    );
                }
            }
        }
        // By time (oracle run 52215304613): size, target, ticks of the move, warning time.
        for (from, target, takes, time, ticks, recorded) in [
            (1020.0, 220.0, 8000, 1000, 2, 0.801),
            (986.0, 186.0, 8000, 1000, 2, 0.969),
            (986.0, 186.0, 800, 15, 2, 0.867),
            (1020.0, 220.0, 8000, 1_000_000, 2, 0.973),
            (1020.0, 1820.0, 8000, 1_000_000, 2, 0.973),
            (1020.0, 1820.0, 8000, 15, 2, 0.0),
            (1020.0, 220.0, 800, 15, 2, 0.0),
        ] {
            let ours = border(0, time, from, target, takes, ticks).warning([30.5, 0.5]);
            assert!(
                (ours - recorded).abs() < 0.01,
                "{from} {target} {time}: {ours}"
            );
        }
        // Towards the end of a move (oracle run 52302224061).
        for (from, target, ticks, recorded) in [
            (1040.0, 940.0, 100, 0.431),
            (1040.0, 940.0, 200, 0.395),
            (1040.0, 940.0, 300, 0.293),
            (1040.0, 940.0, 360, 0.0),
            (940.0, 1040.0, 20, 0.921),
            (940.0, 1040.0, 100, 0.768),
            (940.0, 1040.0, 300, 0.0),
        ] {
            let mut moving = border(0, 1_000_000, from, target, 400, ticks);
            moving.center[0] = -464.5;
            let ours = moving.warning([0.5, 0.5]);
            assert!(
                (ours - recorded).abs() < 0.01,
                "{from} {target} {ticks}: {ours}"
            );
        }
    }

    fn objective(sb: &mut Scoreboard, name: &str) {
        sb.apply_objective(&SetObjective {
            name: name.into(),
            action: ObjectiveAction::Create {
                display_name: text(name),
                render_type: 0,
                number_format: None,
            },
        });
    }

    fn team(sb: &mut Scoreboard, name: &str, color: i32, players: &[&str]) {
        sb.apply_team(&SetPlayerTeam {
            name: name.into(),
            action: TeamAction::Create {
                parameters: Box::new(TeamParameters {
                    display_name: text(name),
                    flags: 0,
                    name_tag_visibility: 0,
                    collision_rule: 0,
                    color,
                    prefix: text(""),
                    suffix: text(""),
                }),
                players: players.iter().map(|p| (*p).to_string()).collect(),
            },
        });
    }

    fn change(sb: &mut Scoreboard, name: &str, action: TeamAction) {
        sb.apply_team(&SetPlayerTeam {
            name: name.into(),
            action,
        });
    }

    #[test]
    fn everybody_is_in_the_last_team_that_took_them() {
        let players = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect();
        let mut sb = Scoreboard::default();
        team(&mut sb, "red", 12, &["a", "b", "c", "a"]);
        team(&mut sb, "blue", 9, &["c", "d"]);
        assert_eq!(sb.team("red").unwrap().members, ["a", "b"]);
        let of = |sb: &Scoreboard, name: &str| sb.team_of(name).map(|team| team.name.clone());
        assert_eq!(of(&sb, "c").as_deref(), Some("blue"));
        // Those who are there already keep their place, and a name that comes twice counts once.
        change(
            &mut sb,
            "red",
            TeamAction::AddPlayers(players(&["d", "b", "e", "e"])),
        );
        assert_eq!(sb.team("red").unwrap().members, ["a", "b", "d", "e"]);
        assert_eq!(sb.team("blue").unwrap().members, ["c"]);
        // A team takes out only its own members.
        change(
            &mut sb,
            "blue",
            TeamAction::RemovePlayers(players(&["a", "c", "nobody"])),
        );
        assert!(sb.team("blue").unwrap().members.is_empty());
        assert_eq!(of(&sb, "a").as_deref(), Some("red"));
        assert_eq!(of(&sb, "c"), None);
        change(&mut sb, "gone", TeamAction::AddPlayers(players(&["a"])));
        assert_eq!(of(&sb, "a").as_deref(), Some("red"));
        // Made again it has only the members of the new packet.
        team(&mut sb, "red", 12, &["b", "f"]);
        assert_eq!(sb.team("red").unwrap().members, ["b", "f"]);
        assert_eq!(of(&sb, "a"), None);
        change(&mut sb, "red", TeamAction::Remove);
        assert_eq!(of(&sb, "b"), None);
        sb.clear();
        team(&mut sb, "green", 10, &["b"]);
        assert_eq!(of(&sb, "b").as_deref(), Some("green"));
    }

    /// Servers keep everybody who ever joined in one team, and the packets are applied between two frames.
    #[test]
    fn a_team_of_a_hundred_thousand_does_not_hold_up_the_game() {
        let names: Vec<String> = (0..100_000).map(|i| format!("player_{i}")).collect();
        let all: Vec<&str> = names.iter().map(String::as_str).collect();
        let started = std::time::Instant::now();
        let mut sb = Scoreboard::default();
        team(&mut sb, "all", 0, &all);
        team(&mut sb, "all", 0, &all);
        change(&mut sb, "all", TeamAction::AddPlayers(names.clone()));
        assert_eq!(sb.team("all").unwrap().members, names);
        team(&mut sb, "new", 0, &all[..50_000]);
        assert_eq!(sb.team("all").unwrap().members, names[50_000..]);
        change(
            &mut sb,
            "all",
            TeamAction::RemovePlayers(names[50_000..99_999].to_vec()),
        );
        assert_eq!(sb.team("all").unwrap().members, names[99_999..]);
        // Name by name this is billions of comparisons, minutes even in a release build.
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn a_team_colour_sidebar_wins_for_its_members_only() {
        let mut sb = Scoreboard::default();
        objective(&mut sb, "all");
        objective(&mut sb, "reds");
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: "all".into(),
        });
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_TEAM_FIRST + 12,
            objective: "reds".into(),
        });
        team(&mut sb, "red", 12, &["Steve"]);
        team(&mut sb, "plain", 21, &["Alex"]);
        assert_eq!(sb.sidebar_for("Steve").unwrap().name, "reds");
        assert_eq!(sb.sidebar_for("Alex").unwrap().name, "all");
        assert_eq!(sb.sidebar_for("Nobody").unwrap().name, "all");
    }

    #[test]
    fn a_cleared_state_is_new_but_for_its_counters() {
        let mut ui = UiState {
            tab_header: Some(Nbt::String("Header".into())),
            boss_generation: 7,
            tab_generation: 8,
            ..UiState::default()
        };
        ui.scoreboard.generation = 9;
        ui.clear();
        assert_eq!(ui.tab_header, None);
        assert_eq!(ui.border, WorldBorder::default());
        assert_eq!(
            (
                ui.boss_generation,
                ui.tab_generation,
                ui.scoreboard.generation()
            ),
            (8, 9, 10)
        );
    }

    /// `border_limit` in `1.21.11-network`, run 52556170442.
    #[test]
    fn the_border_never_lies_beyond_the_limit_the_server_sends() {
        let edges = |center_x, diameter, limit| {
            let mut border = WorldBorder::default();
            border.apply_initialize(&InitializeBorder {
                center_x,
                center_z: 0.0,
                old_diameter: diameter,
                new_diameter: diameter,
                lerp_time: 0,
                portal_teleport_boundary: limit,
                warning_blocks: 5,
                warning_time: 15,
            });
            border.edges(1.0)
        };
        let wide = 59_999_968.0;
        assert_eq!(edges(0.0, wide, 100), [-100.0, -100.0, 100.0, 100.0]);
        assert_eq!(edges(50.0, 120.0, 100), [-10.0, -60.0, 100.0, 60.0]);
        assert_eq!(edges(0.0, wide, 1000), [-1000.0, -1000.0, 1000.0, 1000.0]);
        // Not recorded: it only must not crash.
        edges(0.0, wide, i32::MIN);
    }

    /// `shrink_seconds` in `1.21.11-border`: from 16 to 6 in 100 ticks.
    #[test]
    fn the_border_moves_by_ticks_like_the_real_one() {
        let mut border = WorldBorder::default();
        border.apply_center(&SetBorderCenter { x: 0.5, z: 0.5 });
        border.apply_lerp_size(&SetBorderLerpSize {
            old_diameter: 16.0,
            new_diameter: 6.0,
            lerp_time: 100,
        });
        assert_eq!(border.size(1.0), 16.0);
        border.tick();
        assert_eq!([border.size(1.0), border.edges(0.0)[3]], [15.9, 8.5]);
        assert_eq!(border.edges(0.25)[3], 8.4875);
        assert_eq!((border.ticks_left(), border.speed()), (99, 0.1));
        for _ in 0..55 {
            border.tick();
        }
        assert_eq!(border.size(1.0), 10.399_999_999_999_999);
        assert_eq!(border.moves(), BorderMove::Shrinks);
        for _ in 0..44 {
            border.tick();
        }
        assert_eq!(border.moves(), BorderMove::Stands);
        assert_eq!(border.edges(0.0), [-2.5, -2.5, 3.5, 3.5]);
        assert_eq!(border.distance_to([0.5, 6.5], 1.0), -3.0);
    }

    #[test]
    fn only_what_a_name_tag_shows_moves_its_generation() {
        let mut sb = Scoreboard::default();
        let mut seen = sb.tag_generation();
        let mut moved = |sb: &Scoreboard| {
            let changed = sb.tag_generation() != seen;
            seen = sb.tag_generation();
            changed
        };
        let score = |objective: &str| SetScore {
            owner: "Steve".into(),
            objective: objective.into(),
            score: 1,
            display: None,
            number_format: None,
        };
        let show = |slot, objective: &str| SetDisplayObjective {
            slot,
            objective: objective.into(),
        };
        let reset = |objective: Option<&str>| ResetScore {
            owner: "Steve".into(),
            objective: objective.map(Into::into),
        };
        objective(&mut sb, "coins");
        objective(&mut sb, "hearts");
        sb.apply_display(&show(DISPLAY_SLOT_SIDEBAR, "coins"));
        sb.apply_score(&score("coins"));
        sb.apply_score(&score("hearts"));
        sb.reset_score(&reset(Some("coins")));
        assert!(!moved(&sb));

        sb.apply_display(&show(DISPLAY_SLOT_BELOW_NAME, "hearts"));
        assert!(moved(&sb));
        sb.apply_score(&score("hearts"));
        assert!(moved(&sb));
        sb.apply_score(&score("coins"));
        assert!(!moved(&sb));
        sb.reset_score(&reset(Some("hearts")));
        assert!(moved(&sb));
        sb.reset_score(&reset(None));
        assert!(moved(&sb));
        objective(&mut sb, "hearts");
        assert!(moved(&sb));
        team(&mut sb, "red", 12, &["Steve"]);
        assert!(moved(&sb));
        sb.clear();
        assert!(moved(&sb));
    }

    #[test]
    fn every_change_moves_the_generations() {
        let mut sb = Scoreboard::default();
        let mut seen = sb.generation();
        let mut moved = |sb: &Scoreboard| {
            let changed = sb.generation() != seen;
            seen = sb.generation();
            changed
        };
        objective(&mut sb, "kills");
        assert!(moved(&sb));
        sb.apply_score(&SetScore {
            owner: "Steve".into(),
            objective: "kills".into(),
            score: 1,
            display: None,
            number_format: None,
        });
        assert!(moved(&sb));
        team(&mut sb, "red", 12, &["Steve"]);
        assert!(moved(&sb));
        sb.reset_score(&ResetScore {
            owner: "Steve".into(),
            objective: None,
        });
        assert!(moved(&sb));
        assert!(!moved(&sb));

        let mut ui = UiState::default();
        let (boss, tab) = (ui.boss_generation, ui.tab_generation);
        ui.apply_boss_event(&BossEvent {
            uuid: 1,
            action: BossBarAction::Remove,
        });
        ui.apply_tab_list(&TabList {
            header: text("a"),
            footer: text("b"),
        });
        assert_ne!(ui.boss_generation, boss);
        assert_ne!(ui.tab_generation, tab);
    }
}
