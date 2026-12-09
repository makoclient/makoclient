use std::collections::HashSet;
use std::io::{Cursor, Read};

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::ZipArchive;

use crate::catalog::{
    MAKO_API, MAX_PACKAGE_BYTES, PERMISSIONS, Project, Version, valid_game_version, valid_id,
    valid_version,
};

pub const MAX_UNPACKED_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 1000;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
/// The module of a `mako_mod` (contract v1, "Package").
pub const MOD_ENTRY: &str = "mod.wasm";

/// A Peakstone signing key: `id` is the catalog's `key_id`, `public_key` the minisign public key in base64 (`RW...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedKey {
    pub id: &'static str,
    pub public_key: &'static str,
}

/// Peakstone's public signing keys. The secret keys never leave the founder's server; rotate by adding `ps2` here and
/// signing new versions with it, and remove a key only when nothing in the catalog is signed with it any more.
pub const TRUSTED_KEYS: &[TrustedKey] = &[
    TrustedKey {
        id: "ps1",
        public_key: "RWT3rfvqmN/BrdyqsaVagIxdTkKZsAT8hmbRA6oNJdfSxWIrdz+obtQ/",
    },
    TrustedKey {
        id: "ps2",
        public_key: "RWTtXj3Sl0/bbrymyP7kV3xC4xE2qIxbRlmCA5PfKYIH4WEKTBEptcCT",
    },
];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PackageError {
    #[error("this version has no package file")]
    NoFile,
    #[error("the download is {got} bytes, the catalog says {want}")]
    Size { got: u64, want: u64 },
    #[error("the download's sha256 does not match the catalog")]
    Sha256,
    #[error("the package is signed with an unknown key {0:?}")]
    UnknownKey(String),
    #[error("the package signature is not valid")]
    Signature,
    #[error("the package is not a valid zip file")]
    Zip,
    #[error("the package breaks the limits: {0}")]
    Limits(&'static str),
    #[error("the package has no {0}")]
    Missing(String),
    #[error("manifest.json is not valid: {0}")]
    Manifest(String),
    #[error("manifest.json disagrees with the catalog on {0}")]
    Mismatch(&'static str),
    #[error("this launcher cannot run Mako mod API {0}")]
    MakoApi(u32),
    #[error("unknown permission {0:?}")]
    Permission(String),
    #[error("the package is larger than 25 MiB")]
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub content_type: String,
    pub mako_api: u32,
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// A package that passed every check. Only this can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub manifest: Manifest,
    pub(crate) bytes: Vec<u8>,
}

impl Verified {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn same_set(a: &[String], b: &[String]) -> bool {
    let a: HashSet<&String> = a.iter().collect();
    let b: HashSet<&String> = b.iter().collect();
    a == b
}

fn check_signature(
    bytes: &[u8],
    version: &Version,
    keys: &[TrustedKey],
) -> Result<(), PackageError> {
    let key_id = version.key_id.as_deref().unwrap_or_default();
    let key = keys
        .iter()
        .find(|k| k.id == key_id)
        .ok_or_else(|| PackageError::UnknownKey(key_id.to_owned()))?;
    let key = PublicKey::from_base64(key.public_key).map_err(|_| PackageError::Signature)?;
    let signature = Signature::decode(version.signature.as_deref().unwrap_or_default())
        .map_err(|_| PackageError::Signature)?;
    key.verify(bytes, &signature, false)
        .map_err(|_| PackageError::Signature)
}

fn read_manifest(bytes: &[u8], content_type: &str) -> Result<Manifest, PackageError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| PackageError::Zip)?;
    if zip.len() > MAX_ENTRIES {
        return Err(PackageError::Limits("more than 1,000 entries"));
    }
    let mut unpacked = 0u64;
    let mut names: HashSet<String> = HashSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|_| PackageError::Zip)?;
        if entry.enclosed_name().is_none() {
            return Err(PackageError::Limits("an absolute path or `..`"));
        }
        unpacked = unpacked.saturating_add(entry.size());
        names.insert(entry.name().map_err(|_| PackageError::Zip)?.into_owned());
    }
    if unpacked > MAX_UNPACKED_BYTES {
        return Err(PackageError::Limits("more than 50 MiB unpacked"));
    }
    for required in ["manifest.json", "icon.png"] {
        if !names.contains(required) {
            return Err(PackageError::Missing(required.to_owned()));
        }
    }
    let mut text = Vec::new();
    zip.by_name("manifest.json")
        .map_err(|_| PackageError::Zip)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|_| PackageError::Zip)?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(PackageError::Limits("manifest.json over 64 KiB"));
    }
    let manifest: Manifest =
        serde_json::from_slice(&text).map_err(|e| PackageError::Manifest(e.to_string()))?;
    if content_type == "mako_mod" {
        let entry = manifest
            .entry
            .clone()
            .ok_or_else(|| PackageError::Manifest("a mako_mod needs `entry`".to_owned()))?;
        if entry != MOD_ENTRY {
            return Err(PackageError::Manifest(format!(
                "`entry` must be {MOD_ENTRY}"
            )));
        }
        if !names.contains(MOD_ENTRY) {
            return Err(PackageError::Missing(MOD_ENTRY.to_owned()));
        }
    }
    Ok(manifest)
}

