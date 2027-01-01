use mako_mods::{HEALTH_INDICATOR, SettingValue};
use mako_render::objects::{tnt_flash, tnt_swell};
use mako_render::{Weight, rgb, rgba};

use super::stage::{
    BLOCK, Figure, GREY, Region, SKY_LOW, SKY_TOP, Stage, WHITE, YELLOW, color, cycle, sample,
};
use crate::border_view;
use crate::crosshair::Crosshair;
use crate::keybinds::bind_label;
use crate::mods::Mods;
use crate::now_playing::ACCENT;
use crate::preview_art::Tex;
use crate::visual::{SkyLyrics, SkyLyricsColor, lyrics_places, sky_lyrics};

pub const W: f32 = 120.0;
pub const H: f32 = 80.0;
const HURT_TILT_DEGREES: f32 = 14.0;
const VANILLA_FOV: f32 = 70.0;
const SPRINT_FOV: f32 = 1.15;
const PRESET_TICKS: [f32; 4] = [1000.0, 6000.0, 11_500.0, 18_000.0];
const TIME_NAMES: [&str; 6] = ["Server", "Morning", "Noon", "Sunset", "Night", "Custom"];
const WEATHER_NAMES: [&str; 4] = ["Server", "Clear", "Rain", "Thunder"];
const NIGHT: u32 = 0x0b1030;
const DUSK: u32 = 0xe8763a;
const FOG: u32 = 0xc8d0dc;
const SKY_WORDS: &str = "The words show up here";

pub fn number(mods: &Mods, id: &str, key: &str, fallback: f32) -> f32 {
    match mods.config.value(id, key) {
        Some(SettingValue::Number(value)) if value.is_finite() => value,
        _ => fallback,
    }
}

fn packed(rgba_value: u32) -> mako_render::Color {
    rgba(rgba_value >> 8, (rgba_value & 0xff) as f32 / 255.0)
}

fn divider(s: &mut Stage, left: &str, right: &str) {
    let area = s.bleed;
    s.rect(W / 2.0 - 0.5, area.y, 1.0, area.h, rgba(WHITE, 0.9));
    s.chip(W / 4.0, 4.0, left);
    s.chip(W * 3.0 / 4.0, 4.0, right);
}

fn half(s: &mut Stage, right: bool, draw: impl FnOnce(&mut Stage, f32)) {
    let area = s.bleed;
    let start = if right { W / 2.0 } else { area.x };
    let end = if right { area.x + area.w } else { W / 2.0 };
    let clip =
        s.ui.narrow_clip((s.ox + start, s.oy + area.y, end - start, area.h));
    draw(s, if right { W * 3.0 / 4.0 } else { W / 4.0 });
    s.ui.restore_clip(clip);
}

fn shadow(s: &mut Stage, cx: f32, y: f32, w: f32) {
    s.round(cx - w / 2.0, y - 1.5, w, 3.0, rgba(0, 0.35), 1.5);
}

fn swung(s: &mut Stage, tex: Tex, center: (f32, f32), side: f32, degrees: f32, alpha: f32) {
    let (x, y) = (center.0 - side / 2.0, center.1 - side / 2.0);
    s.turned(center, degrees, |s| s.sprite(tex, x, y, side, side, alpha));
}

fn name_spans(text: &str) -> Vec<(String, u32)> {
    crate::chat::legacy(text, rgb(WHITE))
        .into_iter()
        .map(|span| {
            let [r, g, b, _] = span
                .color
                .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
            (span.text, r << 16 | g << 8 | b)
        })
        .collect()
}

pub fn hit_colour(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::HIT_COLOUR;
    let strength = (number(mods, id, "strength", 30.0) / 100.0).clamp(0.0, 1.0);
    let [r, g, b, _] = rgb(mods.config.color(id, "color") >> 8);
    let flashing = cycle(s.t, 1.4) < 0.75;
    s.world(64.0);
    shadow(s, 30.0, 64.0, 26.0);
    shadow(s, 90.0, 64.0, 26.0);
    s.figure(30.0, 64.0, 1.5, Figure::new(Tex::Steve));
    let hit = Figure {
        wash: flashing.then_some([r, g, b, strength]),
        ..Figure::new(Tex::Steve)
    };
    s.figure(90.0, 64.0, 1.5, hit);
    let angle = if flashing { 0.0 } else { -35.0 };
    swung(s, Tex::Sword, (68.0, 40.0), 24.0, angle, 1.0);
    s.chip(30.0, 4.0, "Normal");
    s.chip(90.0, 4.0, "When hit");
}

pub fn nick_hider(s: &mut Stage, mods: &Mods) {
    s.world(72.0);
    shadow(s, 60.0, 72.0, 28.0);
    s.figure(60.0, 72.0, 1.6, Figure::new(Tex::Steve));
    let spans = name_spans(mods.config.nick_text());
    s.tag(60.0, 7.0, &spans, 1.3, (true, true));
    if mods.config.flag(mako_mods::NICK_HIDER, "skin") {
        s.chip(98.0, 36.0, "Steve");
        s.chip(98.0, 49.0, "skin");
    }
    s.chip(22.0, 36.0, "Only");
    s.chip(22.0, 49.0, "you see");
}

pub fn block_outline(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::BLOCK_OUTLINE;
    s.world(62.0);
    let (top, side) = (15.0, 28.0);
    let [t, l, r, c, lb, b, rb] = s.cube(60.0, top, side, (Tex::GrassTop, Tex::GrassSide));
    if mods.config.flag(id, "fill") {
        let fill = packed(mods.config.color(id, "fill_color"));
        for face in [[l, t, c], [l, c, lb], [c, r, b]] {
            s.quad(face, fill);
        }
    }
    let width = number(mods, id, "thickness", 2.0) * 0.6;
    let line = packed(mods.config.color(id, "color"));
    for (from, to) in [
        (t, l),
        (t, r),
        (l, c),
        (r, c),
        (l, lb),
        (r, rb),
        (c, b),
        (lb, b),
        (rb, b),
    ] {
        s.line(from, to, width, line);
    }
    crosshair_mark(s, 60.0, top + side / 2.0);
}

fn crosshair_mark(s: &mut Stage, x: f32, y: f32) {
    s.rect(x - 4.0, y - 0.5, 9.0, 1.0, rgba(WHITE, 0.95));
    s.rect(x, y - 4.5, 1.0, 9.0, rgba(WHITE, 0.95));
}

pub fn hurt_cam(s: &mut Stage, mods: &Mods) {
    let strength = number(mods, mako_mods::HURT_CAM, "strength", 100.0) / 100.0;
    let beat = cycle(s.t, 1.8);
    let kick = (1.0 - beat * 1.6).max(0.0);
    let tilt = HURT_TILT_DEGREES * strength * kick;
    let bottom = s.bottom();
    s.sky(SKY_TOP, SKY_LOW, bottom);
    s.turned((W / 2.0, H / 2.0), tilt, |s| {
        for column in -5..13 {
            let x = column as f32 * BLOCK;
            s.tile(Tex::GrassSide, x, 50.0, BLOCK, 1.0);
            for row in 1..6 {
                s.tile(Tex::Dirt, x, 50.0 + row as f32 * BLOCK, BLOCK, 1.0);
            }
        }
        s.figure(92.0, 50.0, 1.0, Figure::new(Tex::Zombie));
    });
    let area = s.bleed;
    for (x, y, w, h, _, alpha) in border_view::vignette_rects((area.w, area.h), kick * 0.8) {
        s.rect(area.x + x, area.y + y, w, h, rgba(0xc00000, alpha));
    }
    crosshair_mark(s, W / 2.0, H / 2.0);
    let text = format!("Camera tilt {:.0}°", HURT_TILT_DEGREES * strength);
    s.chip(W / 2.0, 68.0, &text);
}

