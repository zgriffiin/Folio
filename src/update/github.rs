//! The real updater: Folio's releases on GitHub.

use super::{
    Download, Found, Install, MAX_SETUP, RELEASE_KEY, Setup, Updater, checksum_for, files, install_kind,
    is_download_url, net, newer_release, processes, setup_arguments, verify_signature,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LATEST: &str = "https://api.github.com/repos/zgriffiin/Folio/releases/latest";
/// Size limits for what is downloaded. The answer of the API is a few kilobytes and the setup
/// about 7 MB.
const MAX_ANSWER: usize = 1024 * 1024;
const MAX_SUMS: usize = 64 * 1024;
/// A signature is 200 bytes; one of minisign's post-quantum keys makes it about 10 KB.
const MAX_SIGNATURE: usize = 32 * 1024;
/// The most time the check, and the whole download of a setup, may take.
const CHECK_TIME: Duration = Duration::from_secs(60);
const DOWNLOAD_TIME: Duration = Duration::from_secs(5 * 60);

pub struct GitHub;

impl Updater for GitHub {
    fn check(&self) -> Option<Found> {
        // The setup of an earlier update is done by now (it started this Folio again).
        if let Some(base) = updates_folder() {
            files::remove_old_downloads(&base);
        }
        let answer = net::get(LATEST, MAX_ANSWER, Instant::now() + CHECK_TIME).ok()?;
        newer_release(
            std::str::from_utf8(&answer).ok()?,
            env!("CARGO_PKG_VERSION"),
            this_install(),
        )
    }

    fn other_windows(&self) -> bool {
        std::env::current_exe().is_ok_and(|exe| processes::other_copies_running(&exe, std::process::id()))
    }

    fn download(&self, setup: &Setup) -> Result<Download, String> {
        let named = setup.url.rsplit('/').next() == Some(setup.name.as_str());
        let from_releases = [&setup.url, &setup.sums_url, &setup.sig_url]
            .into_iter()
            .all(|url| is_download_url(url));
        if !named || !from_releases {
            return Err("The update is not from Folio's releases.".into());
        }
        let deadline = Instant::now() + DOWNLOAD_TIME;
        let sums = net::get(&setup.sums_url, MAX_SUMS, deadline)?;
        let signature = net::get(&setup.sig_url, MAX_SIGNATURE, deadline)?;
        // No checksum is read before the publisher's signature of the list is checked.
        verify_signature(RELEASE_KEY, &sums, &String::from_utf8_lossy(&signature))?;
        let expected = checksum_for(&String::from_utf8_lossy(&sums), &setup.name)
            .ok_or("The release does not list a checksum for the setup.")?;
        let bytes = net::get(&setup.url, MAX_SETUP, deadline)?;
        if net::sha256(&bytes)? != expected {
            return Err("The download is damaged. Try again later.".into());
        }
        let path = new_folder()?.join(&setup.name);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("Could not save the download. {e}"))?;
        file.write_all(&bytes)
            .map_err(|e| format!("Could not save the download. {e}"))?;
        Ok(Download { path, sha256: expected })
    }

    fn install(&self, setup: &Setup, download: &Download) -> Result<(), String> {
        files::start_if_unchanged(&download.path, &download.sha256, || {
            net::shell_open(&download.path.to_string_lossy(), Some(setup_arguments(setup.all_users)))
        })
    }

    fn discard(&self, path: &Path) {
        let path = path.to_path_buf();
        let _ = std::thread::Builder::new()
            .name("update-discard".into())
            .spawn(move || {
                let _ = std::fs::remove_file(&path);
                if let Some(folder) = path.parent() {
                    // Only an empty folder is removed.
                    let _ = std::fs::remove_dir(folder);
                }
            });
    }

    fn open_page(&self, url: &str) {
        let url = url.to_owned();
        let _ = std::thread::Builder::new().name("open-page".into()).spawn(move || {
            let _ = net::shell_open(&url, None);
        });
    }
}

/// How the running copy was installed.
fn this_install() -> Install {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    else {
        return Install::Zip;
    };
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    install_kind(&dir, dir.join("unins000.exe").is_file(), program_files.as_deref())
}

/// `%LOCALAPPDATA%\Folio\updates`, where downloaded setups are kept.
fn updates_folder() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Folio").join("updates"))
}

/// A new, empty folder in `%LOCALAPPDATA%\Folio\updates` that only this account can change.
/// Not in the temporary folder: on some machines other accounts can replace that folder, and
/// with it what the download's path leads to. Creating the folder fails when it is there
/// already, so a folder made by someone else is never used.
fn new_folder() -> Result<PathBuf, String> {
    let base = updates_folder().ok_or("Could not make a folder for the download. LOCALAPPDATA is not set.")?;
    std::fs::create_dir_all(&base).map_err(|e| format!("Could not make a folder for the download. {e}"))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut error = None;
    for attempt in 0..10 {
        let name = format!("Folio-update-{}-{nanos}-{attempt}", std::process::id());
        let path = base.join(name);
        match files::create_private_folder(&path) {
            Ok(()) => return Ok(path),
            Err(e) => error = Some(e),
        }
    }
    Err(format!(
        "Could not make a folder for the download. {}",
        error.map(|e| e.to_string()).unwrap_or_default()
    ))
}
