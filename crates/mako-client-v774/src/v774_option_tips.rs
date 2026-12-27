//! What the options say when the mouse is on them. The words are the language file's; which
//! options have some and where the box goes is recorded on the real client
//! (`1.21.11-screens-tips`, run 52135532123).

use mako_render::{Ui, Weight};

use crate::game_options::GameOptions;
use crate::v774_chat::{FlatSpan, draw_tooltip, wrap_spans};
use crate::v774_options::{Lang, compose};
use crate::v774_settings::Setting;
use crate::widgets::Rect;

/// Real tooltips keep a 170 wide line (runs 50960239749, 50995912492).
const LINE_W: f32 = 170.0;
const TEXT_SIZE: f32 = 8.0;
/// From the box's place to the cursor that [`draw_tooltip`] wants for it.
const TO_CURSOR: f32 = 14.0;
/// A box that would end below this distance from the bottom goes above the widget: one ending 37
/// from the bottom stays below, one ending 24 from it does not.
const KEEP_FREE: f32 = 30.0;

/// The key of a setting's explanation, `None` for the settings without one.
fn key(setting: Setting, options: &GameOptions) -> Option<&'static str> {
    use Setting as S;
    let value = options.modern.int(setting);
    let pick = |keys: &[&'static str]| keys.get(usize::try_from(value).ok()?).copied();
    Some(match setting {
        S::InactivityFpsLimit => pick(&[
            "options.inactivityFpsLimit.minimized.tooltip",
            "options.inactivityFpsLimit.afk.tooltip",
        ])?,
        S::GraphicsPreset => "options.graphics.preset.tooltip",
        S::ChunkBuilder => pick(&[
            "options.prioritizeChunkUpdates.none.tooltip",
            "options.prioritizeChunkUpdates.byPlayer.tooltip",
            "options.prioritizeChunkUpdates.nearby.tooltip",
        ])?,
        S::TextureFiltering => pick(&[
            "options.textureFiltering.none.tooltip",
            "options.textureFiltering.rgss.tooltip",
            "options.textureFiltering.anisotropic.tooltip",
        ])?,
        S::Anisotropy => "options.maxAnisotropy.tooltip",
        S::CutoutLeaves => "options.cutoutLeaves.tooltip",
        S::ImprovedTransparency => "options.improvedTransparency.tooltip",
        S::WeatherRadius => "options.weatherRadius.tooltip",
        S::Vignette => "options.vignette.tooltip",
        S::ChunkFade => "options.chunkFade.tooltip",
        S::SprintWindow => "options.sprintWindow.tooltip",
        S::AllowCursorChanges => "options.allowCursorChanges.tooltip",
        S::ShowSubtitles => "options.showSubtitles.tooltip",
        S::DirectionalAudio => pick(&[
            "options.directionalAudio.off.tooltip",
            "options.directionalAudio.on.tooltip",
        ])?,
        S::MusicFrequency => "options.music_frequency.tooltip",
        S::MusicToast => pick(&[
            "options.musicToast.never.tooltip",
            "options.musicToast.pauseMenu.tooltip",
            "options.musicToast.pauseMenuAndToast.tooltip",
        ])?,
        S::HideMatchedNames => "options.hideMatchedNames.tooltip",
        S::OnlyShowSecureChat => "options.onlyShowSecureChat.tooltip",
        S::SaveChatDrafts => "options.chat.drafts.tooltip",
        S::RealmsNotifications => "options.realmsNotifications.tooltip",
        S::AllowServerListing => "options.allowServerListing.tooltip",
        S::JapaneseGlyphVariants => "options.japaneseGlyphVariants.tooltip",
        S::HighContrast => "options.accessibility.high_contrast.tooltip",
        S::MenuBlur => "options.accessibility.menu_background_blurriness.tooltip",
        S::NotificationTime => "options.notifications.display_time.tooltip",
        S::ScreenEffectScale => "options.screenEffectScale.tooltip",
        S::FovEffectScale => "options.fovEffectScale.tooltip",
        S::DarknessEffectScale => "options.darknessEffectScale.tooltip",
        S::DamageTilt => "options.damageTiltStrength.tooltip",
        S::GlintSpeed => "options.glintSpeed.tooltip",
        S::GlintStrength => "options.glintStrength.tooltip",
        S::HideLightningFlashes => "options.hideLightningFlashes.tooltip",
        S::MonochromeLogo => "options.darkMojangStudiosBackgroundColor.tooltip",
        S::HideSplashTexts => "options.hideSplashTexts.tooltip",
        S::NarratorHotkey => "options.accessibility.narrator_hotkey.tooltip",
        S::RotateWithMinecart => "options.rotateWithMinecart.tooltip",
        S::HighContrastBlockOutline => "options.accessibility.high_contrast_block_outline.tooltip",
        _ => return None,
    })
}

/// The explanation of a setting in the player's language.
pub fn text(setting: Setting, options: &GameOptions, lang: &Lang) -> Option<String> {
    let pattern = lang.get(key(setting, options)?)?;
    let mut out = String::with_capacity(pattern.len());
    compose(&mut out, pattern, &[]);
    Some(out)
}

