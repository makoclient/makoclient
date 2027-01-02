//! The parts of Mako's mods that need the whole game: their keys, the waypoints and what they set in
//! the renderer. The settings and the drawing are the ones of 1.8.9.

use std::path::PathBuf;
use std::time::Instant;

use glam::Mat4;
use mako_assets::{Image, MinecraftDir};
use mako_physics_v774::WorldCollider;
use mako_render::custom_sky::{SkySource, load_pack_layers};
use mako_render::{Camera, Renderer, Ui};
use winit::event::{ElementState, MouseButton, WindowEvent};

use super::Game;
use super::files::GameFiles;
use crate::clipboard::SystemClipboard;
use crate::crosshair::{Crosshair, CrosshairContext};
use crate::font::BitmapFont;
use crate::mods::Mods;
use crate::v774_mod_menu::MenuInput;
use crate::v774_pack_screen::PackScreen;
use crate::v774_view::Perspective;
use crate::visual::Visual;
use crate::waypoints::{MarkerStyle, Place, WaypointAction, WaypointMenu, draw_markers};

const FREELOOK_HOLD: usize = 0;
const FREELOOK_SNAP: usize = 2;

pub(super) struct ModExtras {
    waypoints: mako_mods::WaypointStore,
    waypoints_file: Option<PathBuf>,
    pub(super) place: Place,
    pub(super) menu: Option<WaypointMenu>,
    clipboard: SystemClipboard,
    pack_sky_read: bool,
    /// The colour the glint texture in the renderer was last given.
    glint_tint: [f32; 3],
    started: Instant,
}

impl ModExtras {
    pub(super) fn load() -> Self {
        let path = mako_mods::config_dir().map(|dir| dir.join("waypoints.json"));
        let (waypoints, waypoints_file) = match path.as_deref().map(mako_mods::WaypointStore::load)
        {
            Some(Ok(store)) => (store, path),
            Some(Err(error)) => {
                log::warn!("{error}; starting without waypoints, the file is left alone");
                (mako_mods::WaypointStore::default(), None)
            }
            None => (mako_mods::WaypointStore::default(), path),
        };
        Self {
            waypoints,
            waypoints_file,
            place: Place::default(),
            menu: None,
            clipboard: SystemClipboard::new(),
            pack_sky_read: false,
            glint_tint: mako_mods::VANILLA_TINT,
            started: Instant::now(),
        }
    }

    /// The renderer is new or has other packs: their sky is read again.
    pub(super) fn forget_pack_sky(&mut self) {
        self.pack_sky_read = false;
        self.glint_tint = mako_mods::VANILLA_TINT;
    }

    /// The Glint Color mod: the game's glint picture in the mod's colour.
    pub(super) fn set_glint(&mut self, renderer: &Renderer, glint: Option<&Image>, tint: [f32; 3]) {
        let Some(glint) = glint else {
            return;
        };
        if tint == self.glint_tint {
            return;
        }
        self.glint_tint = tint;
        let accepted = if tint == mako_mods::VANILLA_TINT {
            renderer.set_glint_texture(glint)
        } else {
            renderer.set_glint_texture(&recoloured(glint, tint))
        };
        if !accepted {
            log::warn!("the glint texture was rejected, enchanted items keep their colour");
        }
    }

    /// What the mods set in the renderer, once a frame. 1.8.9 sets the same values in its own.
    pub(super) fn set_renderer(
        &mut self,
        renderer: &mut Renderer,
        files: &GameFiles,
        visual: &Visual,
        playing: bool,
        dt: f32,
    ) {
        renderer.set_hand_offset(visual.hand_offset);
        renderer.set_outline_style(visual.outline);
        renderer.set_hit_colour(visual.hit_colour, visual.hit_strength);
        renderer.set_fullbright(visual.fullbright);
        renderer.set_motion_blur(
            visual
                .motion_blur
                .filter(|_| playing)
                .map(|strength| mako_mods::blend_weight(strength, dt)),
        );
        let pack = visual
            .custom_sky
            .is_some_and(|look| look.source == SkySource::Pack);
        if pack && !self.pack_sky_read {
            self.pack_sky_read = true;
            if let Some(layers) =
                files.packed(|jar| Some(load_pack_layers(|path| jar.read(path).ok())))
            {
                renderer.set_pack_sky(&layers);
            }
        }
        renderer.set_custom_sky(visual.custom_sky);
    }

