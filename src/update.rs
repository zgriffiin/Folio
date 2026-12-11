//! The update check: is there a newer release of Folio, and how to install it.
//!
//! Folio connects to the internet only here, and only when the user turned on "Check for
//! updates when Folio starts" in Settings. Everything that reaches the network, a file, or
//! another program goes through [`Updater`], so tests can fake it and see when it is used.

mod files;
mod github;
mod net;
mod processes;
#[cfg(test)]
mod tests;

use crate::fsutil::same_path;
pub use github::GitHub;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The only place a setup may be downloaded from: Folio's own releases.
const DOWNLOADS: &str = "https://github.com/zgriffiin/Folio/releases/download/";
/// The release pages; the tag is added at the end.
const RELEASE_PAGES: &str = "https://github.com/zgriffiin/Folio/releases/tag/";

/// The publisher's public key (`installer/release-key.pub`, as `minisign -G` writes it). Every
/// `SHA256SUMS.txt` must be signed with the matching secret key before Folio trusts a checksum.
const RELEASE_KEY: &str = include_str!("../installer/release-key.pub");

/// The largest setup that is downloaded or checked.
const MAX_SETUP: usize = 256 * 1024 * 1024;

/// A release newer than the running Folio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The new version, such as `1.1.0`.
    pub version: String,
    /// The release page: what changed, and the downloads.
    pub page: String,
    /// The setup that updates this copy of Folio. `None` for a copy from the zip, or when the
    /// release has no setup; the notice then links to the release page.
    pub setup: Option<Setup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    /// The file name, such as `Folio-setup-1.1.0.exe`.
    pub name: String,
    pub url: String,
    /// The release's `SHA256SUMS.txt`.
    pub sums_url: String,
    /// The publisher's signature of `SHA256SUMS.txt`, `SHA256SUMS.txt.minisig`.
    pub sig_url: String,
    /// Installed for all users (in Program Files), not only for this Windows account.
    pub all_users: bool,
}

/// A downloaded setup that matched its checksum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub path: PathBuf,
    /// The SHA-256 the file had when it was checked; it is checked again before it starts.
    pub sha256: [u8; 32],
}

/// How this copy of Folio was installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    /// Extracted from the zip: no setup can update it.
    Zip,
    /// By the setup, for all users.
    AllUsers,
    /// By the setup, for this Windows account only.
    ThisUser,
}

/// Everything the update check does outside Folio's own memory. Each method may block, so the
/// app calls them on threads of their own, never on the UI thread.
pub trait Updater: Send + Sync {
    /// Looks for a release newer than this build. `None` when there is none, or when the check
    /// failed: a failed check is not shown.
    fn check(&self) -> Option<Found>;
    /// True when another Folio window runs from the same `folio.exe` as this one: the setup
    /// would close it, and it may hold unsaved changes.
    fn other_windows(&self) -> bool;
    /// Downloads the setup into a new private folder and checks it against the release's
    /// `SHA256SUMS.txt`. Gives up when the download takes too long.
    fn download(&self, setup: &Setup) -> Result<Download, String>;
    /// Checks the downloaded file once more, then starts it. The setup updates Folio without
    /// questions and starts it again. It does not start a file that changed.
    fn install(&self, setup: &Setup, download: &Download) -> Result<(), String>;
    /// Deletes a downloaded setup that will not be used.
    fn discard(&self, path: &Path);
    /// Opens a web page in the browser.
    fn open_page(&self, url: &str);
}

/// An updater that never connects: the check finds nothing and nothing can be installed.
pub struct Offline;

impl Updater for Offline {
    fn check(&self) -> Option<Found> {
        None
    }

    fn other_windows(&self) -> bool {
        false
    }

    fn download(&self, _: &Setup) -> Result<Download, String> {
        Err("This copy of Folio cannot download updates.".into())
    }

    fn install(&self, _: &Setup, _: &Download) -> Result<(), String> {
        Err("This copy of Folio cannot install updates.".into())
    }

    fn discard(&self, _: &Path) {}

    fn open_page(&self, _: &str) {}
}

/// A version as `[major, minor, patch]`, and whether it has a pre-release part (`1.1.0-beta`).
/// A leading `v` is allowed. Anything else, build metadata (`+…`) included, is not a version.
fn parse_version(text: &str) -> Option<([u64; 3], bool)> {
    let text = text.strip_prefix('v').unwrap_or(text);
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    if pre.is_some_and(|pre| pre.is_empty() || !pre.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
    {
        return None;
    }
    let mut parts = core.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts
            .next()
            .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))?;
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some((numbers, pre.is_some()))
}