/// How high the box around `lines` lines is.
fn height(lines: usize) -> f32 {
    if lines <= 1 {
        16.0
    } else {
        lines as f32 * 10.0 + 8.0
    }
}

/// The height of the cursor for a box beside `widget`: under it, or above it near the bottom.
fn beside(widget: Rect, lines: usize, screen: f32) -> f32 {
    let bottom = widget.y + widget.h;
    if bottom + height(lines) > screen - KEEP_FREE {
        widget.y - height(lines) + TO_CURSOR
    } else {
        bottom + TO_CURSOR
    }
}

/// The box of the widget the keyboard is on: from its left edge right under it, or right above
/// it where the box would leave the screen (`focus`, `language`).
pub fn draw_focused(ui: &mut Ui, text: &str, widget: Rect) {
    let lines = wrapped(ui, text).0;
    let y = under(widget, lines.len(), ui.size().1);
    draw_tooltip(ui, &lines, (widget.x - 9.0, y));
}

fn under(widget: Rect, lines: usize, screen: f32) -> f32 {
    let bottom = widget.y + widget.h;
    let top = if bottom + height(lines) > screen {
        widget.y - height(lines)
    } else {
        bottom
    };
    top + 16.0
}

/// Draws `text` beside the widget the mouse is on.
pub fn draw(ui: &mut Ui, text: &str, cursor: (f32, f32), widget: Rect) {
    let (lines, width) = wrapped(ui, text);
    let y = beside(widget, lines.len(), ui.size().1);
    let x = keep_inside(cursor.0.floor(), width, ui.size().0);
    draw_tooltip(ui, &lines, (x, y));
}

/// The lines of the box and how wide the widest is.
fn wrapped(ui: &mut Ui, text: &str) -> (Vec<Vec<FlatSpan>>, f32) {
    let span = FlatSpan {
        text: text.to_owned(),
        color: 0xffffff,
        bold: false,
        marks: 0,
        events: None,
    };
    let mut lines = wrap_spans(ui, &[span], LINE_W);
    let mut width = 0.0_f32;
    for last in lines.iter_mut().filter_map(|line| line.last_mut()) {
        last.text.truncate(last.text.trim_end().len());
        width = width.max(ui.text_width(&last.text, TEXT_SIZE, Weight::Regular));
    }
    (lines, width)
}

/// The cursor for a text `width` wide: here the edge of the box counts, not only its text, when it
/// goes to the other side of the mouse (`sounds`, end0r and end1r).
fn keep_inside(cursor: f32, width: f32, screen: f32) -> f32 {
    if cursor + 12.0 + width + 3.0 > screen {
        cursor - 24.0 - width
    } else {
        cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Top of the box against the row's top, both from the recorded frames; the drawn cursor is 16
    /// under the top of what [`draw_tooltip`] fills.
    #[test]
    fn the_box_is_where_the_real_client_puts_it() {
        for (row, lines, top) in [
            (62.0, 2, 80.0),
            (87.0, 2, 105.0),
            (162.0, 3, 122.0),
            (187.0, 5, 127.0),
            (187.0, 3, 147.0),
            (182.0, 2, 152.0),
            (157.0, 2, 175.0),
            (157.0, 5, 97.0),
            (107.0, 5, 125.0),
            (182.0, 1, 164.0),
            (157.0, 1, 175.0),
        ] {
            let at = beside(Rect::new(0.0, row, 150.0, 20.0), lines, 240.0);
            assert_eq!(at - 16.0, top, "row {row}, {lines} lines");
        }
    }

    /// `focus` tab 01, 09, 11 and 12, `language` 09.
    #[test]
    fn the_box_of_the_keyboard_hangs_on_its_widget() {
        for (row, lines, top) in [
            (62.0, 2, 82.0),
            (162.0, 3, 182.0),
            (182.0, 5, 124.0),
            (182.0, 3, 202.0),
            (181.0, 4, 133.0),
        ] {
            let at = under(Rect::new(58.0, row, 150.0, 20.0), lines, 240.0);
            assert_eq!(at - 16.0, top, "row {row}, {lines} lines");
        }
    }

    #[test]
    fn a_box_at_the_right_edge_goes_to_the_left() {
        assert_eq!(keep_inside(293.0, 122.0, 427.0), 147.0);
        assert_eq!(keep_inside(293.0, 111.0, 427.0), 293.0);
    }

    #[test]
    fn choices_explain_the_value_they_show() {
        let mut options = GameOptions::default();
        let lang: Lang = [
            ("options.musicToast.never.tooltip", "No toast"),
            ("options.musicToast.pauseMenu.tooltip", "In 100%% of menus"),
        ]
        .map(|(key, text)| (key.to_string(), text.to_string()))
        .into();
        let shown = |options: &GameOptions| text(Setting::MusicToast, options, &lang);
        assert_eq!(shown(&options).as_deref(), Some("No toast"));
        options.modern.set(Setting::MusicToast, 1.0);
        assert_eq!(shown(&options).as_deref(), Some("In 100% of menus"));
        assert_eq!(text(Setting::AttackIndicator, &options, &lang), None);
    }
}
