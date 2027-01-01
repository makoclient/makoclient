use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use mako_mods::{MAX_CONFIG_BYTES, ModConfig};
use serde::{Deserialize, Serialize};

use crate::merge::{merge_options, option_value, same_value};
use crate::packs::{self, CreatedPack};
use crate::plan::{Action, ImportPlan, build};
use crate::reader::MAX_FILE_BYTES;
use crate::report::{ImportReport, ServerImport};
use crate::saved::{SERVERS_FILE, SETTINGS_FILE, SavedFiles, merge_servers, merge_sound};
use crate::stamp::stamp;

pub const MAX_BACKUPS: usize = 5;
pub const BACKUP_DIR: &str = "import-backup";
const OPTIONS_FILE: &str = "options.txt";
const MODS_DIR: &str = "mods";
const MANIFEST: &str = "manifest.json";
const MANIFEST_VERSION: u32 = 1;
const MAX_ID_CHARS: usize = 48;
const MAX_BACKUP_FILES: usize = 8;
const MAX_BACKUP_PACKS: usize = packs::MAX_PACKS * 2;
const MAX_FILE_NAME_CHARS: usize = 64;
const STAMP_CHARS: usize = 16;
const MAX_SAVED_BYTES: u64 = mako_mods::MAX_SERVERS_FILE_BYTES;

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("Mako Client is running. Close it first.")]
    ClientRunning,
    #[error("the Mako settings folder must be an absolute path")]
    BadConfigDir,
    #[error("the backup name is not valid")]
    BadBackupId,
    #[error("the backup does not exist")]
    BackupMissing,
    #[error("the backup is damaged")]
    BadBackup,
    #[error("the backup belongs to another player")]
    OtherPlayer,
    #[error("{0} is too large")]
    TooLarge(String),
    #[error("the Mako mod settings cannot be read: {0}")]
    ModConfig(#[from] mako_mods::ConfigError),
    #[error("cannot read or write the Mako settings: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub uuid: Option<String>,
    pub name: String,
}

