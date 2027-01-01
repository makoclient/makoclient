//! The whole window without a screen: messages on every page, the keyboard on long pages, small windows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::platform::Key;
use slint::{ComponentHandle, Rgb8Pixel};

use crate::intro_tests::{Show, different};
use crate::messages;
use crate::ui::{
    AccountState, ChangelogState, ConsentState, CrashState, DiscordState, DiscordStep, ImportState,
    LogState, Messages, Page, PlayState, QuickSetupState, ServersState, SettingsState, UpdateState,
};

const PAGES: [(Page, &str); 5] = [
    (Page::Play, "signed-in"),
    (Page::Mods, "list"),
    (Page::Packs, "list"),
    (Page::Servers, "list"),
    (Page::Settings, "servers"),
];

#[test]
fn an_error_shows_on_every_page() {
    let show = Show::open("signed-in");
    for (page, state) in PAGES {
        show.turn_to(page, state);
        let play = show.app.global::<PlayState>();
        play.set_notice("".into());
        let quiet = show.picture();
        play.set_notice("The game could not start.".into());
        play.set_notice_error(true);
        assert!(
            different(&quiet, &show.picture()) > 500,
            "the error does not show on {page:?}"
        );
    }
}

#[test]
fn a_short_message_shows_on_every_page_until_its_time_is_over() {
    let show = Show::open("signed-in");
    for (page, state) in PAGES {
        show.turn_to(page, state);
        let quiet = show.picture();
        messages::show(&show.app, "Game stopped.", messages::TIME);
        assert!(
            different(&quiet, &show.picture()) > 200,
            "the message does not show on {page:?}"
        );
        show.pass(4000);
        assert_eq!(different(&quiet, &show.picture()), 0, "{page:?}");
    }
}

#[test]
fn a_new_message_keeps_its_full_time() {
    let show = Show::open("signed-in");
    let toast = || show.app.global::<Messages>().get_toast().to_string();
    messages::show(&show.app, "First.", Duration::from_secs(3));
    show.pass(2000);
    messages::show(&show.app, "Second.", Duration::from_secs(3));
    show.pass(2000);
    assert_eq!(toast(), "Second.");
    show.pass(1500);
    assert_eq!(toast(), "");
}

/// Whether the ring around the focus is closed: at the top and at the bottom of what changes when it goes out there
/// is a full line. Where the edge of the page cuts a ring off, only its two sides are left. A neighbour may cover the
/// outermost line, so the next one counts too.
fn closed(ring: &[Rgb8Pixel], out: &[Rgb8Pixel], width: usize) -> bool {
    let lines: Vec<Vec<usize>> = ring
        .chunks(width)
        .zip(out.chunks(width))
        .map(|(ring, out)| (0..width).filter(|x| ring[*x] != out[*x]).collect())
        .filter(|line: &Vec<usize>| !line.is_empty())
        .collect();
    let full = |line: &Vec<usize>| 2 * line.len() > line[line.len() - 1] - line[0];
    lines.iter().take(2).any(full) && lines.iter().rev().take(2).any(full)
}

/// Goes through a page with Tab, up to its `last` stop. The ring goes out while another window is in front.
fn rings_stay_whole(page: Page, state: &str, last: usize) {
    const WIDTH: u32 = 1024;
    /// The logo, the four pages and the account in the top bar.
    const BAR: usize = 6;
    let show = Show::open("signed-in");
    show.resize(WIDTH, 600);
    show.turn_to(page, state);
    for stop in 1..=last {
        show.press(Key::Tab);
        if stop <= BAR {
            continue;
        }
        let ring = show.picture();
        show.activate(false);
        assert!(
            closed(&ring, &show.picture(), WIDTH as usize),
            "the ring is cut off at stop {stop}"
        );
        show.activate(true);
    }
}

#[test]
fn the_list_of_mods_scrolls_until_the_whole_ring_is_in_view() {
    rings_stay_whole(Page::Mods, "list", 14);
}

#[test]
fn the_list_of_packs_scrolls_until_the_whole_ring_is_in_view() {
    rings_stay_whole(Page::Packs, "list", 12);
}

#[test]
fn the_settings_scroll_until_the_whole_ring_is_in_view() {
    rings_stay_whole(Page::Settings, "appearance", 25);
}

/// The menu stands beside a card that can be lower than the menu itself.
#[test]
fn the_menu_of_the_settings_is_whole_beside_every_section() {
    const WIDTH: usize = 1180;
    let show = Show::open("signed-in");
    show.resize(1180, 780);
    // The rows "Import" and "Discord", with a little above and below.
    let rows = |state: &str| -> Vec<Rgb8Pixel> {
        show.turn_to(Page::Settings, state);
        let picture = show.picture();
        let lines = picture.chunks(WIDTH).skip(335).take(80);
        lines.flat_map(|line| line[30..230].to_vec()).collect()
    };
    let whole = rows("appearance");
    assert!(whole.iter().filter(|pixel| **pixel != whole[0]).count() > 500);
    for state in ["about", "privacy", "updates", "performance", "import"] {
        let now = rows(state);
        assert!(
            now.iter().filter(|pixel| **pixel != now[0]).count() > 500,
            "the menu is cut off beside {state}"
        );
    }
}

