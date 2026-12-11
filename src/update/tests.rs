use super::*;

#[test]
fn compares_versions() {
    // (tag of the latest release, running version, offered as an update)
    let cases = [
        ("1.0.1", "1.0.0", true),
        ("1.0.0", "1.0.1", false),
        ("1.0.0", "1.0.0", false),
        ("1.10.0", "1.9.0", true),
        ("1.9.0", "1.10.0", false),
        ("2.0.0", "1.99.99", true),
        ("v1.0.1", "1.0.0", true),
        ("v1.0.0", "1.0.0", false),
        // Pre-releases are never offered, but a pre-release build updates to its release.
        ("v2.0.0-beta.1", "1.0.0", false),
        ("1.1.0-rc1", "1.0.0", false),
        ("1.1.0", "1.1.0-dev", true),
        ("1.1.0-rc.2", "1.1.0-rc.1", false),
        // Tags that are not versions.
        ("", "1.0.0", false),
        ("v", "1.0.0", false),
        ("latest", "1.0.0", false),
        ("1.1", "1.0.0", false),
        ("1.1.0.1", "1.0.0", false),
        ("1.x.0", "1.0.0", false),
        ("V1.1.0", "1.0.0", false),
        ("vv1.1.0", "1.0.0", false),
        (" 1.1.0", "1.0.0", false),
        ("1.1.0-", "1.0.0", false),
        ("1.1.0+build.5", "1.0.0", false),
        ("1.1.0-beta/../x", "1.0.0", false),
        ("1..0", "1.0.0", false),
        ("-1.0.0", "1.0.0", false),
        ("99999999999999999999999.0.0", "1.0.0", false),
        ("1.1.0", "not a version", false),
    ];
    for (tag, current, newer) in cases {
        assert_eq!(is_newer(tag, current), newer, "{tag:?} against {current:?}");
    }
}

#[test]
fn accepts_only_downloads_from_folios_releases() {
    let cases = [
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio-setup-1.1.0.exe",
            true,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/SHA256SUMS.txt",
            true,
        ),
        (
            "http://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio-setup-1.1.0.exe",
            false,
        ),
        (
            "https://github.com/someone/Folio/releases/download/v1.1.0/Folio-setup-1.1.0.exe",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/../../x/Folio-setup.exe",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/../Folio-setup.exe",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio-setup.exe?x=1",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio%2Fsetup.exe",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/sub/Folio-setup.exe",
            false,
        ),
        ("https://github.com/zgriffiin/Folio/releases/download/v1.1.0/", false),
        (
            "https://github.com/zgriffiin/Folio/releases/download//Folio-setup.exe",
            false,
        ),
        (
            "https://github.com.evil.example/zgriffiin/Folio/releases/download/v1/a.exe",
            false,
        ),
        (
            "https://evil.example/https://github.com/zgriffiin/Folio/releases/download/v1/a.exe",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/a.exe#x",
            false,
        ),
        (
            "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/a\\b.exe",
            false,
        ),
        ("", false),
    ];
    for (url, allowed) in cases {
        assert_eq!(is_download_url(url), allowed, "{url}");
    }
}

/// A trimmed answer of the GitHub "latest release" API for `tag`, with `assets` as
/// `(name, browser_download_url)`.
fn release_json(tag: &str, assets: &[(&str, &str)]) -> String {
    let assets: Vec<Value> = assets
        .iter()
        .map(|(name, url)| serde_json::json!({ "name": name, "browser_download_url": url, "size": 7 }))
        .collect();
    serde_json::json!({ "tag_name": tag, "html_url": "https://example.com/", "assets": assets }).to_string()
}

const SETUP_URL: &str = "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio-setup-1.1.0.exe";
const SUMS_URL: &str = "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/SHA256SUMS.txt";
const PAGE: &str = "https://github.com/zgriffiin/Folio/releases/tag/v1.1.0";