pub fn motion_blur(s: &mut Stage, mods: &Mods) {
    let value = number(mods, mako_mods::MOTION_BLUR, "strength", 5.0);
    let t = ((value - 1.0) / 9.0).clamp(0.0, 1.0);
    let x = 84.0 - cycle(s.t + 1.0, 2.0) * 24.0;
    s.world(64.0);
    let ghosts = 2 + (t * 5.0).round() as u32;
    for i in (1..=ghosts).rev() {
        let alpha = (1.0 - i as f32 / (ghosts as f32 + 1.0)) * (0.3 + 0.45 * t);
        let ghost = Figure {
            alpha,
            ..Figure::new(Tex::Zombie)
        };
        s.figure(x - i as f32 * (4.0 + 5.0 * t), 64.0, 1.5, ghost);
    }
    s.figure(x, 64.0, 1.5, Figure::new(Tex::Zombie));
    let text = format!("Blur strength {value:.0}");
    s.chip(W / 2.0, 3.0, &text);
}

pub fn fullbright(s: &mut Stage, mods: &Mods) {
    let brightness = number(mods, mako_mods::FULLBRIGHT, "brightness", 100.0) / 100.0;
    let area = s.bleed;
    let side = 20.0;
    let columns = (area.x / side).floor() as i32..((area.x + area.w) / side).ceil() as i32;
    let rows = (area.y / side).floor() as i32..((area.y + area.h) / side).ceil() as i32;
    for row in rows {
        for column in columns.clone() {
            let ore = matches!((column.rem_euclid(3), row.rem_euclid(3)), (1, 2) | (2, 0));
            let tex = if ore { Tex::DiamondOre } else { Tex::Stone };
            s.tile(tex, column as f32 * side, row as f32 * side, side, 1.0);
        }
    }
    s.figure(30.0, 72.0, 1.4, Figure::new(Tex::Zombie));
    s.figure(90.0, 72.0, 1.4, Figure::new(Tex::Zombie));
    let dark = 0.93;
    s.rect(area.x, area.y, W / 2.0 - area.x, area.h, rgba(0, dark));
    let lit = dark * (1.0 - brightness);
    let right = area.x + area.w - W / 2.0;
    s.rect(W / 2.0, area.y, right, area.h, rgba(0, lit));
    divider(s, "Off", "Fullbright");
}

pub fn glint(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::GLINT_COLOR;
    let strength = number(mods, id, "strength", 100.0);
    let speed = number(mods, id, "speed", 100.0) / 100.0;
    let tint = mako_mods::glint_tint(mods.config.color(id, "color"), strength);
    let area = s.bleed;
    s.ui.gradient_rect(
        (s.ox + area.x, s.oy + area.y, area.w, area.h),
        (rgb(0x2a2f3a), rgb(0x12141a)),
        0.0,
    );
    let time = s.t * speed;
    let art = std::sync::Arc::clone(&s.art);
    let shine = art.image(Tex::Glint);
    for (tex, x) in [(Tex::Sword, 10.0), (Tex::Bow, 66.0)] {
        let corners = [(x, 18.0), (x + 44.0, 18.0), (x, 62.0)];
        s.texture(corners, tex, Region::WHOLE, |pixel, i, j| {
            let [r, g, b, a] = color(pixel);
            let glow = shine.map_or_else(
                || 0.5 + 0.5 * ((i + j) as f32 * 0.55 - time * 4.0).sin(),
                |image| {
                    let w = image.width as f32;
                    let region = Region {
                        u: 0.0,
                        v: 0.0,
                        w,
                        h: w,
                        sheet: w,
                    };
                    let u = ((i + j) as f32 * 3.0 + time * 24.0).rem_euclid(w);
                    let v = (j as f32 * 3.0).rem_euclid(w);
                    f32::from(sample(image, region, u, v)[0]) / 255.0 * 1.6
                },
            );
            let add = |base: f32, ink: f32| (base + ink * glow).min(1.0);
            [add(r, tint[0]), add(g, tint[1]), add(b, tint[2]), a]
        });
    }
    s.chip(W / 2.0, 68.0, "Enchanted items");
}

pub fn tnt(s: &mut Stage) {
    s.world(68.0);
    let side = 16.0;
    for (i, start) in [70.0_f32, 30.0, 10.0].into_iter().enumerate() {
        let fuse = (start - s.t * 20.0).rem_euclid(80.0).floor();
        let cx = 20.0 + i as f32 * 40.0;
        let size = side * tnt_swell(fuse);
        let top = 68.0 - size * 2.0;
        shadow(s, cx, 68.0, size * 1.8);
        let [t, l, r, c, lb, b, _] = s.cube(cx, top, size, (Tex::TntTop, Tex::TntSide));
        let flash = rgba(WHITE, tnt_flash(fuse) * 0.7);
        for face in [[l, t, c], [l, c, lb], [c, r, b]] {
            s.quad(face, flash);
        }
        let mut text = String::new();
        let ink = crate::tnt_timer::label(fuse as i32, &mut text);
        s.tag(cx, top - 12.0, &[(text, ink)], 1.0, (true, false));
    }
}

pub fn low_fire(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::LOW_FIRE;
    let lower = number(mods, id, "lower", 50.0) / 100.0;
    let opacity = number(mods, id, "opacity", 100.0) / 100.0;
    let frame = (s.t * 16.0) as u32;
    for (right, drop, alpha) in [(false, 0.0, 1.0), (true, lower, opacity)] {
        half(s, right, |s, cx| {
            s.world(52.0);
            let frames = s
                .art
                .image(Tex::Fire)
                .map_or(1, |image| (image.height / image.width).max(1));
            let shift = drop * 34.0;
            let region = Region {
                u: 0.0,
                v: ((frame % frames) * 16) as f32,
                w: 16.0,
                h: 16.0,
                sheet: 16.0,
            };
            for (dx, lift) in [(-22.0, 0.0), (0.0, 7.0)] {
                let (x, y) = (cx + dx - 11.0, 28.0 + lift + shift);
                let corners = [(x, y), (x + 44.0, y), (x, y + 52.0)];
                s.texture(corners, Tex::Fire, region, |pixel, _, _| {
                    let [r, g, b, a] = color(pixel);
                    [r, g, b, a * alpha * 0.92]
                });
            }
        });
    }
    divider(s, "Vanilla", "Low fire");
}

pub fn low_health(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::LOW_HEALTH;
    let mut strength = number(mods, id, "strength", 70.0) / 100.0;
    let hearts = number(mods, id, "hearts", 4.0);
    if mods.config.flag(id, "pulse") {
        strength *= 0.78 + 0.22 * (s.t * 5.0).cos();
    }
    s.world(62.0);
    s.figure(84.0, 62.0, 1.1, Figure::new(Tex::Zombie));
    let area = s.bleed;
    for (x, y, w, h, ink, alpha) in border_view::vignette_rects((area.w, area.h), strength) {
        s.rect(area.x + x, area.y + y, w, h, rgba(ink, alpha));
    }
    crosshair_mark(s, W / 2.0, 34.0);
    s.hearts(20.0, 68.0, 9.0, (hearts * 2.0).round() as u32, 10);
    let text = format!("Red at {hearts} hearts or less");
    s.chip(W / 2.0, 3.0, &text);
}