#[test]
fn a_long_drop_down_follows_the_arrow_keys() {
    let show = Show::open("signed-in");
    show.turn_to(Page::Settings, "servers");
    let servers: Vec<slint::SharedString> = (1..=12)
        .map(|number| format!("Server {number}").into())
        .collect();
    let settings = show.app.global::<SettingsState>();
    settings.set_start_labels(slint::ModelRc::new(slint::VecModel::from(servers)));
    settings.set_start_index(0);
    // The top bar, the menu and the sign beside "Start in" come first. Down opens the list.
    for _ in 0..15 {
        show.press(Key::Tab);
    }
    show.press(Key::DownArrow);
    let mut last = show.picture();
    for step in 1..12 {
        show.press(Key::DownArrow);
        let now = show.picture();
        assert!(
            different(&last, &now) > 200,
            "server {} is out of view",
            step + 1
        );
        last = now;
    }
}

/// What the automatic update hears (`updates::State::player_busy`).
#[test]
fn an_open_dialog_and_a_page_in_the_browser_are_told_to_the_updater() {
    let show = Show::open("signed-in");
    let told = Rc::new(RefCell::new(Vec::new()));
    show.app.global::<UpdateState>().on_player_busy_changed({
        let told = told.clone();
        move |busy| told.borrow_mut().push(busy)
    });
    let account = show.app.global::<AccountState>();
    let consent = show.app.global::<ConsentState>();
    let discord = show.app.global::<DiscordState>();
    for open in [true, false] {
        account.set_dialog_open(open);
        show.pass(100);
        assert_eq!(show.app.get_player_busy(), open);
    }
    for open in [true, false] {
        consent.set_open(open);
        show.pass(100);
    }
    for step in [DiscordStep::Browser, DiscordStep::Linked] {
        discord.set_step(step);
        show.pass(100);
    }
    assert_eq!(*told.borrow(), [true, false, true, false, true, false]);
}

#[test]
fn the_sign_in_code_can_be_copied() {
    let show = Show::open("sign-in-waiting");
    let code = show.app.global::<AccountState>().get_user_code();
    assert!(!code.is_empty());
    assert_eq!(show.copied(), None);
    // Close, then Copy code.
    show.press(Key::Tab);
    show.press(Key::Tab);
    show.press(Key::Return);
    assert_eq!(show.copied(), Some(code.to_string()));
}

#[test]
fn the_top_bar_moves_the_window_under_every_dialog() {
    let show = Show::open("signed-in");
    let presses = Rc::new(Cell::new(0));
    show.app.on_title_bar_pressed({
        let presses = presses.clone();
        move || presses.set(presses.get() + 1)
    });
    let app = &show.app;
    let press_bar = |dialog: &str| {
        show.picture();
        let before = presses.get();
        show.press_at(8.0, 36.0);
        assert_eq!(presses.get(), before + 1, "no move under {dialog}");
    };
    press_bar("nothing");

    let account = app.global::<AccountState>();
    account.set_menu_open(true);
    press_bar("the account menu");
    assert!(!account.get_menu_open());
    account.set_dialog_open(true);
    press_bar("the sign-in");
    assert!(account.get_dialog_open());
    account.set_dialog_open(false);

    macro_rules! dialog {
        ($state:ty, $set:ident, $get:ident) => {
            let state = app.global::<$state>();
            state.$set(true);
            press_bar(stringify!($state));
            assert!(state.$get(), "{} closed", stringify!($state));
            state.$set(false);
        };
    }
    dialog!(ChangelogState, set_open, get_open);
    dialog!(LogState, set_open, get_open);
    dialog!(CrashState, set_open, get_open);
    dialog!(ImportState, set_dialog_open, get_dialog_open);
    dialog!(QuickSetupState, set_dialog_open, get_dialog_open);
    dialog!(ConsentState, set_open, get_open);
    dialog!(PlayState, set_picker_open, get_picker_open);

    show.turn_to(Page::Servers, "list");
    dialog!(ServersState, set_form_open, get_form_open);
    dialog!(ServersState, set_remove_open, get_remove_open);
}

#[test]
fn a_maximised_window_has_no_resize_edges() {
    let show = Show::open("signed-in");
    assert_eq!(show.app.get_resize_edge(), 6.0);
    show.app.window().set_maximized(true);
    assert_eq!(show.app.get_resize_edge(), 0.0);
    show.app.window().set_maximized(false);
    assert_eq!(show.app.get_resize_edge(), 6.0);
}