#[test]
fn reads_the_latest_release() {
    let full = release_json(
        "v1.1.0",
        &[
            (
                "Folio-1.1.0-windows-x64.zip",
                "https://github.com/zgriffiin/Folio/releases/download/v1.1.0/Folio-1.1.0-windows-x64.zip",
            ),
            ("Folio-setup-1.1.0.exe", SETUP_URL),
            ("SHA256SUMS.txt", SUMS_URL),
        ],
    );
    let setup = |all_users| Setup {
        name: "Folio-setup-1.1.0.exe".into(),
        url: SETUP_URL.into(),
        sums_url: SUMS_URL.into(),
        all_users,
    };
    let found = |setup| {
        Some(Found {
            version: "1.1.0".into(),
            page: PAGE.into(),
            setup,
        })
    };
    let evil = release_json(
        "v1.1.0",
        &[
            ("Folio-setup-1.1.0.exe", "https://evil.example/Folio-setup-1.1.0.exe"),
            ("SHA256SUMS.txt", SUMS_URL),
        ],
    );
    let no_sums = release_json("v1.1.0", &[("Folio-setup-1.1.0.exe", SETUP_URL)]);
    let cases = [
        (full.as_str(), "1.0.0", Install::AllUsers, found(Some(setup(true)))),
        (&full, "1.0.0", Install::ThisUser, found(Some(setup(false)))),
        (&full, "1.0.0", Install::Zip, found(None)),
        (&full, "1.1.0", Install::AllUsers, None),
        (&full, "1.2.0", Install::AllUsers, None),
        // A setup from anywhere else, or without checksums, is never offered; the page is.
        (&evil, "1.0.0", Install::AllUsers, found(None)),
        (&no_sums, "1.0.0", Install::ThisUser, found(None)),
        (&release_json("1.1.0/../x", &[]), "1.0.0", Install::Zip, None),
        (r#"{"tag_name": 110}"#, "1.0.0", Install::Zip, None),
        (r#"{"message": "API rate limit exceeded"}"#, "1.0.0", Install::Zip, None),
        ("<html>proxy login</html>", "1.0.0", Install::Zip, None),
        ("", "1.0.0", Install::Zip, None),
    ];
    for (json, current, install, expected) in cases {
        assert_eq!(
            newer_release(json, current, install),
            expected,
            "{json} at {current} ({install:?})"
        );
    }
}

#[test]
fn reads_checksums() {
    const A: &str = "9a98fd47bdf295a16d75e525f429df3994f34d58e08e95fa5e4671682d890fb3";
    const B: &str = "e971bab3ead644fcc5422e8f4403e3eaf274f0c155a406cc4ae884c03bdaae9b";
    let mut a = [0u8; 32];
    for (i, byte) in a.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&A[i * 2..i * 2 + 2], 16).unwrap();
    }
    let name = "Folio-setup-1.0.0.exe";
    let cases = [
        // The file every release publishes.
        (format!("{A}  {name}\n{B}  Folio-1.0.0-windows-x64.zip\n"), Some(a)),
        (format!("{B}  Folio-1.0.0-windows-x64.zip\r\n{A}  {name}\r\n"), Some(a)),
        (format!("{}  {name}", A.to_uppercase()), Some(a)),
        (format!("\u{feff}{A} *{name}"), Some(a)),
        (format!("{A}  {name}\n{A}  {name}\n"), Some(a)),
        // Missing, ambiguous, or not a SHA-256.
        (format!("{B}  Folio-1.0.0-windows-x64.zip\n"), None),
        (format!("{A}  {name}\n{B}  {name}\n"), None),
        (format!("{A}  {name}.bak\n"), None),
        (format!("{A}  x/{name}\n"), None),
        (format!("{}  {name}\n", &A[..63]), None),
        (format!("{A}0  {name}\n"), None),
        (format!("{}g  {name}\n", &A[..63]), None),
        (format!("{A}{name}\n"), None),
        (String::new(), None),
    ];
    for (sums, expected) in cases {
        assert_eq!(checksum_for(&sums, name), expected, "{sums:?}");
    }
}

#[test]
fn tells_how_folio_was_installed() {
    let program_files = Path::new(r"C:\Program Files");
    let cases = [
        (r"C:\Program Files\Folio", true, Some(program_files), Install::AllUsers),
        (r"c:\program files\Folio", true, Some(program_files), Install::AllUsers),
        (
            r"C:\Users\me\AppData\Local\Programs\Folio",
            true,
            Some(program_files),
            Install::ThisUser,
        ),
        (
            r"C:\Program Files Extra\Folio",
            true,
            Some(program_files),
            Install::ThisUser,
        ),
        (
            r"C:\Users\me\AppData\Local\Programs\Folio",
            true,
            None,
            Install::ThisUser,
        ),
        // No uninstaller: extracted from the zip, wherever it is.
        (r"C:\Program Files\Folio", false, Some(program_files), Install::Zip),
        (
            r"C:\Users\me\Downloads\Folio-1.0.0",
            false,
            Some(program_files),
            Install::Zip,
        ),
    ];
    for (dir, uninstaller, program_files, expected) in cases {
        assert_eq!(
            install_kind(Path::new(dir), uninstaller, program_files),
            expected,
            "{dir}"
        );
    }
}

#[test]
fn runs_the_setup_silently_in_the_same_install_mode() {
    assert_eq!(setup_arguments(true), "/SILENT /NORESTART /ALLUSERS /RESTARTFOLIO");
    assert_eq!(setup_arguments(false), "/SILENT /NORESTART /CURRENTUSER /RESTARTFOLIO");
}