    /// The waypoints' beams and names over the world.
    pub(super) fn draw_markers(
        &self,
        ui: &mut Ui,
        font: &BitmapFont,
        mods: &Mods,
        (camera, aspect): (&Camera, f32),
    ) {
        let Some(scope) = self.place.scope() else {
            return;
        };
        if !mods.active(mako_mods::WAYPOINTS) {
            return;
        }
        let config = &mods.config;
        let style = MarkerStyle {
            beacon: config.flag(mako_mods::WAYPOINTS, "beacon"),
            distance: config.flag(mako_mods::WAYPOINTS, "distance"),
            max_distance: match config.value(mako_mods::WAYPOINTS, "max_distance") {
                Some(mako_mods::SettingValue::Number(value)) => f64::from(value),
                _ => 0.0,
            },
        };
        let view = camera.relative_view_proj_with(aspect, Mat4::IDENTITY);
        draw_markers(
            ui,
            font,
            (view, camera.render_origin()),
            camera.eye(),
            self.waypoints.list_in(scope),
            &style,
        );
    }

    pub(super) fn draw_menu(&self, ui: &mut Ui, font: &BitmapFont, [x, y, z]: [f64; 3]) {
        let Some(menu) = &self.menu else {
            return;
        };
        let (server, world) = menu.scope();
        let blink = (self.started.elapsed().as_millis() / 300).is_multiple_of(2);
        menu.draw(
            ui,
            font,
            self.waypoints.list(server, world),
            Some((x, y, z)),
            blink,
        );
    }
}

/// Each pixel as bright as it was, in the colour `tint`.
pub(super) fn recoloured(image: &Image, tint: [f32; 3]) -> Image {
    let mut out = image.clone();
    let brightest = tint
        .iter()
        .copied()
        .fold(0.0f32, f32::max)
        .max(f32::EPSILON);
    for pixel in out.rgba.as_chunks_mut::<4>().0 {
        let light = pixel[..3].iter().copied().max().unwrap_or(0);
        for (channel, share) in pixel.iter_mut().zip(tint) {
            *channel = (f32::from(light) * share / brightest).round() as u8;
        }
    }
    out
}

pub(super) fn draw_crosshair(ui: &mut Ui, crosshair: Crosshair, targeting: bool) {
    let (width, height) = ui.size();
    crosshair.draw(ui, (width / 2.0, height / 2.0), targeting);
}

impl Game {
    /// Freelook looks from behind where its settings say so, without a change of F5.
    pub(super) fn view_perspective(&self) -> Perspective {
        let mods = &self.mod_hud.mods;
        if !mods.freelook.is_active() {
            return self.perspective;
        }
        let snap = mods.config.choice(mako_mods::FREELOOK, "mode") == FREELOOK_SNAP;
        let third = snap || mods.config.flag(mako_mods::FREELOOK, "third_person");
        if third && self.perspective.is_first() {
            Perspective::Back
        } else {
            self.perspective
        }
    }

    fn code_held(&self, code: i32) -> bool {
        self.held_keys
            .iter()
            .any(|key| crate::keybinds::input_code(Some(*key), None) == Some(code))
    }

    fn mod_key(&self, id: &str, code: Option<i32>, pressed: bool) -> bool {
        let bind = self.mod_hud.mods.config.key(id, "key");
        match code {
            Some(code) if pressed => bind.pressed(code, |held| self.code_held(held)),
            Some(code) => !bind.is_empty() && code == bind.trigger(),
            None => false,
        }
    }

    fn auto_text_for(&self, code: Option<i32>) -> Option<crate::v774_chat::Send> {
        let mods = &self.mod_hud.mods;
        if !mods.active(mako_mods::AUTO_TEXT) {
            return None;
        }
        let text = mods
            .config
            .auto_text_for(code?, |held| self.code_held(held))?;
        crate::v774_chat::chat_line(text)
    }