/// Checks a downloaded package against its catalog entry before anything is written: size, sha256, the minisign
/// signature of a trusted key, the zip limits, and that `manifest.json` agrees with the catalog.
pub fn verify_package(
    bytes: Vec<u8>,
    project: &Project,
    version: &Version,
    keys: &[TrustedKey],
) -> Result<Verified, PackageError> {
    let file = version.file.as_ref().ok_or(PackageError::NoFile)?;
    let got = bytes.len() as u64;
    if got != file.size {
        return Err(PackageError::Size {
            got,
            want: file.size,
        });
    }
    if hex(&Sha256::digest(&bytes)) != file.sha256 {
        return Err(PackageError::Sha256);
    }
    check_signature(&bytes, version, keys)?;
    if version.mako_api > MAKO_API {
        return Err(PackageError::MakoApi(version.mako_api));
    }
    if let Some(p) = version
        .permissions
        .iter()
        .find(|p| !PERMISSIONS.contains(&p.as_str()))
    {
        return Err(PackageError::Permission(p.clone()));
    }
    let manifest = read_manifest(&bytes, &version.content_type)?;
    if manifest.id != project.id {
        return Err(PackageError::Mismatch("id"));
    }
    if manifest.version != version.version {
        return Err(PackageError::Mismatch("version"));
    }
    if manifest.content_type != version.content_type
        || manifest.content_type != project.content_type
    {
        return Err(PackageError::Mismatch("content_type"));
    }
    if manifest.mako_api != version.mako_api {
        return Err(PackageError::Mismatch("mako_api"));
    }
    if !same_set(&manifest.game_versions, &version.game_versions) {
        return Err(PackageError::Mismatch("game_versions"));
    }
    if !same_set(&manifest.permissions, &version.permissions) {
        return Err(PackageError::Mismatch("permissions"));
    }
    Ok(Verified { manifest, bytes })
}

/// Checks a mod package the player added from their own disk (`.mpk`, not from the catalog): the same zip limits,
/// entry and permission rules as a catalog package, but no signature, since nobody but the player vouches for it.
pub fn verify_local(bytes: Vec<u8>) -> Result<Verified, PackageError> {
    if bytes.len() as u64 > MAX_PACKAGE_BYTES {
        return Err(PackageError::TooLarge);
    }
    let manifest = read_manifest(&bytes, "mako_mod")?;
    if manifest.content_type != "mako_mod" {
        return Err(PackageError::Manifest(
            "`content_type` must be mako_mod".to_owned(),
        ));
    }
    if !valid_id(&manifest.id) {
        return Err(PackageError::Manifest("`id` is not valid".to_owned()));
    }
    if !valid_version(&manifest.version) {
        return Err(PackageError::Manifest("`version` is not valid".to_owned()));
    }
    if manifest.game_versions.is_empty()
        || !manifest.game_versions.iter().all(|v| valid_game_version(v))
    {
        return Err(PackageError::Manifest(
            "`game_versions` is not valid".to_owned(),
        ));
    }
    if manifest.mako_api > MAKO_API {
        return Err(PackageError::MakoApi(manifest.mako_api));
    }
    if let Some(p) = manifest
        .permissions
        .iter()
        .find(|p| !PERMISSIONS.contains(&p.as_str()))
    {
        return Err(PackageError::Permission(p.clone()));
    }
    Ok(Verified { manifest, bytes })
}