pub fn chunk_borders(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::CHUNK_BORDERS;
    let bottom = s.bottom();
    s.sky(SKY_TOP, SKY_LOW, bottom);
    let at = |i: f32, j: f32| (60.0 + (i - j) * 11.0, 24.0 + (i + j) * 6.0);
    for j in 0..6 {
        for i in 0..6 {
            let (x, y) = (i as f32, j as f32);
            let inside = (1..5).contains(&i) && (1..5).contains(&j);
            let corners = [at(x, y), at(x + 1.0, y), at(x, y + 1.0)];
            let shade = if inside { 1.0 } else { 0.72 };
            s.face(corners, Tex::GrassTop, shade, 1.0);
        }
    }
    for i in 0..6 {
        let x = i as f32;
        let (a, b) = (at(x, 6.0), at(x + 1.0, 6.0));
        let (c, d) = (at(6.0, x), at(6.0, x + 1.0));
        s.face([a, b, (a.0, a.1 + 8.0)], Tex::Dirt, 0.8, 1.0);
        s.face([d, c, (d.0, d.1 + 8.0)], Tex::Dirt, 0.6, 1.0);
    }
    let tall = 22.0;
    let up = |(x, y): (f32, f32), h: f32| (x, y - h);
    let line = packed(mods.config.color(id, "color"));
    let corners = [at(1.0, 1.0), at(5.0, 1.0), at(5.0, 5.0), at(1.0, 5.0)];
    let walls = [(0, 1), (1, 2), (2, 3), (3, 0)];
    if mods.config.flag(id, "grid") {
        let faint = rgba(mods.config.color(id, "color") >> 8, 0.55);
        for (from, to) in walls {
            let (a, b): ((f32, f32), (f32, f32)) = (corners[from], corners[to]);
            for step in 1..8 {
                let k = step as f32 / 8.0;
                let foot = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
                s.line(foot, up(foot, tall), 0.5, faint);
            }
            for step in 1..4 {
                let h = step as f32 / 4.0 * tall;
                s.line(up(a, h), up(b, h), 0.5, faint);
            }
        }
    }
    for (from, to) in walls {
        s.line(corners[from], corners[to], 1.2, line);
        s.line(up(corners[from], tall), up(corners[to], tall), 1.2, line);
        s.line(corners[from], up(corners[from], tall), 1.2, line);
    }
    s.figure(
        at(3.0, 3.0).0,
        at(3.0, 3.0).1,
        0.55,
        Figure::new(Tex::Steve),
    );
    if mods.config.flag(id, "nearby") {
        let nearby = packed(mods.config.color(id, "nearby_color"));
        for (i, j) in [
            (0.0, 0.0),
            (6.0, 0.0),
            (0.0, 6.0),
            (6.0, 6.0),
            (6.0, 3.0),
            (3.0, 6.0),
        ] {
            let foot = at(i, j);
            s.line(foot, up(foot, tall), 1.2, nearby);
        }
    }
}

pub fn fov_changer(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::FOV_CHANGER;
    let custom = mods.config.flag(id, "custom_fov");
    let base = if custom {
        number(mods, id, "fov", 90.0)
    } else {
        VANILLA_FOV
    };
    let sprint = if mods.config.flag(id, "no_sprint") {
        1.0
    } else {
        SPRINT_FOV
    };
    let sprinting = cycle(s.t + 1.0, 2.4) < 0.75;
    let widen = if sprinting { 1.0 } else { 0.0 };
    for (right, fov) in [
        (false, VANILLA_FOV * (1.0 + (SPRINT_FOV - 1.0) * widen)),
        (true, base * (1.0 + (sprint - 1.0) * widen)),
    ] {
        half(s, right, |s, cx| {
            corridor(s, cx, fov);
            let text = format!("FOV {:.0}", fov.min(180.0));
            s.chip(cx, 68.0, &text);
        });
    }
    divider(s, "Vanilla", "With mod");
}

fn corridor(s: &mut Stage, cx: f32, fov: f32) {
    let focal = 30.0 / (fov.clamp(30.0, 160.0).to_radians() / 2.0).tan();
    let horizon = 34.0;
    s.world(horizon);
    for z in [11.0_f32, 8.0, 5.5, 3.6, 2.3] {
        let scale = focal / z;
        let size = 1.1 * scale;
        for side in [-2.4_f32, 2.4] {
            let x = cx + side * scale - size / 2.0;
            for level in 0..3 {
                let y = horizon + 1.5 * scale - (level + 1) as f32 * size;
                s.tile(Tex::Planks, x, y, size, 1.0 - z * 0.025);
            }
        }
    }
}

