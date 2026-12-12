use std::time::{Duration, Instant};

use winit::event::WindowEvent;

const MENU_FPS: u32 = 30;
const MENU_MIN_FPS: u32 = 60;
const MENU_UNLIMITED_FPS: u32 = 120;
pub const BACKGROUND_FPS: u32 = 30;
const UNLIMITED_LOGIC_HZ: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InactivityFps {
    #[default]
    Unfocused,
    Minimized,
    Off,
}

impl InactivityFps {
    pub fn next(self) -> Self {
        match self {
            Self::Unfocused => Self::Minimized,
            Self::Minimized => Self::Off,
            Self::Off => Self::Unfocused,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "unfocused" => Some(Self::Unfocused),
            "minimized" => Some(Self::Minimized),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unfocused => "unfocused",
            Self::Minimized => "minimized",
            Self::Off => "off",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unfocused => "Unfocused",
            Self::Minimized => "Minimized",
            Self::Off => "OFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowState {
    pub unfocused: bool,
    pub hidden: bool,
}

const MINIMIZED_CHECK: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub struct WindowActivity {
    unfocused: bool,
    occluded: bool,
    zero_size: bool,
    minimized: bool,
    checked: Option<Instant>,
}

impl WindowActivity {
    pub fn event(&mut self, event: &WindowEvent) {
        match *event {
            WindowEvent::Focused(focused) => {
                self.unfocused = !focused;
                if focused {
                    self.minimized = false;
                    self.checked = None;
                }
            }
            WindowEvent::Occluded(occluded) => self.occluded = occluded,
            WindowEvent::Resized(size) => self.zero_size = size.width == 0 || size.height == 0,
            _ => {}
        }
    }

    pub fn minimized_check_due(&mut self, now: Instant) -> bool {
        if !self.unfocused {
            return false;
        }
        match self.checked {
            Some(at) if now.saturating_duration_since(at) < MINIMIZED_CHECK => false,
            _ => {
                self.checked = Some(now);
                true
            }
        }
    }

    pub fn set_minimized(&mut self, minimized: Option<bool>) {
        self.minimized = minimized.unwrap_or(false);
    }

    pub fn state(&self) -> WindowState {
        WindowState {
            unfocused: self.unfocused,
            hidden: self.occluded || self.zero_size || self.minimized,
        }
    }
}

const VANILLA_MINIMIZED_FPS: u32 = 10;
const VANILLA_AFK_FPS: u32 = 30;
const VANILLA_LONG_AFK_FPS: u32 = 10;
const VANILLA_AFK_AFTER: Duration = Duration::from_secs(60);
const VANILLA_LONG_AFK_AFTER: Duration = Duration::from_secs(600);

/// The cap of 1.21.11's "Reduce FPS when" option (Minecraft Wiki, Options):
/// a minimized window runs at 10 FPS; with AFK, 30 FPS after a minute without
/// input and 10 FPS after ten.
pub fn vanilla_inactivity_cap(afk_mode: bool, minimized: bool, idle: Duration) -> Option<u32> {
    if minimized {
        return Some(VANILLA_MINIMIZED_FPS);
    }
    if !afk_mode {
        return None;
    }
    if idle >= VANILLA_LONG_AFK_AFTER {
        Some(VANILLA_LONG_AFK_FPS)
    } else if idle >= VANILLA_AFK_AFTER {
        Some(VANILLA_AFK_FPS)
    } else {
        None
    }
}

/// The lower of two optional caps; `None` is unlimited.
pub fn lower_cap(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pacing {
    Foreground(Option<u32>),
    Background { frames: Option<u32>, logic: u32 },
}

pub fn pacing(limit: Option<u32>, setting: InactivityFps, window: WindowState) -> Pacing {
    let logic = limit.unwrap_or(UNLIMITED_LOGIC_HZ);
    match setting {
        InactivityFps::Off => Pacing::Foreground(limit),
        _ if window.hidden => Pacing::Background {
            frames: None,
            logic,
        },
        InactivityFps::Unfocused if window.unfocused && logic > BACKGROUND_FPS => {
            Pacing::Background {
                frames: Some(BACKGROUND_FPS),
                logic,
            }
        }
        _ => Pacing::Foreground(limit),
    }
}

pub fn next_wake(frame: Option<Instant>, logic: Option<Instant>) -> Option<Instant> {
    match (frame, logic) {
        (Some(frame), Some(logic)) => Some(frame.min(logic)),
        (frame, logic) => frame.or(logic),
    }
}

fn menu_limit(option: Option<u32>) -> u32 {
    option.map_or(MENU_UNLIMITED_FPS, |fps| fps.max(MENU_MIN_FPS))
}

pub fn effective_limit(option: Option<u32>, menu: bool, unfocused: bool) -> Option<u32> {
    match (menu, unfocused) {
        (false, _) => option,
        (true, true) => Some(MENU_FPS),
        (true, false) => Some(menu_limit(option)),
    }
}

#[derive(Debug, Default)]
pub struct FrameLimiter {
    next: Option<Instant>,
}

impl FrameLimiter {
    pub fn reset(&mut self) {
        self.next = None;
    }

    pub fn wait_until(&mut self, now: Instant, fps: Option<u32>) -> Option<Instant> {
        let Some(fps) = fps.filter(|f| *f > 0) else {
            self.next = None;
            return None;
        };
        let interval = Duration::from_secs(1) / fps;
        match self.next {
            Some(next) if now < next => Some(next),
            Some(next) if now.saturating_duration_since(next) < interval => {
                self.next = Some(next + interval);
                None
            }
            _ => {
                self.next = Some(now + interval);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_inactivity_caps_follow_the_wiki() {
        let minute = Duration::from_secs(60);
        assert_eq!(vanilla_inactivity_cap(false, false, minute * 30), None);
        assert_eq!(
            vanilla_inactivity_cap(false, true, Duration::ZERO),
            Some(10)
        );
        assert_eq!(vanilla_inactivity_cap(true, true, Duration::ZERO), Some(10));
        assert_eq!(
            vanilla_inactivity_cap(true, false, minute - Duration::from_millis(1)),
            None
        );
        assert_eq!(vanilla_inactivity_cap(true, false, minute), Some(30));
        assert_eq!(vanilla_inactivity_cap(true, false, minute * 10), Some(10));
        assert_eq!(lower_cap(Some(144), Some(30)), Some(30));
        assert_eq!(lower_cap(None, Some(30)), Some(30));
        assert_eq!(lower_cap(Some(60), None), Some(60));
        assert_eq!(lower_cap(None, None), None);
    }

    #[test]
    fn focused_menus_use_the_setting_with_a_floor_of_sixty_and_a_cap_of_120_when_unlimited() {
        assert_eq!(menu_limit(None), 120);
        assert_eq!(menu_limit(Some(10)), 60);
        assert_eq!(menu_limit(Some(30)), 60);
        assert_eq!(menu_limit(Some(90)), 90);
        assert_eq!(menu_limit(Some(240)), 240);
        assert_eq!(effective_limit(None, true, false), Some(120));
        assert_eq!(effective_limit(Some(10), true, false), Some(60));
        assert_eq!(effective_limit(Some(144), true, false), Some(144));
        assert_eq!(effective_limit(None, false, false), None);
        assert_eq!(effective_limit(Some(60), false, false), Some(60));
    }

    #[test]
    fn unfocused_menus_stay_at_thirty() {
        assert_eq!(effective_limit(None, true, true), Some(30));
        assert_eq!(effective_limit(Some(240), true, true), Some(30));
        assert_eq!(effective_limit(Some(240), false, true), Some(240));
    }

    const FOCUSED: WindowState = WindowState {
        unfocused: false,
        hidden: false,
    };
    const UNFOCUSED: WindowState = WindowState {
        unfocused: true,
        hidden: false,
    };
    const HIDDEN: WindowState = WindowState {
        unfocused: true,
        hidden: true,
    };

    #[test]
    fn focused_windows_keep_the_normal_limit() {
        for setting in [
            InactivityFps::Unfocused,
            InactivityFps::Minimized,
            InactivityFps::Off,
        ] {
            assert_eq!(pacing(None, setting, FOCUSED), Pacing::Foreground(None));
            assert_eq!(
                pacing(Some(120), setting, FOCUSED),
                Pacing::Foreground(Some(120))
            );
        }
    }

    #[test]
    fn unfocused_windows_draw_thirty_frames_but_keep_the_logic_rate() {
        assert_eq!(
            pacing(Some(120), InactivityFps::Unfocused, UNFOCUSED),
            Pacing::Background {
                frames: Some(30),
                logic: 120
            }
        );
        assert_eq!(
            pacing(None, InactivityFps::Unfocused, UNFOCUSED),
            Pacing::Background {
                frames: Some(30),
                logic: 1000
            }
        );
        assert_eq!(
            pacing(Some(30), InactivityFps::Unfocused, UNFOCUSED),
            Pacing::Foreground(Some(30))
        );
        assert_eq!(
            pacing(Some(10), InactivityFps::Unfocused, UNFOCUSED),
            Pacing::Foreground(Some(10))
        );
    }

    #[test]
    fn minimized_setting_ignores_focus_loss() {
        assert_eq!(
            pacing(Some(120), InactivityFps::Minimized, UNFOCUSED),
            Pacing::Foreground(Some(120))
        );
        assert_eq!(
            pacing(None, InactivityFps::Off, UNFOCUSED),
            Pacing::Foreground(None)
        );
    }

    #[test]
    fn hidden_windows_draw_nothing_unless_the_setting_is_off() {
        for setting in [InactivityFps::Unfocused, InactivityFps::Minimized] {
            assert_eq!(
                pacing(Some(60), setting, HIDDEN),
                Pacing::Background {
                    frames: None,
                    logic: 60
                }
            );
            assert_eq!(
                pacing(Some(10), setting, HIDDEN),
                Pacing::Background {
                    frames: None,
                    logic: 10
                }
            );
        }
        assert_eq!(
            pacing(Some(60), InactivityFps::Off, HIDDEN),
            Pacing::Foreground(Some(60))
        );
    }

    #[test]
    fn setting_cycles_and_round_trips() {
        let mut setting = InactivityFps::default();
        assert_eq!(setting, InactivityFps::Unfocused);
        for _ in 0..3 {
            assert_eq!(InactivityFps::parse(setting.as_str()), Some(setting));
            setting = setting.next();
        }
        assert_eq!(setting, InactivityFps::Unfocused);
        assert_eq!(InactivityFps::parse("afk"), None);
    }

    #[test]
    fn background_logic_runs_at_the_normal_rate_while_frames_are_capped() {
        let mut frames = FrameLimiter::default();
        let mut logic = FrameLimiter::default();
        let start = Instant::now();
        let (mut drawn, mut stepped) = (0, 0);
        let mut now = start;
        while now < start + Duration::from_secs(1) {
            let frame_wait = frames.wait_until(now, Some(BACKGROUND_FPS));
            let logic_wait = logic.wait_until(now, Some(120));
            drawn += u32::from(frame_wait.is_none());
            stepped += u32::from(logic_wait.is_none());
            if frame_wait.is_some() && logic_wait.is_some() {
                now = next_wake(frame_wait, logic_wait).unwrap_or(now);
            }
        }
        assert!((29..=31).contains(&drawn), "{drawn}");
        assert!((119..=121).contains(&stepped), "{stepped}");
    }

    #[test]
    fn next_wake_takes_the_earlier_deadline() {
        let now = Instant::now();
        let later = now + Duration::from_millis(5);
        assert_eq!(next_wake(Some(later), Some(now)), Some(now));
        assert_eq!(next_wake(None, Some(later)), Some(later));
        assert_eq!(next_wake(Some(now), None), Some(now));
        assert_eq!(next_wake(None, None), None);
    }

    #[test]
    fn reset_draws_the_next_frame_at_once() {
        let mut limiter = FrameLimiter::default();
        let now = Instant::now();
        assert_eq!(limiter.wait_until(now, Some(30)), None);
        assert!(limiter.wait_until(now, Some(30)).is_some());
        limiter.reset();
        assert_eq!(limiter.wait_until(now, Some(30)), None);
    }

    #[test]
    fn window_events_track_focus_and_visibility() {
        use winit::dpi::PhysicalSize;
        let mut activity = WindowActivity::default();
        assert_eq!(activity.state(), FOCUSED);
        activity.event(&WindowEvent::Focused(false));
        assert_eq!(activity.state(), UNFOCUSED);
        activity.event(&WindowEvent::Resized(PhysicalSize::new(0, 0)));
        assert_eq!(activity.state(), HIDDEN);
        activity.event(&WindowEvent::Resized(PhysicalSize::new(854, 480)));
        assert_eq!(activity.state(), UNFOCUSED);
        activity.event(&WindowEvent::Occluded(true));
        assert_eq!(activity.state(), HIDDEN);
        activity.event(&WindowEvent::Occluded(false));
        activity.set_minimized(Some(true));
        assert_eq!(activity.state(), HIDDEN);
        activity.event(&WindowEvent::Focused(true));
        assert_eq!(activity.state(), FOCUSED);
    }

    #[test]
    fn minimized_state_is_polled_only_while_unfocused_and_throttled() {
        let mut activity = WindowActivity::default();
        let now = Instant::now();
        assert!(!activity.minimized_check_due(now));
        activity.event(&WindowEvent::Focused(false));
        assert!(activity.minimized_check_due(now));
        assert!(!activity.minimized_check_due(now + Duration::from_millis(100)));
        assert!(activity.minimized_check_due(now + Duration::from_millis(250)));
        activity.set_minimized(None);
        assert_eq!(activity.state(), UNFOCUSED);
        activity.event(&WindowEvent::Focused(true));
        assert!(!activity.minimized_check_due(now + Duration::from_secs(1)));
    }

    #[test]
    fn unlimited_never_waits() {
        let mut limiter = FrameLimiter::default();
        let now = Instant::now();
        assert_eq!(limiter.wait_until(now, None), None);
        assert_eq!(limiter.wait_until(now, None), None);
        assert_eq!(limiter.wait_until(now, Some(0)), None);
    }

    #[test]
    fn limited_frames_are_spaced_by_the_interval() {
        let mut limiter = FrameLimiter::default();
        let start = Instant::now();
        let step = Duration::from_millis(100);
        assert_eq!(limiter.wait_until(start, Some(10)), None);
        assert_eq!(limiter.wait_until(start, Some(10)), Some(start + step));
        let late = start + step + Duration::from_millis(3);
        assert_eq!(limiter.wait_until(late, Some(10)), None);
        assert_eq!(limiter.wait_until(late, Some(10)), Some(start + step * 2));
        let stalled = start + step * 10;
        assert_eq!(limiter.wait_until(stalled, Some(10)), None);
        assert_eq!(limiter.wait_until(stalled, Some(10)), Some(stalled + step));
    }

    #[test]
    fn frame_count_over_a_second_matches_the_limit() {
        let mut limiter = FrameLimiter::default();
        let start = Instant::now();
        let mut drawn = 0;
        for ms in 0..1000u64 {
            if limiter
                .wait_until(start + Duration::from_millis(ms), Some(60))
                .is_none()
            {
                drawn += 1;
            }
        }
        assert!((59..=61).contains(&drawn), "{drawn}");
    }
}