    /// The keys of freelook, fullbright, the waypoints, the pack organizer and Auto text. Whether the key was
    /// one of theirs.
    pub(super) fn mod_keys(&mut self, code: Option<i32>, pressed: bool, repeat: bool) -> bool {
        let playing = self.playing();
        if self.mod_hud.mods.active(mako_mods::FREELOOK)
            && self.mod_key(mako_mods::FREELOOK, code, pressed)
            && (playing || !pressed)
        {
            if !repeat {
                let (yaw, pitch) = (self.local.yaw(), self.local.pitch());
                let mods = &mut self.mod_hud.mods;
                let hold = mods.config.choice(mako_mods::FREELOOK, "mode") == FREELOOK_HOLD;
                if !pressed {
                    if hold {
                        mods.freelook.end();
                    }
                } else if !hold && mods.freelook.is_active() {
                    mods.freelook.end();
                } else {
                    mods.freelook.begin(yaw, pitch);
                }
            }
            return true;
        }
        if !pressed || repeat || !playing {
            return false;
        }
        if self.mod_key(mako_mods::FULLBRIGHT, code, pressed)
            && self.mod_hud.mods.toggle(mako_mods::FULLBRIGHT)
        {
            return true;
        }
        if self.mod_hud.mods.active(mako_mods::WAYPOINTS)
            && self.mod_key(mako_mods::WAYPOINTS, code, pressed)
        {
            self.open_waypoint_menu();
            return true;
        }
        if self.mod_hud.mods.active(mako_mods::PACK_DISPLAY)
            && self.mod_key(mako_mods::PACK_DISPLAY, code, pressed)
            && let Ok(dir) = MinecraftDir::locate()
        {
            self.open_pause();
            self.pack_screen = Some(PackScreen::open(&dir, &self.options, &self.assets.language));
            return true;
        }
        if let Some(send) = self.auto_text_for(code) {
            if let Some(net) = &self.net
                && let Err(error) = send.deliver(&net.sender)
            {
                log::warn!("cannot send a chat packet: {error}");
            }
            return true;
        }
        false
    }

    pub(super) fn update_waypoint_place(&mut self) {
        let own_world = self.hosted.as_ref().filter(|_| self.singleplayer);
        self.extras.place.update(
            (!self.singleplayer).then_some(self.target_name.as_str()),
            own_world.map(|hosted| hosted.waypoints.as_str()),
            Some(self.dimension_name.as_str()).filter(|name| !name.is_empty()),
        );
    }

    /// Whether the open menu shows the waypoints of the place the player is in.
    fn waypoint_menu_is_here(&mut self) -> bool {
        self.update_waypoint_place();
        self.extras.menu.as_ref().map(WaypointMenu::scope) == self.extras.place.scope()
    }

    fn open_waypoint_menu(&mut self) {
        self.update_waypoint_place();
        let Some((server, world)) = self.extras.place.scope().cloned() else {
            return;
        };
        let suggested = self.extras.waypoints.next_name(&server, &world);
        let color = self.extras.waypoints.next_color(&server, &world);
        self.extras.menu = Some(WaypointMenu::new((server, world), &suggested, color));
        self.set_grab(false);
    }

    pub(super) fn close_waypoint_menu(&mut self) {
        if self.extras.menu.take().is_some() && !self.screen_wants_mouse() {
            self.set_grab(true);
        }
    }