fn mix(from: u32, to: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        (a + (b - a) * t).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

fn sky_colour(ticks: f32) -> u32 {
    let height = (ticks / 24_000.0 * std::f32::consts::TAU).sin();
    let day = mix(NIGHT, SKY_TOP, height * 3.0 + 0.5);
    mix(day, DUSK, (1.0 - height.abs() / 0.25) * 0.5)
}

pub fn environment(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::ENVIRONMENT;
    let time = mods.config.choice(id, "time").min(TIME_NAMES.len() - 1);
    let weather = mods
        .config
        .choice(id, "weather")
        .min(WEATHER_NAMES.len() - 1);
    let ticks = match time {
        0 => PRESET_TICKS[1],
        5 => number(mods, id, "custom_time", 6000.0),
        index => PRESET_TICKS[index - 1],
    };
    let top = sky_colour(ticks);
    let ground = 56.0;
    s.sky(top, mix(top, FOG, 0.35), ground);
    let angle = ticks / 24_000.0 * std::f32::consts::TAU;
    let day = angle.sin() >= 0.0;
    let phase = if day {
        angle
    } else {
        angle + std::f32::consts::PI
    };
    let (bx, by) = (W / 2.0 - phase.cos() * 46.0, 48.0 - phase.sin() * 30.0);
    if day {
        let art = std::sync::Arc::clone(&s.art);
        let side = art.image(Tex::Sun).map_or(16, |image| image.width.min(32));
        let corners = [
            (bx - 14.0, by - 14.0),
            (bx + 14.0, by - 14.0),
            (bx - 14.0, by + 14.0),
        ];
        let region = Region {
            u: 0.0,
            v: 0.0,
            w: side as f32,
            h: side as f32,
            sheet: side as f32,
        };
        s.texture(corners, Tex::Sun, region, |pixel, _, _| {
            let [r, g, b, a] = color(pixel);
            [r, g, b, a * r.max(g).max(b)]
        });
    } else {
        s.rect(bx - 6.0, by - 6.0, 12.0, 12.0, rgb(0xe8e8f0));
        for (x, y) in [
            (14.0, 10.0),
            (34.0, 22.0),
            (70.0, 8.0),
            (98.0, 26.0),
            (110.0, 6.0),
        ] {
            s.rect(x, y, 1.0, 1.0, rgb(WHITE));
        }
    }
    if !mods.config.flag(id, "hide_clouds") {
        let cloud = rgba(WHITE, if day { 0.85 } else { 0.3 });
        let drift = cycle(s.t, 30.0) * 40.0;
        for (x, y, w) in [(-10.0, 8.0, 34.0), (50.0, 16.0, 42.0), (96.0, 4.0, 30.0)] {
            s.rect(x + drift, y, w, 6.0, cloud);
            s.rect(x + drift + 6.0, y - 3.0, w - 16.0, 3.0, cloud);
        }
    }
    let light = if day { 1.0 } else { 0.4 };
    s.ground(ground, light);
    for x in [22.0, 92.0] {
        s.figure(x, ground, 0.9, Figure::new(Tex::Zombie));
    }
    let fog = match mods.config.choice(id, "fog") {
        0 => 0.55,
        1 => 0.3,
        2 => 0.12,
        _ => (99.0 - number(mods, id, "fog_distance", 90.0)) / 24.0 * 0.55,
    };
    let area = s.bleed;
    for step in 0..6 {
        let alpha = fog * (step + 1) as f32 / 6.0;
        let y = ground - 24.0 + step as f32 * 4.0;
        s.rect(area.x, y, area.w, 4.0, rgba(mix(top, FOG, 0.6), alpha));
    }
    if weather >= 2 {
        let dark = if weather == 3 { 0.5 } else { 0.3 };
        s.rect(area.x, area.y, area.w, area.h, rgba(0x202030, dark));
        for i in 0..28 {
            let x = area.x + (i as f32 * 37.0).rem_euclid(area.w);
            let y = area.y + (i as f32 * 23.0 + s.t * 90.0).rem_euclid(area.h);
            s.line((x, y), (x - 2.0, y + 7.0), 0.8, rgba(0xa0b4ff, 0.85));
        }
    }
    if weather == 3 {
        let bolt = rgb(0xfff5a0);
        s.line((62.0, 0.0), (54.0, 22.0), 1.8, bolt);
        s.line((54.0, 22.0), (63.0, 26.0), 1.8, bolt);
        s.line((63.0, 26.0), (52.0, ground), 1.8, bolt);
    }
    let name = if time == 0 && weather == 0 {
        "Server time and weather".to_owned()
    } else {
        format!("{} - {}", TIME_NAMES[time], WEATHER_NAMES[weather])
    };
    s.chip(W / 2.0, 68.0, &name);
}

pub fn nametag(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::NAMETAG;
    let scale = number(mods, id, "scale", 1.0).clamp(0.5, 2.0) * 1.2;
    let look = (
        mods.config.flag(id, "background"),
        mods.config.flag(id, "shadow"),
    );
    s.world(74.0);
    shadow(s, 60.0, 74.0, 26.0);
    s.figure(60.0, 74.0, 1.5, Figure::new(Tex::Steve));
    let spans = [("Steve".to_owned(), WHITE)];
    s.tag(60.0, 24.0 - 9.0 * scale, &spans, scale, look);
}

fn hotbar(s: &mut Stage, selected: f32) {
    let (slot, x) = (11.0, W / 2.0 - 49.5);
    s.rect(x - 1.0, H - 13.0, 101.0, 12.0, rgba(0, 0.55));
    for i in 0..9 {
        let left = x + i as f32 * slot;
        s.stroke(left, H - 12.0, slot, 10.0, rgba(0x8b8b8b, 0.8), 0.6);
    }
    let left = x + selected * slot;
    s.stroke(left - 1.0, H - 13.0, slot + 2.0, 12.0, rgb(WHITE), 1.2);
}

pub fn titles(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::TITLES;
    let k = number(mods, id, "scale", 70.0) / 100.0;
    let alpha = number(mods, id, "opacity", 100.0) / 100.0;
    s.world(58.0);
    hotbar(s, 0.0);
    if mods.config.flag(id, "titles") {
        let title = 3.0 * k;
        let small = 1.5 * k;
        let block = 8.0 * title + 8.0 * small + 3.0;
        let shift = number(mods, id, "offset", 0.0) / 100.0 * H;
        let y = (12.0 + shift).clamp(1.0, (H - block - 24.0).max(1.0));
        s.text(W / 2.0, y, "Victory!", rgba(0xffaa00, alpha), title);
        let below = y + 8.0 * title + 3.0;
        s.text(
            W / 2.0,
            below,
            "You won the game",
            rgba(WHITE, alpha),
            small,
        );
    } else {
        s.chip(W / 2.0, 20.0, "Titles hidden");
    }
    if mods.config.flag(id, "action_bar") {
        s.text(W / 2.0, H - 24.0, "+25 coins", rgb(0x55ff55), 1.0);
    }
}

pub fn boss_bar(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::BOSS_BAR;
    s.world(60.0);
    crosshair_mark(s, W / 2.0, H / 2.0);
    if mods.config.flag(id, "hide") {
        s.chip(W / 2.0, 14.0, "Boss bar hidden");
        return;
    }
    let Some((w, _)) = s.element_size(id, mods) else {
        return;
    };
    let fit = (W / w).min(1.0);
    let offset = number(mods, id, "offset", 0.0) * 0.4;
    s.element(id, mods, (W - w * fit) / 2.0, 6.0 + offset, fit);
}

pub fn scoreboard(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::SCOREBOARD;
    s.world(60.0);
    crosshair_mark(s, W / 2.0, H / 2.0);
    if mods.config.flag(id, "hide") {
        s.chip(W / 2.0, 14.0, "Scoreboard hidden");
        return;
    }
    let Some((w, h)) = s.element_size(id, mods) else {
        return;
    };
    let fit = ((W - 4.0) / w).min((H - 4.0) / h).min(1.0);
    let left = mods.config.choice(id, "side") == 1;
    let x = if left { 1.0 } else { W - w * fit - 1.0 };
    let offset = number(mods, id, "offset", 0.0) / 100.0 * H;
    let y = ((H - h * fit) / 2.0 + offset).clamp(1.0, H - h * fit - 1.0);
    s.element(id, mods, x, y, fit);
}

pub fn chat(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::CHAT;
    let stamp = if mods.config.flag(id, "timestamps") {
        "[12:04] "
    } else {
        ""
    };
    let mut lines: Vec<(&str, u32, Option<&str>)> =
        vec![("<Alex> nice", WHITE, None), ("Jeb joined", YELLOW, None)];
    if mods.config.flag(id, "stack") {
        lines.push(("<Steve> gg", WHITE, Some(" [x3]")));
    } else {
        lines.extend([("<Steve> gg", WHITE, None); 3]);
    }
    let back = (0.5 * number(mods, id, "background", 100.0) / 100.0).clamp(0.0, 1.0);
    s.world(48.0);
    hotbar(s, 0.0);
    let line = 9.0;
    let top = H - 17.0 - line * lines.len() as f32;
    let height = line * lines.len() as f32 + 1.0;
    s.rect(2.0, top - 1.0, 104.0, height, rgba(0, back));
    for (row, (text, ink, count)) in lines.into_iter().enumerate() {
        let y = top + line * row as f32;
        let full = format!("{stamp}{text}");
        let end = s.text_at(4.0, y, &full, rgb(ink), 1.0);
        if let Some(count) = count {
            s.text_at(4.0 + end, y, count, rgb(GREY), 1.0);
        }
    }
}

pub fn waypoints(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::WAYPOINTS;
    let ground = 56.0;
    let max = number(mods, id, "max_distance", 0.0);
    let beacon = mods.config.flag(id, "beacon");
    let distance = mods.config.flag(id, "distance");
    s.world(ground);
    for (cx, base, name, meters, ink) in [
        (32.0, ground + 4.0, "Home", 128, 0x55ffff),
        (90.0, ground - 2.0, "Base", 2350, 0xffaa00),
    ] {
        if max > 0.0 && f64::from(meters) > f64::from(max) {
            continue;
        }
        if beacon {
            let top = s.bleed.y;
            s.rect(cx - 2.5, top, 5.0, base - top, rgba(ink, 0.35));
            s.rect(cx - 1.0, top, 2.0, base - top, rgba(ink, 0.9));
        }
        let label = if distance {
            format!("{name} {meters}m")
        } else {
            name.to_owned()
        };
        let y = base - 30.0;
        let w = s.width(&label);
        s.rect(cx - w / 2.0 - 2.0, y - 2.0, w + 3.0, 11.0, rgba(0, 0.5));
        s.text(cx, y, &label, rgb(ink), 1.0);
    }
}

pub fn particles(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::PARTICLE_CHANGER;
    let count = |key| number(mods, id, key, 1.0).round().clamp(1.0, 5.0) as u32;
    let crits = count("crit_multiplier");
    let sharp = count("sharpness_multiplier");
    let size = 6.0 * number(mods, id, "size", 100.0).clamp(50.0, 200.0) / 100.0;
    s.world(68.0);
    shadow(s, 60.0, 68.0, 24.0);
    s.figure(60.0, 68.0, 1.5, Figure::new(Tex::Zombie));
    let spread = 0.8 + 0.2 * cycle(s.t + 0.6, 1.2);
    let mut seed = 0x2545_f491u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let art = std::sync::Arc::clone(&s.art);
    for (amount, tex, side) in [(crits, Tex::Crit, -1.0), (sharp, Tex::MagicCrit, 1.0)] {
        let width = art.image(tex).map_or(8, |image| image.width.min(16)) as f32;
        let region = Region {
            u: 0.0,
            v: 0.0,
            w: width,
            h: width,
            sheet: width,
        };
        for _ in 0..6 * amount {
            let x = 60.0 + side * (8.0 + next() * 36.0) * spread;
            let y = 14.0 + next() * 46.0;
            let (x, y) = (x - size / 2.0, y - size / 2.0);
            let corners = [(x, y), (x + size, y), (x, y + size)];
            s.texture(corners, tex, region, |pixel, _, _| color(pixel));
        }
    }
    s.chip(24.0, 3.0, "Crits");
    s.chip(94.0, 3.0, "Sharpness");
}

pub fn tab_list(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::TAB_LIST;
    let k = number(mods, id, "scale", 100.0) / 100.0;
    let numbers = mods.config.flag(id, "ping_numbers");
    let heads = mods.config.flag(id, "heads");
    let back = (0.5 * number(mods, id, "background", 100.0) / 100.0).clamp(0.0, 1.0);
    let players = [
        ("Steve", 23, Tex::Steve),
        ("Alex", 61, Tex::Steve),
        ("Jeb", 148, Tex::Zombie),
        ("Notch", 310, Tex::Steve),
    ];
    s.world(62.0);
    let header = mods.config.flag(id, "header").then_some("Mako Network");
    let footer = mods.config.flag(id, "footer").then_some("makoclient.com");
    let ping_w = if numbers {
        s.width("310ms") + 4.0
    } else {
        14.0
    };
    let name_w = players
        .iter()
        .map(|(name, _, _)| s.width(name))
        .fold(0.0, f32::max);
    let head_w = if heads { 11.0 } else { 0.0 };
    let title_w = header.into_iter().chain(footer).map(|t| s.width(t));
    let list_w = ((name_w + ping_w + head_w + 6.0).max(title_w.fold(0.0, f32::max)) + 4.0) * k;
    let row = 9.0 * k;
    let extra = |text: Option<&str>| if text.is_some() { row + 2.0 } else { 0.0 };
    let total = extra(header) + row * players.len() as f32 + extra(footer) + 2.0;
    let x = (W - list_w - 2.0) / 2.0;
    let mut y = ((H - total) / 2.0).max(1.0);
    s.rect(x, y, list_w + 2.0, total, rgba(0, back));
    y += 1.0;
    if let Some(text) = header {
        s.text(W / 2.0, y, text, rgb(WHITE), k);
        y += row + 2.0;
    }
    for (name, ping, skin) in players {
        s.rect(x + 1.0, y, list_w, row - 1.0, rgba(WHITE, 0.125));
        if heads {
            s.head(skin, x + 2.0, y, 8.0 * k);
        }
        s.text_at(x + 2.0 + head_w * k, y, name, rgb(WHITE), k);
        let right = x + 1.0 + list_w;
        if numbers {
            let value = format!("{ping}ms");
            let ink = match ping {
                0..100 => 0x55ff55,
                100..200 => YELLOW,
                _ => 0xff5555,
            };
            let left = right - (s.width(&value) + 1.0) * k;
            s.text_at(left, y, &value, rgb(ink), k);
        } else {
            let bars = match ping {
                0..150 => 5,
                150..300 => 3,
                _ => 1,
            };
            for bar in 0..5 {
                let height = (bar + 1) as f32 * 1.4 * k;
                let ink = if bar < bars {
                    rgb(0x55ff55)
                } else {
                    rgba(0, 0.5)
                };
                let left = right - (11.0 - bar as f32 * 2.0) * k;
                s.rect(left, y + row - 2.0 - height, k, height, ink);
            }
        }
        y += row;
    }
    if let Some(text) = footer {
        s.text(W / 2.0, y + 2.0, text, rgb(GREY), k);
    }
}

pub fn freelook(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::FREELOOK;
    s.world(58.0);
    let angle = 0.6 + s.t * 1.1;
    let (cx, cy, rx, ry) = (60.0, 52.0, 44.0, 16.0);
    let orbit = |a: f32| (cx + a.cos() * rx, cy + a.sin() * ry);
    for step in 0..40 {
        let (x, y) = orbit(step as f32 / 40.0 * std::f32::consts::TAU);
        s.rect(x - 0.7, y - 0.7, 1.4, 1.4, rgba(WHITE, 0.6));
    }
    let camera = orbit(angle);
    let player = |s: &mut Stage| {
        let figure = Figure {
            back: true,
            ..Figure::new(Tex::Steve)
        };
        s.figure(cx, 58.0, 1.2, figure);
    };
    let marker = |s: &mut Stage| {
        s.line(camera, (cx, 30.0), 0.8, rgba(YELLOW, 0.8));
        s.round(
            camera.0 - 6.0,
            camera.1 - 4.0,
            10.0,
            8.0,
            rgb(0x20242c),
            2.0,
        );
        s.round(camera.0 + 3.0, camera.1 - 2.5, 4.0, 5.0, rgb(YELLOW), 1.0);
    };
    if camera.1 < cy {
        marker(s);
        player(s);
    } else {
        player(s);
        marker(s);
    }
    s.chip(W / 2.0, 3.0, "Camera turns, you don't");
    let verb = match mods.config.choice(id, "mode") {
        0 => "Hold",
        _ => "Press",
    };
    let text = format!("{verb} {}", bind_label(mods.config.key(id, "key")));
    s.chip(W / 2.0, 68.0, &text);
}

pub fn zoom(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::ZOOM;
    let key = mods.config.key(id, "key");
    let percent = number(mods, id, "fov_percent", 25.0).clamp(10.0, 100.0);
    let times = 100.0 / percent;
    s.world(58.0);
    let small = 0.35;
    s.figure(24.0, 58.0, small, Figure::new(Tex::Zombie));
    let (x, y, w, h) = (54.0, 8.0, 60.0, 56.0);
    s.stroke(17.0, 45.0, 14.0, 14.0, rgb(WHITE), 0.8);
    s.line((31.0, 45.0), (x, y), 0.6, rgba(WHITE, 0.8));
    s.line((31.0, 59.0), (x, y + h), 0.6, rgba(WHITE, 0.8));
    let clip = s.ui.narrow_clip((s.ox + x, s.oy + y, w, h));
    let px = small * times;
    s.sky(SKY_TOP, SKY_LOW, H);
    let feet = y + h / 2.0 + 20.0 * px;
    s.rect(x, feet, w, (y + h - feet).max(0.0), rgb(0x4f7f33));
    s.figure(x + w / 2.0, feet, px, Figure::new(Tex::Zombie));
    s.ui.restore_clip(clip);
    s.stroke(x, y, w, h, rgb(WHITE), 1.2);
    let conflict = mods.active(mako_mods::FREELOOK)
        && mods.config.key(mako_mods::FREELOOK, "key").same_as(key);
    s.chip(24.0, 3.0, &format!("{times:.1}x zoom"));
    if conflict {
        s.chip(W / 2.0, 68.0, "Freelook uses this key");
    } else {
        s.chip(W / 2.0, 68.0, &format!("Hold {}", bind_label(key)));
    }
}

pub fn crosshair(s: &mut Stage, mods: &Mods) {
    s.world(56.0);
    let scale = 3.0;
    let base = s.ui.scale();
    let center = ((s.ox + W / 2.0) / scale, (s.oy + H / 2.0) / scale);
    s.ui.set_scale(base * scale);
    Crosshair::from_config(&mods.config)
        .for_preview()
        .draw(s.ui, center, false);
    s.ui.set_scale(base);
}

fn side_figure(s: &mut Stage, cx: f32, feet: f32, px: f32, stride: f32, lean: f32) {
    let hip = (cx, feet - 12.0 * px);
    let (sin, cos) = lean.to_radians().sin_cos();
    let along = |length: f32| (hip.0 + sin * length * px, hip.1 - cos * length * px);
    let shoulder = along(10.0);
    let neck = along(12.0);
    let ink = |pixel, _, _| color(pixel);
    let limb = |s: &mut Stage, pivot: (f32, f32), degrees: f32, u: f32| {
        s.turned(pivot, degrees, |s| {
            let (x, y) = (pivot.0 - 2.0 * px, pivot.1 - px);
            let corners = [(x, y), (x + 4.0 * px, y), (x, y + 12.0 * px)];
            s.texture(corners, Tex::Steve, Region::skin(u, 20.0, 4.0, 12.0), ink);
        });
    };
    limb(s, shoulder, stride, 40.0);
    limb(s, (hip.0, hip.1 + px), -stride, 0.0);
    limb(s, (hip.0, hip.1 + px), stride, 0.0);
    s.turned(hip, lean, |s| {
        let (x, y) = (hip.0 - 2.0 * px, hip.1 - 12.0 * px);
        let corners = [(x, y), (x + 4.0 * px, y), (x, y + 12.0 * px)];
        s.texture(
            corners,
            Tex::Steve,
            Region::skin(16.0, 20.0, 4.0, 12.0),
            ink,
        );
    });
    limb(s, shoulder, -stride, 40.0);
    let (x, y) = (neck.0 - 4.0 * px, neck.1 - 7.0 * px);
    let corners = [(x, y), (x + 8.0 * px, y), (x, y + 8.0 * px)];
    s.texture(corners, Tex::Steve, Region::skin(0.0, 8.0, 8.0, 8.0), ink);
}

fn keycap(s: &mut Stage, cx: f32, y: f32, name: &str, down: bool) {
    let w = s.width(name) + 10.0;
    let press = if down { 2.0 } else { 0.0 };
    s.round(cx - w / 2.0, y + 2.0, w, 14.0, rgb(0x50545c), 3.0);
    s.round(cx - w / 2.0, y + press, w, 14.0, rgb(0xd8dce4), 3.0);
    s.text(cx, y + press + 3.0, name, rgb(0x202020), 1.0);
}

fn status_text(s: &mut Stage, id: &str, mods: &Mods) {
    match s.element_size(id, mods) {
        Some((w, _)) => {
            let fit = ((W - 6.0) / w).min(1.0);
            s.element(id, mods, (W - w * fit) / 2.0, 5.0, fit);
        }
        None => s.chip(W / 2.0, 5.0, "Status text off"),
    }
}

pub fn toggle_sprint(s: &mut Stage, mods: &Mods) {
    s.world(68.0);
    let stride = 38.0 * (s.t * 9.0 + 1.6).sin();
    for (i, y) in [34.0, 44.0, 54.0].into_iter().enumerate() {
        let shift = cycle(s.t + i as f32 * 0.2, 0.5) * 10.0;
        s.rect(38.0 - shift, y, 16.0, 1.0, rgba(WHITE, 0.85));
    }
    side_figure(s, 66.0, 68.0, 1.4, stride, 14.0);
    keycap(s, 22.0, 34.0, "Ctrl", cycle(s.t, 2.0) < 0.15);
    s.label(22.0, 54.0, "once");
    status_text(s, mako_mods::TOGGLE_SPRINT, mods);
}

pub fn toggle_sneak(s: &mut Stage, mods: &Mods) {
    s.world(68.0);
    let stride = 16.0 * (s.t * 3.0 + 1.2).sin();
    side_figure(s, 68.0, 68.0, 1.4, stride, 34.0);
    keycap(s, 24.0, 34.0, "Shift", cycle(s.t, 2.0) < 0.15);
    s.label(24.0, 54.0, "once");
    status_text(s, mako_mods::TOGGLE_SNEAK, mods);
}

pub fn trade(s: &mut Stage, mods: &Mods) {
    s.world(66.0);
    for (cx, health, name) in [(22.0, 16, "You"), (98.0, 12, "Them")] {
        s.figure(cx, 66.0, 1.2, Figure::new(Tex::Steve));
        s.hearts(cx - 20.0, 18.0, 5.0, health, 9);
        s.label(cx, 6.0, name);
    }
    if let Some((w, _)) = s.element_size(mako_mods::TRADE_INDICATOR, mods) {
        s.element(mako_mods::TRADE_INDICATOR, mods, 60.0 - w, 34.0, 2.0);
    }
    s.label(60.0, 54.0, "health lead");
}

pub fn combo(s: &mut Stage, mods: &Mods) {
    s.world(68.0);
    let hit = cycle(s.t, 0.6) < 0.35;
    let target = Figure {
        wash: hit.then_some([1.0, 0.0, 0.0, 0.35]),
        ..Figure::new(Tex::Zombie)
    };
    s.figure(78.0, 68.0, 1.4, target);
    let angle = if hit { 10.0 } else { -30.0 };
    swung(s, Tex::Sword, (50.0, 46.0), 28.0, angle, 1.0);
    if let Some((w, _)) = s.element_size(mako_mods::COMBO, mods) {
        let scale = 1.6_f32.min((W - 4.0) / w);
        let x = (W - w * scale) / 2.0;
        s.element(mako_mods::COMBO, mods, x, 4.0, scale);
    }
}

pub fn block_info(s: &mut Stage, mods: &Mods) {
    s.world(68.0);
    let id = mako_mods::BLOCK_INFO;
    s.cube(60.0, 34.0, 18.0, (Tex::Stone, Tex::Stone));
    crosshair_mark(s, 60.0, 43.0);
    if let Some((w, _)) = s.element_size(id, mods) {
        let scale = 1.2_f32.min((W - 4.0) / w);
        s.element(id, mods, (W - w * scale) / 2.0, 3.0, scale);
    }
}

pub fn now_playing(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::NOW_PLAYING;
    let sky = lyrics_places(&mods.config)
        .1
        .then(|| sky_lyrics(&mods.config));
    s.sky(NIGHT, 0x8350a8, 70.0);
    let area = s.bleed;
    for star in 0..48 {
        let star = star as f32;
        let x = area.x + (star * 47.3).rem_euclid(area.w);
        let y = area.y + (star * 23.9).rem_euclid(60.0 - area.y);
        let light = 0.45 + 0.35 * (s.t * 1.3 + star * 2.1).sin();
        s.rect(x, y, 0.7, 0.7, rgba(WHITE, light));
    }
    s.ground(70.0, 0.35);
    if let Some(look) = &sky {
        words_in_the_sky(s, look);
    }
    match s.element_size(id, mods) {
        Some((w, h)) => {
            let scale = 0.72;
            let y = if sky.is_some() {
                77.0 - h * scale
            } else {
                (H - h * scale) / 2.0
            };
            s.element(id, mods, (W - w * scale) / 2.0, y, scale);
        }
        None if sky.is_none() => s.chip(W / 2.0, 34.0, "Box off"),
        None => {}
    }
}

fn sky_text_width(s: &mut Stage, text: &str, size: f32, pixels: bool) -> f32 {
    if pixels {
        (s.width(text) - 1.0) * size / 10.0
    } else {
        s.ui.text_width(text, size, Weight::SemiBold)
    }
}

fn words_in_the_sky(s: &mut Stage, look: &SkyLyrics) {
    let beat = cycle(s.t + 2.0, 5.0) * 5.0;
    let shown = beat.min((5.0 - beat) * 1.5).clamp(0.0, 0.5) * 2.0;
    let [r, g, b] = match look.color {
        SkyLyricsColor::Sky => [0.62, 0.30, 1.0],
        SkyLyricsColor::Cover => {
            let [r, g, b, _] = rgb(ACCENT);
            [r, g, b]
        }
        SkyLyricsColor::Own(color) => color,
    };
    let light = |c: f32| c + (1.0 - c) * 0.72;
    let ink = [light(r), light(g), light(b), shown];
    let size = 9.0 * look.size;
    let pixel = size / 10.0;
    let rows: &[&str] = if sky_text_width(s, SKY_WORDS, size, look.pixels) <= W - 8.0 {
        &[SKY_WORDS]
    } else {
        &["The words", "show up here"]
    };
    let above = (rows.len() - 1) as f32 / 2.0;
    for (row, text) in rows.iter().enumerate() {
        let w = sky_text_width(s, text, size, look.pixels);
        let x = (W - w) / 2.0;
        let middle = 19.0 + (row as f32 - above) * size * 1.2 - (1.0 - shown) * 1.5;
        for (spread, strength) in [(0.25, 0.3), (0.9, 0.2)] {
            let edge = size * spread;
            s.ui.soft_rect(
                s.ox + x,
                s.oy + middle - size * 0.2,
                w,
                size * 0.4,
                [r, g, b, strength * shown],
                size * 0.2,
                edge,
            );
        }
        if look.pixels {
            let origin = (s.ox + x, s.oy + middle - 3.5 * pixel);
            let font = s.frame.font;
            font.draw_scaled(s.ui, origin, text, ink, pixel, false);
        } else {
            let lower = s.ui.cap_middle(0.0, size, Weight::SemiBold);
            let y = s.oy + middle - lower;
            s.ui.text(s.ox + x, y, text, size, Weight::SemiBold, ink);
        }
    }
}

pub fn fly_boost(s: &mut Stage, mods: &Mods) {
    let times = number(mods, mako_mods::FLY_BOOST, "multiplier", 2.0);
    let bottom = s.bottom();
    s.sky(SKY_TOP, SKY_LOW, bottom);
    for (x, y, w) in [(4.0, 62.0, 34.0), (70.0, 14.0, 40.0), (84.0, 68.0, 28.0)] {
        let drift = cycle(s.t * times * 0.15, 1.0) * 30.0;
        s.rect(x - drift, y, w, 7.0, rgba(WHITE, 0.8));
    }
    let streaks = (times * 2.0).round().clamp(2.0, 16.0) as u32;
    for i in 0..streaks {
        let y = 22.0 + (i as f32 * 13.0).rem_euclid(38.0);
        let x = 4.0 + (i as f32 * 29.0).rem_euclid(40.0);
        s.rect(x, y, 8.0 + times * 3.0, 0.9, rgba(WHITE, 0.9));
    }
    s.turned((76.0, 40.0), 72.0, |s| {
        s.figure(76.0, 62.0, 1.4, Figure::new(Tex::Steve));
    });
    s.chip(W / 2.0, 3.0, &format!("{times:.1}x creative flight"));
}

pub fn shaders(s: &mut Stage) {
    for (right, lit) in [(false, false), (true, true)] {
        half(s, right, |s, cx| {
            let (top, low) = if lit {
                (0x3d5ea8, 0xffb070)
            } else {
                (SKY_TOP, SKY_LOW)
            };
            s.sky(top, low, 52.0);
            if lit {
                for (side, alpha) in [(30.0, 0.15), (20.0, 0.3), (11.0, 1.0)] {
                    let half = side / 2.0;
                    s.round(
                        cx + 12.0 - half,
                        24.0 - half,
                        side,
                        side,
                        rgba(0xfff0b0, alpha),
                        half,
                    );
                }
            }
            s.ground(52.0, if lit { 0.8 } else { 1.0 });
            if lit {
                s.quad(
                    [(cx - 6.0, 52.0), (cx + 6.0, 52.0), (cx - 24.0, 64.0)],
                    rgba(0, 0.45),
                );
            }
            s.figure(cx, 52.0, 1.1, Figure::new(Tex::Steve));
            if lit {
                let area = s.bleed;
                s.rect(area.x, area.y, area.w, area.h, rgba(0xff9040, 0.14));
            }
        });
    }
    divider(s, "Off", "Shader pack");
}

pub fn menu_blur(s: &mut Stage, mods: &Mods) {
    let blur = mako_mods::MenuBlur::resolve(&mods.config, true);
    let radius = blur.map_or(0.0, |blur| blur.radius) * 4.5;
    let keep = blur.map_or(1.0, |blur| blur.saturation);
    let area = s.bleed;
    let cell = 2.5;
    let columns = (area.w / cell).ceil() as u32;
    let rows = (area.h / cell).ceil() as u32;
    let corners = [
        (area.x, area.y),
        (area.x + columns as f32 * cell, area.y),
        (area.x, area.y + rows as f32 * cell),
    ];
    s.texels(corners, (columns, rows), |i, j| {
        let x = area.x + (i as f32 + 0.5) * cell;
        let y = area.y + (j as f32 + 0.5) * cell;
        let blurred = x >= W / 2.0;
        let mut sum = [0.0; 3];
        for dx in -2..=2 {
            for dy in -2..=2 {
                let step = if blurred { radius / 2.0 } else { 0.0 };
                let pixel = scenery(x + dx as f32 * step, y + dy as f32 * step);
                for (total, channel) in sum.iter_mut().zip(rgb(pixel)) {
                    *total += channel / 25.0;
                }
            }
        }
        if blurred {
            let grey = sum[0] * 0.3 + sum[1] * 0.59 + sum[2] * 0.11;
            sum = sum.map(|c| (grey + (c - grey) * keep).clamp(0.0, 1.0));
        }
        [sum[0], sum[1], sum[2], 1.0]
    });
    let (x, y) = (37.0, 24.0);
    s.round(x, y, 46.0, 40.0, rgb(0xc6c6c6), 2.0);
    for row in 0..3 {
        for column in 0..4 {
            let (sx, sy) = (x + 4.0 + column as f32 * 10.0, y + 6.0 + row as f32 * 10.0);
            s.rect(sx, sy, 8.0, 8.0, rgb(0x8b8b8b));
        }
    }
    s.sprite(Tex::Sword, x + 4.0, y + 6.0, 8.0, 8.0, 1.0);
    s.sprite(Tex::Bow, x + 14.0, y + 6.0, 8.0, 8.0, 1.0);
    s.sprite(Tex::Diamond, x + 24.0, y + 16.0, 8.0, 8.0, 1.0);
    divider(s, "Off", "Menu blur");
}

fn scenery(x: f32, y: f32) -> u32 {
    let inside = |left: f32, top: f32, w: f32, h: f32| {
        (left..left + w).contains(&x) && (top..top + h).contains(&y)
    };
    for tree in [6.0, 92.0] {
        if inside(tree, 20.0, 24.0, 18.0) {
            return 0x2f6b23;
        }
        if inside(tree + 9.0, 38.0, 6.0, 20.0) {
            return 0x5a3f22;
        }
    }
    if inside(98.0, 6.0, 12.0, 12.0) {
        return 0xfff0a0;
    }
    if y < 56.0 {
        SKY_TOP
    } else if y < 61.0 {
        0x5d9c3a
    } else if ((x / 6.0).floor() + (y / 6.0).floor()).rem_euclid(2.0) == 0.0 {
        0x866043
    } else {
        0x6e4d34
    }
}

fn held(s: &mut Stage, at: (f32, f32), scale: f32, degrees: f32, alpha: f32) {
    let (x, y) = at;
    let grip = (x + 6.0 * scale, y - 2.0 * scale);
    let side = 40.0 * scale;
    s.turned(grip, degrees, |s| {
        let (right, top) = (grip.0 + side * 0.18, grip.1 - side * 0.82);
        let left = right - side;
        let corners = [(right, top), (left, top), (right, top + side)];
        s.face(corners, Tex::Sword, 1.0, alpha);
    });
    let hand = (x + 4.0 * scale, y + 2.0 * scale);
    let elbow = (x + 22.0 * scale, y + 38.0 * scale);
    let (across, up) = (13.0 * scale, 5.0 * scale);
    let corners = [elbow, (elbow.0 + across, elbow.1 - up), hand];
    let skin = Region::skin(44.0, 20.0, 4.0, 12.0);
    s.texture(corners, Tex::Steve, skin, |pixel, _, _| {
        let [r, g, b, a] = color(pixel);
        [r, g, b, a * alpha]
    });
}

pub fn view_model(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::VIEW_MODEL;
    let value = |key, fallback| number(mods, id, key, fallback);
    let size = value("size", 100.0) / 100.0;
    let (x, y, z) = (value("x", 0.0), value("y", 0.0), value("z", 0.0));
    let scale = size * (1.0 - z / 200.0);
    s.world(52.0);
    crosshair_mark(s, W / 2.0, H / 2.0);
    let vanilla = (88.0, 54.0);
    let moved = (vanilla.0 + x * 0.4, vanilla.1 - y * 0.4);
    if scale != 1.0 || moved != vanilla {
        held(s, vanilla, 1.0, 0.0, 0.3);
    }
    held(s, moved, scale, 0.0, 1.0);
    s.chip(36.0, 3.0, &format!("Size {:.0}%", size * 100.0));
    s.chip(36.0, 17.0, &format!("X {x:.0}  Y {y:.0}  Z {z:.0}"));
}

pub fn old_animations(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::OLD_ANIMATIONS;
    let hit = mods.config.flag(id, "block_hit");
    let pose = mods.config.flag(id, "block_pose");
    s.world(52.0);
    s.figure(46.0, 60.0, 1.2, Figure::new(Tex::Zombie));
    crosshair_mark(s, W / 2.0, H / 2.0);
    let swing = if hit {
        (cycle(s.t + 0.1, 0.55) * std::f32::consts::PI).sin()
    } else {
        0.0
    };
    let tilt = if pose { -18.0 } else { 22.0 };
    let at = (86.0 - swing * 10.0, 52.0 + swing * 6.0);
    held(s, at, 1.0, tilt - swing * 45.0, 1.0);
    let text = match (hit, pose) {
        (true, true) => "1.7 block-hit",
        (true, false) => "Swing while blocking",
        (false, true) => "1.7 block pose",
        (false, false) => "Vanilla 1.8 block",
    };
    s.chip(W / 2.0, 3.0, text);
}

pub fn smooth_swap(s: &mut Stage, mods: &Mods) {
    let id = mako_mods::SMOOTH_SWAP;
    let speed = number(mods, id, "speed", 100.0) / 100.0;
    let depth = number(mods, id, "depth", 100.0) / 100.0;
    let phase = cycle(s.t * speed + 0.35, 1.2) * 3.0;
    let slot = phase as usize % 3;
    let within = phase.fract();
    let dip = (1.0 - within / 0.45).max(0.0);
    let selected = slot as f32 - (1.0 - (within / 0.25).min(1.0));
    s.world(52.0);
    let items = [Tex::Sword, Tex::Bow, Tex::Diamond];
    let drop = dip * depth * 28.0;
    s.sprite(items[slot], 68.0, 22.0 + drop, 40.0, 40.0, 1.0);
    hotbar(s, selected.max(0.0));
    for (i, tex) in items.into_iter().enumerate() {
        s.sprite(
            tex,
            W / 2.0 - 48.0 + i as f32 * 11.0,
            H - 11.0,
            8.0,
            8.0,
            1.0,
        );
    }
    s.chip(30.0, 3.0, &format!("Speed {:.0}%", speed * 100.0));
    s.chip(30.0, 17.0, &format!("Depth {:.0}%", depth * 100.0));
}

pub fn items_2d(s: &mut Stage) {
    let bob = (s.t * 2.5).sin() * 3.0;
    let turn = (s.t * 2.0 + 0.9).cos();
    half(s, false, |s, cx| {
        s.world(62.0);
        shadow(s, cx, 62.0, 22.0);
        let w = 34.0 * turn.abs().max(0.12);
        for layer in (1..6).rev() {
            let x = cx - w / 2.0 + layer as f32 * 1.1;
            let corners = [(x, 20.0 + bob), (x + w, 20.0 + bob), (x, 54.0 + bob)];
            s.face(corners, Tex::Sword, 0.45, 1.0);
        }
        s.sprite(Tex::Sword, cx - w / 2.0, 20.0 + bob, w, 34.0, 1.0);
    });
    half(s, true, |s, cx| {
        s.world(62.0);
        shadow(s, cx, 62.0, 22.0);
        s.sprite(Tex::Sword, cx - 17.0, 20.0 + bob, 34.0, 34.0, 1.0);
    });
    divider(s, "Vanilla 3D", "2D items");
}

pub fn item_physics(s: &mut Stage) {
    let bob = (s.t * 2.5).sin() * 4.0;
    for right in [false, true] {
        half(s, right, |s, cx| {
            s.sky(SKY_TOP, SKY_LOW, 34.0);
            let area = s.bleed;
            let side = 20.0;
            let first = (area.x / side).floor() as i32;
            let last = ((area.x + area.w) / side).ceil() as i32;
            let rows = ((s.bottom() - 34.0) / side).ceil() as i32;
            for row in 0..rows {
                for column in first..last {
                    let x = column as f32 * side;
                    let y = 34.0 + row as f32 * side;
                    s.tile(Tex::GrassTop, x, y, side, 0.85);
                }
            }
            if right {
                let corners = [(cx - 8.0, 46.0), (cx + 22.0, 52.0), (cx - 24.0, 60.0)];
                s.face(corners, Tex::Sword, 1.0, 1.0);
            } else {
                shadow(s, cx, 62.0, 20.0);
                s.sprite(Tex::Sword, cx - 14.0, 24.0 + bob, 28.0, 28.0, 1.0);
            }
        });
    }
    divider(s, "Floating", "Lying flat");
}

pub fn wavy_cape(s: &mut Stage) {
    s.world(70.0);
    let (cx, feet, px) = (80.0, 70.0, 1.6);
    let shoulder = feet - 24.0 * px;
    for segment in 0..22 {
        let along = segment as f32;
        let wave = (along * 0.45 - s.t * 7.0).sin() * (along * 0.22).min(3.0);
        let x = cx - 3.0 - along * 1.9;
        let y = shoulder + along * 0.5 + wave;
        let shade = 0.82 + 0.18 * (along * 0.45 - s.t * 7.0).cos();
        let ink = |r: f32, g: f32, b: f32| [r * shade, g * shade, b * shade, 1.0];
        s.rect(x - 2.0, y, 2.2, 17.0, ink(0.80, 0.16, 0.22));
        s.rect(x - 2.0, y + 6.0, 2.2, 4.0, ink(1.0, 0.83, 0.30));
    }
    let stride = 24.0 * (s.t * 6.0 + 1.4).sin();
    side_figure(s, cx, feet, px, stride, 4.0);
    s.chip(W / 2.0, 3.0, "Capes wave as you move");
}

pub fn scroll_tooltips(s: &mut Stage, mods: &Mods) {
    let lines = number(mods, mako_mods::SCROLL_TOOLTIPS, "lines", 1.0).round();
    s.world(56.0);
    let offset = cycle(s.t * lines + 1.0, 6.0) * 60.0;
    let (x, y, w) = (8.0, s.bleed.y, 76.0);
    let h = s.bleed.h;
    s.rect(x, y, w, h, rgba(0x100010, 0.94));
    s.stroke(x + 1.0, y - 2.0, w - 2.0, h + 4.0, rgba(0x5000ff, 0.6), 1.0);
    let text = [
        ("Great Sword", 0x55ffff),
        ("Sharpness V", GREY),
        ("Fire Aspect II", GREY),
        ("Knockback II", GREY),
        ("Looting III", GREY),
        ("Unbreaking III", GREY),
        ("", GREY),
        ("Forged by Jeb", 0xaa00aa),
        ("in the deep", 0xaa00aa),
        ("mines of old", 0xaa00aa),
        ("", GREY),
        ("+7 Damage", 0x5555ff),
    ];
    for (row, (line, ink)) in text.into_iter().enumerate() {
        let at = 6.0 + row as f32 * 10.0 - offset;
        s.text_at(x + 5.0, at, line, rgb(ink), 1.0);
    }
    let mouse = 104.0;
    s.round(mouse - 8.0, 26.0, 16.0, 26.0, rgb(0xe8e8ec), 8.0);
    s.round(mouse - 1.5, 30.0, 3.0, 8.0, rgb(0x404048), 1.5);
    let arrow = rgb(WHITE);
    s.line((mouse - 4.0, 20.0), (mouse, 16.0), 1.4, arrow);
    s.line((mouse + 4.0, 20.0), (mouse, 16.0), 1.4, arrow);
    s.line((mouse - 4.0, 58.0), (mouse, 62.0), 1.4, arrow);
    s.line((mouse + 4.0, 58.0), (mouse, 62.0), 1.4, arrow);
    let unit = if lines == 1.0 { "line" } else { "lines" };
    s.label(mouse, 66.0, &format!("{lines:.0} {unit}"));
}

pub fn health(s: &mut Stage, mods: &Mods) {
    let players = mods.config.flag(HEALTH_INDICATOR, "players");
    let mobs = mods.config.flag(HEALTH_INDICATOR, "mobs");
    s.world(70.0);
    for (cx, skin, name, health, shown) in [
        (32.0, Tex::Steve, Some("Steve"), 17, players),
        (88.0, Tex::Zombie, None, 7, mobs),
    ] {
        s.figure(cx, 70.0, 1.4, Figure::new(skin));
        if let Some(name) = name {
            s.tag(cx, 8.0, &[(name.to_owned(), WHITE)], 1.0, (true, false));
        }
        if shown {
            s.hearts(cx - 22.0, 17.0, 5.0, health, 10);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixing_colours_reaches_both_ends() {
        assert_eq!(mix(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0xfefefe, 0.5), 0x7f7f7f);
        assert_eq!(mix(0x102030, 0xffffff, -3.0), 0x102030);
    }

    #[test]
    fn the_sky_is_blue_at_noon_dark_at_midnight_and_warm_at_sunset() {
        assert_eq!(sky_colour(6000.0), SKY_TOP);
        assert_eq!(sky_colour(18_000.0), NIGHT);
        let sunset = sky_colour(12_000.0);
        assert_ne!(sunset, SKY_TOP);
        assert_ne!(sunset, NIGHT);
        assert!((sunset >> 16) > (sunset & 0xff));
    }
}
