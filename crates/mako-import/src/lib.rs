mod apply;
mod crosshair;
mod dawn;
mod detect;
mod env;
mod hint;
mod hud;
mod icon;
mod keys;
mod lunar;
mod merge;
mod mods;
mod nbt;
mod options;
mod packs;
mod pe_icon;
mod plan;
mod reader;
mod report;
mod saved;
mod servers;
mod stamp;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod apply_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod live_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testutil;

pub use apply::{
    Applied, ApplyError, BACKUP_DIR, Backup, LiveApplied, MAX_BACKUPS, Player, Restored, apply,
    apply_live, list_backups, preview, preview_live, read_saved, undo, undo_live,
};
pub use detect::detect;
pub use env::Env;
pub use hint::{HINT_FILE, HintState, load_hint, mark_hint};
pub use icon::{IconSearch, cached_client_icon, client_icon};
pub use packs::{PackDirs, PackImport};
pub use plan::{Group, ImportPlan, ItemValue, PlanGroup, PlanItem};
pub use report::{
    Client, ImportReport, Install, ModChange, Reason, ServerImport, Support, Unmapped,
};
pub use saved::{SERVERS_FILE, SETTINGS_FILE, SavedFiles};

use options::KeyMode;
use report::{enable_all, note};

pub fn import(install: &Install) -> ImportReport {
    let mut report = ImportReport::new(install);
    if install.support == Support::NotSupportedYet {
        report
            .unmapped
            .push(note(install.client.name(), Reason::NotSupportedYet));
        return report;
    }
    match install.client {
        Client::Lunar => lunar::import(install, &mut report),
        Client::Dawn | Client::Feather => dawn::import(install, &mut report),
        Client::Vanilla | Client::Badlion | Client::Labymod => import_vanilla(install, &mut report),
    }
    report
}

fn import_vanilla(install: &Install, report: &mut ImportReport) {
    let mut scan = reader::Scan::default();
    let path = install.game_dir.join("options.txt");
    if let Some(text) = scan.text(&path, "options.txt") {
        let mapped = options::map_options(&options::parse_pairs(&text), KeyMode::NamesAndCodes);
        report.option_lines = mapped.lines;
        report.sounds = mapped.sounds;
        enable_all(&mut report.mod_changes, &mapped.enable);
        scan.unmapped.extend(mapped.unmapped);
    }
    report.servers = servers::read_first(&mut scan, &[(&install.game_dir, "servers.dat")]);
    packs::scan(
        &install.game_dir,
        packs::Reads::Both,
        &mut report.packs,
        &mut scan.unmapped,
    );
    if install.client != Client::Vanilla {
        scan.unmapped.push(note(
            &format!("{} mod settings", install.client.name()),
            Reason::NotSupportedYet,
        ));
    }
    report.unmapped.extend(scan.unmapped);
}