/// True when the release tagged `tag` is newer than the `current` version. Pre-releases are
/// never offered; a pre-release build is older than the release of the same number.
pub fn is_newer(tag: &str, current: &str) -> bool {
    let (Some((new, new_pre)), Some((now, now_pre))) = (parse_version(tag), parse_version(current)) else {
        return false;
    };
    !new_pre && (new > now || (new == now && now_pre))
}

/// A part of a download URL: letters, digits, `.`, `-` and `_`, and not `.` or `..`.
fn safe_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// True for `https://github.com/zgriffiin/Folio/releases/download/<tag>/<file>` and nothing
/// else: no other site, no query, no `..`.
pub fn is_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(DOWNLOADS) else {
        return false;
    };
    let mut parts = rest.split('/');
    let (Some(tag), Some(file), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    safe_part(tag) && safe_part(file)
}

/// Reads the answer of the GitHub "latest release" API. Returns the release when it is newer
/// than `current`, with the setup to update a copy installed as `install`.
pub fn newer_release(json: &str, current: &str, install: Install) -> Option<Found> {
    let release: Value = serde_json::from_str(json).ok()?;
    let tag = release.get("tag_name")?.as_str()?;
    if !safe_part(tag) || !is_newer(tag, current) {
        return None;
    }
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let asset_url = |name: &str| {
        let assets = release.get("assets")?.as_array()?;
        let asset = assets
            .iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(name))?;
        let url = asset.get("browser_download_url")?.as_str()?;
        is_download_url(url).then(|| url.to_owned())
    };
    // A release without a setup, checksums or their signature still gets a notice, with the
    // release page link: Folio never installs a setup that is not signed for.
    let setup = || {
        let name = format!("Folio-setup-{version}.exe");
        Some(Setup {
            url: asset_url(&name)?,
            sums_url: asset_url("SHA256SUMS.txt")?,
            sig_url: asset_url("SHA256SUMS.txt.minisig")?,
            name,
            all_users: install == Install::AllUsers,
        })
    };
    Some(Found {
        version: version.to_owned(),
        page: format!("{RELEASE_PAGES}{tag}"),
        setup: if install == Install::Zip { None } else { setup() },
    })
}

/// Checks that `signature` (the text of a `.minisig` file) is the publisher's signature of
/// `signed`, with the public key `key` (the text of a `.pub` file). Only the prehashed format
/// that `minisign -S` writes counts, not the legacy one.
pub fn verify_signature(key: &str, signed: &[u8], signature: &str) -> Result<(), String> {
    let valid = minisign_verify::PublicKey::decode(key)
        .and_then(|key| {
            let signature = minisign_verify::Signature::decode(signature)?;
            key.verify(signed, &signature, false)
        })
        .is_ok();
    if valid {
        Ok(())
    } else {
        Err("The update is not signed by Folio's publisher.".into())
    }
}

/// The SHA-256 that a `SHA256SUMS.txt` lists for `name`. Lines read `<hex>  <name>` (a `*`
/// before the name is allowed). `None` when the name is missing or listed with two hashes.
pub fn checksum_for(sums: &str, name: &str) -> Option<[u8; 32]> {
    let mut found = None;
    for line in sums.trim_start_matches('\u{feff}').lines() {
        let Some((hex, file)) = line.trim_end().split_once(' ') else {
            continue;
        };
        let file = file.trim_start();
        if file.strip_prefix('*').unwrap_or(file) != name {
            continue;
        }
        let hash = parse_sha256(hex)?;
        if found.is_some_and(|f| f != hash) {
            return None;
        }
        found = Some(hash);
    }
    found
}

/// 64 hexadecimal digits.
fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0; 32];
    for (byte, pair) in hash.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(hash)
}

/// Tells how this copy was installed, from its folder: the setup puts its uninstaller
/// (`unins000.exe`) next to `folio.exe`, and an all-users install goes in Program Files.
pub fn install_kind(exe_dir: &Path, has_uninstaller: bool, program_files: Option<&Path>) -> Install {
    if !has_uninstaller {
        return Install::Zip;
    }
    let in_program_files = program_files.is_some_and(|root| exe_dir.ancestors().any(|dir| same_path(dir, root)));
    if in_program_files {
        Install::AllUsers
    } else {
        Install::ThisUser
    }
}

/// The setup's command line: no questions (`/SILENT`), no restart of Windows, the same
/// install mode, and start Folio again when done (`/RESTARTFOLIO`, see `installer/folio.iss`).
pub fn setup_arguments(all_users: bool) -> &'static str {
    if all_users {
        "/SILENT /NORESTART /ALLUSERS /RESTARTFOLIO"
    } else {
        "/SILENT /NORESTART /CURRENTUSER /RESTARTFOLIO"
    }
}