    /// The open waypoint menu takes the mouse and the keyboard, as any screen does.
    pub(super) fn waypoint_event(&mut self, event: &WindowEvent) -> bool {
        if self.extras.menu.is_none() {
            return false;
        }
        if !self.mod_hud.mods.active(mako_mods::WAYPOINTS) {
            self.close_waypoint_menu();
            return false;
        }
        if !self.waypoint_menu_is_here() {
            self.close_waypoint_menu();
            let input = MenuInput::of(event);
            if let Some(MenuInput::Key { code, pressed, .. }) = input {
                self.track_key(code, pressed);
            }
            let typed = matches!(event, WindowEvent::KeyboardInput { .. });
            return typed || matches!(input, Some(MenuInput::Button { .. } | MenuInput::Wheel(_)));
        }
        if let Some(input) = MenuInput::of(event) {
            return self.waypoint_input(input);
        }
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return false;
        };
        // A key the system has no code for still types.
        if event.state == ElementState::Pressed
            && let (Some(menu), Some(text)) = (&mut self.extras.menu, event.text.as_deref())
        {
            menu.type_text(text);
        }
        true
    }

    pub(super) fn waypoint_input(&mut self, input: MenuInput<'_>) -> bool {
        // Which keys are down counts again as soon as the menu closes.
        if let MenuInput::Key { code, pressed, .. } = input {
            self.track_key(code, pressed);
        }
        let (size, _) = self.gui_geometry();
        let scale = self
            .gfx
            .as_ref()
            .map_or(1.0, |gfx| (gfx.renderer.size().0 as f32 / size.0).max(1.0));
        let Some(menu) = &mut self.extras.menu else {
            return false;
        };
        let (server, world) = menu.scope();
        let list = self.extras.waypoints.list(server, world);
        let action = match input {
            MenuInput::Cursor { x, y } => {
                menu.set_cursor((x / scale, y / scale));
                WaypointAction::None
            }
            MenuInput::Wheel(delta) => {
                menu.wheel(crate::wheel::wheel_notches(delta), list.len(), size);
                WaypointAction::None
            }
            MenuInput::Button {
                button: MouseButton::Left,
                pressed: true,
            } => menu.press(list, size),
            MenuInput::Key {
                code,
                text,
                pressed: true,
                repeat,
            } => {
                if menu.edit_text(code, self.ctrl, self.shift, &mut self.extras.clipboard) {
                    WaypointAction::None
                } else {
                    menu.key(Some(code), text, repeat)
                }
            }
            MenuInput::Button { .. } | MenuInput::Key { .. } => WaypointAction::None,
        };
        self.apply_waypoint_action(action);
        true
    }

    fn apply_waypoint_action(&mut self, action: WaypointAction) {
        if !self.waypoint_menu_is_here() {
            self.close_waypoint_menu();
            return;
        }
        let Some((server, world)) = self.extras.menu.as_ref().map(|menu| menu.scope().clone())
        else {
            return;
        };
        let feet = self.local.position();
        let previous = self.extras.waypoints.clone();
        let store = &mut self.extras.waypoints;
        let changed = match action {
            WaypointAction::None => false,
            WaypointAction::Done => {
                self.close_waypoint_menu();
                return;
            }
            WaypointAction::Add { name, color } => {
                let at = (
                    feet[0].floor() as i32,
                    feet[1].floor() as i32,
                    feet[2].floor() as i32,
                );
                store.add(&server, &world, mako_mods::Waypoint::new(&name, at, color))
            }
            WaypointAction::Edit {
                index,
                original,
                name,
                color,
            } => {
                store.list(&server, &world).get(index) == Some(&original)
                    && store.edit(&server, &world, index, &name, color)
            }
            WaypointAction::Toggle(index) => store
                .list_mut(&server, &world)
                .and_then(|list| list.get_mut(index))
                .map(|waypoint| waypoint.visible = !waypoint.visible)
                .is_some(),
            WaypointAction::Delete(index) => store.remove(&server, &world, index).is_some(),
        };
        if !changed {
            return;
        }
        if let Some(path) = &self.extras.waypoints_file
            && let Err(error) = self.extras.waypoints.save(path)
        {
            log::warn!("cannot save the waypoints: {error}");
            self.extras.waypoints = previous;
        }
        if let Some(menu) = &mut self.extras.menu {
            menu.reset(
                &self.extras.waypoints.next_name(&server, &world),
                self.extras.waypoints.next_color(&server, &world),
            );
        }
    }

    /// The custom crosshair, when the mod is on and shows in this view: what to draw.
    pub(super) fn custom_crosshair(&self) -> Option<(Crosshair, bool)> {
        let crosshair = self.mod_hud.mods.crosshair?;
        let third_person = !self.view_perspective().is_first();
        let collider =
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics);
        let context = CrosshairContext {
            third_person,
            spectator: self.local.game_mode() == 3,
            targeting: crosshair.highlights()
                && self.local.points_at_entity(&self.world, &collider),
        };
        crosshair
            .visible(context, self.chat.is_open())
            .then_some((crosshair, context.targeting))
    }

    /// The Kill Sounds mod: an entity the player attacked a moment ago died.
    pub(super) fn kill_sound(&mut self, entity: i32) {
        let mods = &mut self.mod_hud.mods;
        let players_only = mods.config.flag(mako_mods::KILL_SOUNDS, "players_only");
        if mods.kills.died(entity, players_only, Instant::now())
            && let Some((sound, volume)) = mods.kill_sound()
        {
            self.sounds.play_kill(&sound, volume);
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_integrated_server::v774::HostConfig;

    use super::super::{Start, Target, second_game_tests};
    use super::*;
    use crate::v774_host::waypoints_name;

    #[test]
    fn a_tinted_glint_keeps_its_light() {
        let image = Image {
            width: 1,
            height: 1,
            rgba: vec![100, 50, 200, 90],
        };
        let out = recoloured(&image, [1.0, 0.5, 0.0]);
        assert_eq!(out.rgba, vec![200, 100, 0, 90]);
    }

    fn game() -> (tempfile::TempDir, Game) {
        let (root, assets) = second_game_tests::assets();
        let player = Target::parse("127.0.0.1", "Steve").unwrap();
        let mut game = Game::new(Start::Singleplayer(player), false, assets, None).unwrap();
        // The player's own waypoints stay out of the test.
        game.extras.waypoints = Default::default();
        game.extras.waypoints_file = None;
        (root, game)
    }

    fn add_here(game: &mut Game, name: &str) {
        game.open_waypoint_menu();
        add(game, name);
        game.close_waypoint_menu();
    }

    fn add(game: &mut Game, name: &str) {
        game.apply_waypoint_action(WaypointAction::Add {
            name: name.into(),
            color: 0xff5555,
        });
    }

    fn names_here(game: &mut Game) -> Vec<String> {
        game.update_waypoint_place();
        let scope = game.extras.place.scope().unwrap();
        let list = game.extras.waypoints.list_in(scope);
        list.iter().map(|waypoint| waypoint.name.clone()).collect()
    }

    #[test]
    fn each_own_world_has_its_own_waypoints() {
        let (_root, mut game) = game();
        game.dimension_name = "minecraft:overworld".into();
        game.update_waypoint_place();
        assert!(game.extras.place.scope().is_none(), "no world is open yet");
        let mut hosted = crate::v774_host::start(HostConfig::localhost(0)).unwrap();
        hosted.waypoints = waypoints_name("World", 1);
        game.hosted = Some(hosted);
        add_here(&mut game, "Base");
        assert_eq!(names_here(&mut game), ["Base"]);
        for (folder, created) in [("Other", 1), ("World", 2)] {
            if let Some(hosted) = &mut game.hosted {
                hosted.waypoints = waypoints_name(folder, created);
            }
            assert!(names_here(&mut game).is_empty());
        }

        game.open_waypoint_menu();
        assert!(game.extras.menu.is_some());
        game.leave_world();
        assert!(game.extras.menu.is_none());
    }

    fn on_a_server() -> (tempfile::TempDir, Game) {
        let (root, mut game) = game();
        game.singleplayer = false;
        game.target_name = "play.example.net:25565".into();
        (root, game)
    }

    #[test]
    fn worlds_a_server_named_itself_have_waypoints_of_their_own() {
        let (_root, mut game) = on_a_server();
        for name in ["minecraft:overworld", "minecraft:lobby", "minecraft:mine"] {
            game.dimension_name = name.into();
            assert!(names_here(&mut game).is_empty());
            add_here(&mut game, name);
            assert_eq!(names_here(&mut game), [name]);
        }
    }

    #[test]
    fn a_menu_left_open_adds_nothing_to_another_world() {
        let (_root, mut game) = on_a_server();
        game.dimension_name = "minecraft:the_nether".into();
        game.open_waypoint_menu();
        game.dimension_name = "minecraft:overworld".into();
        add(&mut game, "Portal");
        assert!(game.extras.menu.is_none());
        assert!(names_here(&mut game).is_empty());
        game.dimension_name = "minecraft:the_nether".into();
        assert!(names_here(&mut game).is_empty());
    }
}