impl Player {
    pub fn file_name(&self) -> String {
        mako_mods::player_file(self.uuid.as_deref(), &self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Backup {
    pub id: String,
    pub source: String,
    pub label: String,
    pub profile: Option<String>,
    pub created: String,
    pub files: Vec<String>,
    pub items: Vec<String>,
}

impl Backup {
    pub fn matches_player_file(&self, file_name: &str) -> bool {
        self.files.iter().all(|file| {
            [OPTIONS_FILE, SETTINGS_FILE, SERVERS_FILE].contains(&file.as_str())
                || mod_file_name(file) == Some(file_name)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub backup: Option<Backup>,
    pub applied: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ManifestFile {
    path: String,
    existed: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    source: String,
    label: String,
    profile: Option<String>,
    created: String,
    created_ms: u64,
    files: Vec<ManifestFile>,
    items: Vec<String>,
    #[serde(default)]
    packs: Vec<CreatedPack>,
}

impl Manifest {
    fn view(&self, id: &str) -> Backup {
        Backup {
            id: id.to_string(),
            source: self.source.clone(),
            label: self.label.clone(),
            profile: self.profile.clone(),
            created: self.created.clone(),
            files: self.files.iter().map(|file| file.path.clone()).collect(),
            items: self.items.clone(),
        }
    }
}

struct Current {
    options_path: PathBuf,
    options: Option<Vec<u8>>,
    mods_relative: String,
    mods_path: PathBuf,
    mods: Option<Vec<u8>>,
    config: ModConfig,
    saved: SavedFiles,
}

impl Current {
    fn options_text(&self) -> String {
        self.options
            .as_deref()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default()
    }
}

struct Change {
    relative: String,
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

fn checked_dir(config_dir: &Path) -> Result<&Path, ApplyError> {
    if config_dir.is_absolute() {
        Ok(config_dir)
    } else {
        Err(ApplyError::BadConfigDir)
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ApplyError> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let label = || {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if !file.metadata()?.is_file() {
        return Err(ApplyError::Io(std::io::Error::other(format!(
            "{} is not a file",
            label()
        ))));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ApplyError::TooLarge(label()));
    }
    Ok(Some(bytes))
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(std::io::Error::other("the path has no file name"));
    };
    std::fs::create_dir_all(dir)?;
    let mut temp_name = name.to_os_string();
    temp_name.push(".import-tmp");
    let temp = dir.join(temp_name);
    let result = std::fs::File::create(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn load_current(config_dir: &Path, player: &Player) -> Result<Current, ApplyError> {
    let options_path = config_dir.join(OPTIONS_FILE);
    let options = read_limited(&options_path, MAX_FILE_BYTES)?;
    let file_name = player.file_name();
    let mods_path = config_dir.join(MODS_DIR).join(&file_name);
    let mods = read_limited(&mods_path, MAX_CONFIG_BYTES)?;
    let config = match &mods {
        Some(bytes) => ModConfig::from_json(&String::from_utf8_lossy(bytes))?,
        None => ModConfig::default(),
    };
    let saved = read_saved(config_dir)?;
    Ok(Current {
        options_path,
        options,
        mods_relative: format!("{MODS_DIR}/{file_name}"),
        mods_path,
        mods,
        config,
        saved,
    })
}

pub fn read_saved(config_dir: &Path) -> Result<SavedFiles, ApplyError> {
    let config_dir = checked_dir(config_dir)?;
    Ok(SavedFiles::from_bytes(
        read_limited(&config_dir.join(SETTINGS_FILE), MAX_SAVED_BYTES)?,
        read_limited(&config_dir.join(SERVERS_FILE), MAX_SAVED_BYTES)?,
    ))
}

pub fn preview(
    report: &ImportReport,
    config_dir: &Path,
    player: &Player,
) -> Result<ImportPlan, ApplyError> {
    let current = load_current(checked_dir(config_dir)?, player)?;
    Ok(build(
        report,
        &current.options_text(),
        &current.config,
        &current.saved,
    ))
}

pub fn apply(
    plan: &ImportPlan,
    config_dir: &Path,
    player: &Player,
    client_running: bool,
) -> Result<Applied, ApplyError> {
    apply_at(plan, config_dir, player, client_running, SystemTime::now())
}

struct Pending {
    applied: Vec<String>,
    updates: Vec<(String, String)>,
    config: ModConfig,
    sounds: Vec<(String, f32)>,
    servers: Vec<ServerImport>,
    packs: Vec<PackCopy>,
}

struct PackCopy {
    id: String,
    from: PathBuf,
    created: CreatedPack,
}

fn copy_packs(pending: &mut Pending) {
    let mut copied: Vec<String> = Vec::new();
    for pack in &pending.packs {
        if packs::copy(&pack.from, &pack.created.path).is_ok() {
            copied.push(pack.id.clone());
        }
    }
    let failed: Vec<&String> = pending
        .packs
        .iter()
        .map(|pack| &pack.id)
        .filter(|id| !copied.contains(id))
        .collect();
    pending.applied.retain(|id| !failed.contains(&id));
}

fn created_packs(pending: &Pending) -> Vec<CreatedPack> {
    pending
        .packs
        .iter()
        .map(|pack| pack.created.clone())
        .collect()
}

fn pending_changes(
    plan: &ImportPlan,
    options: &str,
    current: &ModConfig,
    saved: &SavedFiles,
) -> Pending {
    let mut pending = Pending {
        applied: Vec::new(),
        updates: Vec::new(),
        config: current.clone(),
        sounds: Vec::new(),
        servers: Vec::new(),
        packs: Vec::new(),
    };
    for item in plan.pending() {
        let changed = match &item.action {
            Action::Option { key, value } => {
                let differs = option_value(options, key).is_none_or(|old| !same_value(old, value));
                let fresh = differs && !pending.updates.iter().any(|(name, _)| name == key);
                if fresh {
                    pending.updates.push((key.clone(), value.clone()));
                }
                fresh
            }
            Action::Sound { category, volume } => {
                let fresh = saved.volume(category) != *volume
                    && !pending.sounds.iter().any(|(name, _)| name == category);
                if fresh {
                    pending.sounds.push((category.clone(), *volume));
                }
                fresh
            }
            Action::Server(server) => {
                let fresh = !saved.knows_server(&server.address)
                    && !pending
                        .servers
                        .iter()
                        .any(|known| known.address.eq_ignore_ascii_case(&server.address));
                if fresh {
                    pending.servers.push(server.clone());
                }
                fresh
            }
            Action::Pack { from, to } => {
                let before = pending.packs.len();
                if let Some(size) = packs::size_of(from) {
                    for path in to {
                        let taken = path.exists()
                            || pending.packs.iter().any(|pack| pack.created.path == *path);
                        if !taken {
                            pending.packs.push(PackCopy {
                                id: item.id.clone(),
                                from: from.clone(),
                                created: CreatedPack {
                                    path: path.clone(),
                                    size,
                                },
                            });
                        }
                    }
                }
                pending.packs.len() > before
            }
            action => {
                let before = pending.config.clone();
                action.apply(&mut pending.config);
                pending.config != before
            }
        };
        if changed {
            pending.applied.push(item.id.clone());
        }
    }
    pending
}

fn saved_changes(
    config_dir: &Path,
    saved: &SavedFiles,
    pending: &Pending,
    settings_before: Option<Vec<u8>>,
    changes: &mut Vec<Change>,
) {
    if !pending.sounds.is_empty() {
        changes.push(Change {
            relative: SETTINGS_FILE.to_string(),
            path: config_dir.join(SETTINGS_FILE),
            after: merge_sound(saved.settings.as_deref(), &pending.sounds),
            before: settings_before,
        });
    }
    if !pending.servers.is_empty() {
        changes.push(Change {
            relative: SERVERS_FILE.to_string(),
            path: config_dir.join(SERVERS_FILE),
            before: saved.server_list.clone(),
            after: merge_servers(saved.server_list.as_deref(), &pending.servers),
        });
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveApplied {
    pub applied: Applied,
    pub options: Option<String>,
    pub config: Option<ModConfig>,
    pub sound: Vec<(String, f32)>,
    pub servers_changed: bool,
}

pub fn preview_live(
    report: &ImportReport,
    options: &str,
    config: &ModConfig,
    saved: &SavedFiles,
) -> ImportPlan {
    build(report, options, config, saved)
}

pub fn apply_live(
    plan: &ImportPlan,
    config_dir: &Path,
    player: &Player,
    options: &str,
    config: &ModConfig,
    saved: &SavedFiles,
) -> Result<LiveApplied, ApplyError> {
    apply_live_at(
        plan,
        config_dir,
        player,
        options,
        config,
        saved,
        SystemTime::now(),
    )
}

pub(crate) fn apply_live_at(
    plan: &ImportPlan,
    config_dir: &Path,
    player: &Player,
    options: &str,
    config: &ModConfig,
    saved: &SavedFiles,
    now: SystemTime,
) -> Result<LiveApplied, ApplyError> {
    let config_dir = checked_dir(config_dir)?;
    let mut pending = pending_changes(plan, options, config, saved);
    let options_path = config_dir.join(OPTIONS_FILE);
    let file_name = player.file_name();
    let mods_path = config_dir.join(MODS_DIR).join(&file_name);
    let mut changes = Vec::new();
    let mut new_options = None;
    if !pending.updates.is_empty() {
        let after = merge_options(options, &pending.updates);
        changes.push(Change {
            relative: OPTIONS_FILE.to_string(),
            before: options_path.is_file().then(|| options.as_bytes().to_vec()),
            path: options_path,
            after: after.clone().into_bytes(),
        });
        new_options = Some(after);
    }
    let mut changed_config = None;
    if pending.config != *config {
        changes.push(Change {
            relative: format!("{MODS_DIR}/{file_name}"),
            before: mods_path.is_file().then(|| config.to_json().into_bytes()),
            path: mods_path,
            after: pending.config.to_json().into_bytes(),
        });
        changed_config = Some(pending.config.clone());
    }
    let live_sound: Vec<(String, f32)> = saved
        .sound
        .iter()
        .map(|(name, volume)| (name.clone(), *volume))
        .collect();
    let settings_before = Some(merge_sound(saved.settings.as_deref(), &live_sound));
    saved_changes(config_dir, saved, &pending, settings_before, &mut changes);
    if changes.is_empty() && pending.packs.is_empty() {
        return Ok(LiveApplied {
            applied: Applied {
                backup: None,
                applied: Vec::new(),
            },
            options: None,
            config: None,
            sound: Vec::new(),
            servers_changed: false,
        });
    }
    let mut backup = create_backup(config_dir, plan, &changes, &pending, now)?;
    copy_packs(&mut pending);
    backup.items.clone_from(&pending.applied);
    let servers_changed = !pending.servers.is_empty();
    for change in &changes {
        if change.relative == SERVERS_FILE {
            write_atomic(&change.path, &change.after)?;
        }
    }
    rotate(config_dir)?;
    Ok(LiveApplied {
        applied: Applied {
            backup: Some(backup),
            applied: pending.applied,
        },
        options: new_options,
        config: changed_config,
        sound: pending.sounds,
        servers_changed,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Restored {
    pub backup: Backup,
    pub options: String,
    pub config: ModConfig,
    pub sound: Option<BTreeMap<String, f32>>,
    pub servers_changed: bool,
}

pub fn undo_live(
    config_dir: &Path,
    backup_id: &str,
    player: &Player,
) -> Result<Restored, ApplyError> {
    let backup = undo_at(config_dir, backup_id, false, Some(player))?;
    let current = load_current(checked_dir(config_dir)?, player)?;
    let touched = |name: &str| backup.files.iter().any(|file| file == name);
    Ok(Restored {
        sound: touched(SETTINGS_FILE).then(|| current.saved.sound.clone()),
        servers_changed: touched(SERVERS_FILE),
        backup,
        options: current.options_text(),
        config: current.config,
    })
}

pub(crate) fn apply_at(
    plan: &ImportPlan,
    config_dir: &Path,
    player: &Player,
    client_running: bool,
    now: SystemTime,
) -> Result<Applied, ApplyError> {
    if client_running {
        return Err(ApplyError::ClientRunning);
    }
    let config_dir = checked_dir(config_dir)?;
    let current = load_current(config_dir, player)?;
    let options = current.options_text();
    let mut pending = pending_changes(plan, &options, &current.config, &current.saved);
    let mut changes = Vec::new();
    if !pending.updates.is_empty() {
        changes.push(Change {
            relative: OPTIONS_FILE.to_string(),
            path: current.options_path.clone(),
            before: current.options.clone(),
            after: merge_options(&options, &pending.updates).into_bytes(),
        });
    }
    if pending.config != current.config {
        changes.push(Change {
            relative: current.mods_relative.clone(),
            path: current.mods_path.clone(),
            before: current.mods.clone(),
            after: pending.config.to_json().into_bytes(),
        });
    }
    saved_changes(
        config_dir,
        &current.saved,
        &pending,
        current.saved.settings.clone(),
        &mut changes,
    );
    changes.retain(|change| change.before.as_deref() != Some(change.after.as_slice()));
    if changes.is_empty() && pending.packs.is_empty() {
        return Ok(Applied {
            backup: None,
            applied: Vec::new(),
        });
    }
    let mut backup = create_backup(config_dir, plan, &changes, &pending, now)?;
    for change in &changes {
        write_atomic(&change.path, &change.after)?;
    }
    copy_packs(&mut pending);
    backup.items.clone_from(&pending.applied);
    rotate(config_dir)?;
    Ok(Applied {
        backup: Some(backup),
        applied: pending.applied,
    })
}

fn backup_root(config_dir: &Path) -> PathBuf {
    config_dir.join(BACKUP_DIR)
}

pub(crate) fn valid_backup_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < STAMP_CHARS + 2 || bytes.len() > MAX_ID_CHARS {
        return false;
    }
    let (stamp, rest) = bytes.split_at(STAMP_CHARS);
    let stamp_ok = stamp.iter().enumerate().all(|(index, byte)| match index {
        8 => *byte == b'T',
        15 => *byte == b'Z',
        _ => byte.is_ascii_digit(),
    });
    stamp_ok
        && rest[0] == b'-'
        && rest[1].is_ascii_lowercase()
        && !rest.ends_with(b"-")
        && rest[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME_CHARS
        && !name.starts_with('.')
        && !name.contains("..")
        && name.ends_with(".json")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn target_path(config_dir: &Path, relative: &str) -> Option<PathBuf> {
    if [OPTIONS_FILE, SETTINGS_FILE, SERVERS_FILE].contains(&relative) {
        return Some(config_dir.join(relative));
    }
    let name = mod_file_name(relative)?;
    valid_file_name(name).then(|| config_dir.join(MODS_DIR).join(name))
}

fn mod_file_name(relative: &str) -> Option<&str> {
    relative.strip_prefix(MODS_DIR)?.strip_prefix('/')
}

fn saved_name(index: usize) -> String {
    format!("{index}.bak")
}

fn create_backup(
    config_dir: &Path,
    plan: &ImportPlan,
    changes: &[Change],
    pending: &Pending,
    now: SystemTime,
) -> Result<Backup, ApplyError> {
    let root = backup_root(config_dir);
    std::fs::create_dir_all(&root)?;
    let time = stamp(now);
    let base = format!("{}-{}", time.compact, plan.source.id());
    let mut created = None;
    for attempt in 1..100 {
        let id = if attempt == 1 {
            base.clone()
        } else {
            format!("{base}-{attempt}")
        };
        match std::fs::create_dir(root.join(&id)) {
            Ok(()) => {
                created = Some(id);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let id = created.ok_or_else(|| std::io::Error::other("too many backups at the same time"))?;
    let dir = root.join(&id);
    for (index, change) in changes.iter().enumerate() {
        if let Some(bytes) = &change.before {
            write_atomic(&dir.join(saved_name(index)), bytes)?;
        }
    }
    let manifest = Manifest {
        version: MANIFEST_VERSION,
        source: plan.source.id().to_string(),
        label: plan.label.to_string(),
        profile: plan.profile.clone(),
        created: time.iso,
        created_ms: time.millis,
        files: changes
            .iter()
            .map(|change| ManifestFile {
                path: change.relative.clone(),
                existed: change.before.is_some(),
            })
            .collect(),
        items: pending.applied.clone(),
        packs: created_packs(pending),
    };
    let text = serde_json::to_string_pretty(&manifest)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    write_atomic(&dir.join(MANIFEST), text.as_bytes())?;
    Ok(manifest.view(&id))
}

fn read_manifest(dir: &Path) -> Result<Manifest, ApplyError> {
    let bytes =
        read_limited(&dir.join(MANIFEST), MAX_FILE_BYTES)?.ok_or(ApplyError::BackupMissing)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| ApplyError::BadBackup)?;
    if manifest.version != MANIFEST_VERSION
        || manifest.files.len() > MAX_BACKUP_FILES
        || manifest.packs.len() > MAX_BACKUP_PACKS
    {
        return Err(ApplyError::BadBackup);
    }
    Ok(manifest)
}

fn all_backups(config_dir: &Path) -> Result<Vec<(u64, String, Manifest)>, ApplyError> {
    let entries = match std::fs::read_dir(backup_root(config_dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !valid_backup_id(&id) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if let Ok(manifest) = read_manifest(&entry.path()) {
            found.push((manifest.created_ms, id, manifest));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    Ok(found)
}

pub fn list_backups(config_dir: &Path) -> Result<Vec<Backup>, ApplyError> {
    let config_dir = checked_dir(config_dir)?;
    Ok(all_backups(config_dir)?
        .iter()
        .map(|(_, id, manifest)| manifest.view(id))
        .collect())
}

fn rotate(config_dir: &Path) -> Result<(), ApplyError> {
    let root = backup_root(config_dir);
    for (_, id, _) in all_backups(config_dir)?.iter().skip(MAX_BACKUPS) {
        std::fs::remove_dir_all(root.join(id))?;
    }
    Ok(())
}

pub fn undo(
    config_dir: &Path,
    backup_id: &str,
    client_running: bool,
) -> Result<Backup, ApplyError> {
    undo_at(config_dir, backup_id, client_running, None)
}

fn undo_at(
    config_dir: &Path,
    backup_id: &str,
    client_running: bool,
    player: Option<&Player>,
) -> Result<Backup, ApplyError> {
    if !valid_backup_id(backup_id) {
        return Err(ApplyError::BadBackupId);
    }
    if client_running {
        return Err(ApplyError::ClientRunning);
    }
    let config_dir = checked_dir(config_dir)?;
    let dir = backup_root(config_dir).join(backup_id);
    if !dir.is_dir() {
        return Err(ApplyError::BackupMissing);
    }
    let manifest = read_manifest(&dir)?;
    let backup = manifest.view(backup_id);
    if player.is_some_and(|player| !backup.matches_player_file(&player.file_name())) {
        return Err(ApplyError::OtherPlayer);
    }
    let mut restore = Vec::with_capacity(manifest.files.len());
    for (index, file) in manifest.files.iter().enumerate() {
        let target = target_path(config_dir, &file.path).ok_or(ApplyError::BadBackup)?;
        let bytes = if file.existed {
            let saved = read_limited(&dir.join(saved_name(index)), MAX_SAVED_BYTES)?
                .ok_or(ApplyError::BadBackup)?;
            Some(saved)
        } else {
            None
        };
        restore.push((target, bytes));
    }
    for (target, bytes) in &restore {
        match bytes {
            Some(bytes) => write_atomic(target, bytes)?,
            None => match std::fs::remove_file(target) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            },
        }
    }
    manifest.packs.iter().for_each(packs::remove_created);
    std::fs::remove_dir_all(&dir)?;
    Ok(backup)
}
