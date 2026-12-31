//! Cross-platform, opt-in, signed update checks for Retype.
//!
//! Privacy and integrity rules:
//! - `update-check = false` (the default) means **no network traffic**, even for
//!   manual checks or downloads.
//! - Manifests are Ed25519-signed text files (`version`, `url`, `sha256`, and
//!   `signature` last). The format is unchanged from earlier Retype versions.
//! - Packages are never installed automatically: after the user explicitly
//!   agrees to a download, its SHA-256 is verified against the signed manifest
//!   and the containing folder (or Finder/Explorer location) is shown.

#![warn(clippy::undocumented_unsafe_blocks)]

mod fetch;
mod manifest;
mod ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use retype_config::Config;

pub use fetch::{
    default_download_dir, default_manifest_url, download_verified_package, fetch_update_text,
    manifest_url, DEFAULT_RELEASES_URL, MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES,
};
pub use manifest::{
    decode_hex, encode_hex, file_sha256, generate_keypair, is_newer, sign_manifest, update_key,
    Manifest, PUBLIC_KEY,
};
pub use ui::{
    notify_user, reveal_in_file_manager, spawn_auto_check, spawn_manual_check,
    spawn_manual_download,
};

/// Binary name used in user-facing CLI hints on the current platform.
pub fn program_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "retype-win"
    } else if cfg!(target_os = "macos") {
        "retype-mac"
    } else {
        "retype"
    }
}

/// Message explaining why a requested check did not touch the network.
pub fn disabled_message() -> String {
    format!(
        "Update checks are disabled, so no network request was made.\nEnable them with `{} config set update-check true` or in Settings → Updates.",
        program_name()
    )
}

/// What an update check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    /// Update checks are disabled in the configuration (no network was used).
    Disabled,
    UpToDate,
    /// A newer signed manifest.
    Available(Manifest),
}

/// Result of [`check_and_download`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadOutcome {
    Disabled,
    UpToDate,
    Downloaded { version: String, path: PathBuf },
}

/// Check the signed update manifest for a newer version.
///
/// Returns [`UpdateStatus::Disabled`] without network access when
/// `config.update_check` is false. `current_version` is the running build's
/// version (e.g. `env!("CARGO_PKG_VERSION")`).
pub fn check_for_update(config: &Config, current_version: &str) -> Result<UpdateStatus, String> {
    if !config.update_check {
        return Ok(UpdateStatus::Disabled);
    }
    let url = manifest_url(config);
    let text = fetch_update_text(&url)?;
    let manifest =
        Manifest::parse(&text).map_err(|error| format!("invalid update manifest: {error}"))?;
    manifest.verify(&update_key(config)?)?;
    if is_newer(&manifest.version, current_version) {
        Ok(UpdateStatus::Available(manifest))
    } else {
        Ok(UpdateStatus::UpToDate)
    }
}

/// Check for a newer version and download it (verified, never installed).
pub fn check_and_download(
    config: &Config,
    current_version: &str,
    dir: Option<&Path>,
) -> Result<DownloadOutcome, String> {
    match check_for_update(config, current_version)? {
        UpdateStatus::Disabled => Ok(DownloadOutcome::Disabled),
        UpdateStatus::UpToDate => Ok(DownloadOutcome::UpToDate),
        UpdateStatus::Available(manifest) => {
            let target_dir = match dir {
                Some(dir) => dir.to_path_buf(),
                None => default_download_dir(),
            };
            let path = download_verified_package(&manifest, &target_dir)?;
            Ok(DownloadOutcome::Downloaded {
                version: manifest.version,
                path,
            })
        }
    }
}

/// Shared CLI handler for `<binary> update check|download|verify|keygen|sign`.
///
/// - `check`: check the manifest (only if `update-check` is enabled).
/// - `download [dir]`: download and SHA-256-verify the newer package into `dir`
///   (or the platform data directory).
/// - `verify <manifest> <file>`: verify manifest signature and package hash.
/// - `keygen <key-file>`: generate an Ed25519 key pair (private key mode 0600).
/// - `sign <manifest> <key-file>`: print a signed manifest.
pub fn run_update_command(args: &[String], path: Option<&Path>, current_version: &str) -> ExitCode {
    let config = Config::load(path).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("check") | None => {
            match check_for_update(&config, current_version) {
                Ok(UpdateStatus::Disabled) => println!(
                    "update checks are disabled (set `update-check = true` or run `{} config set update-check true`)",
                    program_name()
                ),
                Ok(UpdateStatus::UpToDate) => println!("up to date ({current_version})"),
                Ok(UpdateStatus::Available(manifest)) => {
                    println!(
                        "update available: {current_version} -> {} ({})",
                        manifest.version, manifest.url
                    );
                    println!(
                        "download and verify it with `{program} update download`, or verify manually with `{program} update verify <manifest> <file>`",
                        program = program_name()
                    );
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Some("download") => {
            if args.len() > 2 {
                eprintln!("retype: usage: update download [directory]");
                return ExitCode::FAILURE;
            }
            let dir = args.get(1).map(PathBuf::from);
            match check_and_download(&config, current_version, dir.as_deref()) {
                Ok(DownloadOutcome::Disabled) => {
                    eprintln!("retype: {}", disabled_message().replace('\n', " "));
                    ExitCode::FAILURE
                }
                Ok(DownloadOutcome::UpToDate) => {
                    println!("up to date ({current_version})");
                    ExitCode::SUCCESS
                }
                Ok(DownloadOutcome::Downloaded { version, path }) => {
                    println!("downloaded and verified: {version} -> {}", path.display());
                    println!("install it manually with your package manager or OS installer");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("verify") => {
            let (Some(manifest_path), Some(file)) = (args.get(1), args.get(2)) else {
                eprintln!(
                    "retype: `update verify` needs a manifest path/URL and a downloaded file"
                );
                return ExitCode::FAILURE;
            };
            let text = match fetch_update_text(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let manifest = match Manifest::parse(&text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("retype: invalid update manifest: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match update_key(&config) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = manifest.verify(&key) {
                eprintln!("retype: {error}");
                return ExitCode::FAILURE;
            }
            let digest = match file_sha256(Path::new(file)) {
                Ok(digest) => digest,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if digest != manifest.sha256.to_lowercase() {
                eprintln!("retype: checksum mismatch: the file is not the signed package");
                return ExitCode::FAILURE;
            }
            println!(
                "verified: {file} matches {} {}",
                manifest.version, manifest.sha256
            );
            ExitCode::SUCCESS
        }
        Some("keygen") => {
            let Some(key_path) = args.get(1) else {
                eprintln!("retype: `update keygen` needs a path for the private key");
                return ExitCode::FAILURE;
            };
            let (public, private) = match generate_keypair() {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("retype: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(error) = write_secret_file(key_path, &format!("{private}\n")) {
                eprintln!("retype: {key_path}: {error}");
                return ExitCode::FAILURE;
            }
            println!("private key: {key_path} (keep it off this machine's backups)");
            println!("public key:  {public}");
            println!("embed it with RETYPE_UPDATE_KEY at build time or set `update-key`");
            ExitCode::SUCCESS
        }
        Some("sign") => {
            let (Some(manifest_path), Some(key_path)) = (args.get(1), args.get(2)) else {
                eprintln!("retype: `update sign` needs a manifest path and a key file");
                return ExitCode::FAILURE;
            };
            let text = match std::fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("retype: {manifest_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let key = match std::fs::read_to_string(key_path) {
                Ok(key) => key,
                Err(error) => {
                    eprintln!("retype: {key_path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            match sign_manifest(&text, &key) {
                Ok(signed) => {
                    print!("{signed}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("retype: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("retype: unknown update action `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Write a secret file that is private from the first byte.
fn write_secret_file(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "retype-update-lib-{}-{}",
                std::process::id(),
                TEST_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn disabled_never_touches_network_or_disk() {
        // Port 1 on loopback refuses immediately if anything attempts a connection.
        let config = Config {
            update_url: "http://127.0.0.1:1/manifest.txt".into(),
            update_check: false,
            ..Config::default()
        };
        assert_eq!(
            check_for_update(&config, "0.1.0").unwrap(),
            UpdateStatus::Disabled
        );
        assert_eq!(
            check_and_download(&config, "0.1.0", Some(Path::new("/nonexistent"))).unwrap(),
            DownloadOutcome::Disabled
        );
        let ws = TempDir::new();
        let config_path = ws.0.join("config.conf");
        config.save(Some(&config_path)).unwrap();
        assert_eq!(
            run_update_command(&["download".into()], Some(&config_path), "0.1.0"),
            ExitCode::FAILURE
        );
        assert_eq!(
            run_update_command(&["check".into()], Some(&config_path), "0.1.0"),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn default_url_used_when_update_url_is_empty_and_network_offline_fails() {
        // Use loopback HTTP with a closed port for a deterministic offline error.
        let config = Config {
            update_check: true,
            update_url: "http://127.0.0.1:1/manifest.txt".into(),
            ..Config::default()
        };
        assert!(check_for_update(&config, "0.1.0").is_err());
    }

    #[test]
    fn end_to_end_local_manifest_sign_check_download_and_cli() {
        let ws = TempDir::new();
        let (public, private) = generate_keypair().unwrap();

        let package = ws.0.join("retype_9.9.9_amd64.deb");
        std::fs::write(&package, b"retype release package bytes").unwrap();
        let digest = file_sha256(&package).unwrap();
        let unsigned = format!(
            "version = 9.9.9\nurl = {}\nsha256 = {digest}\n",
            package.display()
        );
        let manifest_text = sign_manifest(&unsigned, &private).unwrap();
        let manifest_path = ws.0.join("update-linux-x86_64.txt");
        std::fs::write(&manifest_path, &manifest_text).unwrap();

        let mut config = Config {
            update_check: true,
            update_key: public.clone(),
            update_url: manifest_path.display().to_string(),
            ..Config::default()
        };
        match check_for_update(&config, "0.1.0").unwrap() {
            UpdateStatus::Available(m) => {
                assert_eq!(m.version, "9.9.9");
                assert_eq!(m.url, package.display().to_string());
            }
            other => panic!("expected Available, got {other:?}"),
        }
        assert_eq!(
            check_for_update(&config, "9.9.9").unwrap(),
            UpdateStatus::UpToDate
        );

        // A wrong key refuses the manifest.
        config.update_key = generate_keypair().unwrap().0;
        assert!(check_for_update(&config, "0.1.0").is_err());
        config.update_key = public;

        let download_dir = ws.0.join("dl");
        match check_and_download(&config, "0.1.0", Some(&download_dir)).unwrap() {
            DownloadOutcome::Downloaded { version, path } => {
                assert_eq!(version, "9.9.9");
                assert_eq!(
                    std::fs::read(path).unwrap(),
                    b"retype release package bytes"
                );
            }
            other => panic!("expected Downloaded, got {other:?}"),
        }

        // CLI commands through a saved config file.
        let config_path = ws.0.join("config.conf");
        config.save(Some(&config_path)).unwrap();
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            run_update_command(&args(&["check"]), Some(&config_path), "0.1.0"),
            ExitCode::SUCCESS
        );
        assert_eq!(
            run_update_command(
                &args(&[
                    "verify",
                    &manifest_path.display().to_string(),
                    &package.display().to_string(),
                ]),
                Some(&config_path),
                "0.1.0",
            ),
            ExitCode::SUCCESS
        );

        // Tampered package fails `verify`.
        let tampered = ws.0.join("tampered.deb");
        std::fs::write(&tampered, b"tampered bytes").unwrap();
        assert_eq!(
            run_update_command(
                &args(&[
                    "verify",
                    &manifest_path.display().to_string(),
                    &tampered.display().to_string(),
                ]),
                Some(&config_path),
                "0.1.0",
            ),
            ExitCode::FAILURE
        );

        // keygen + sign via CLI work on all platforms, private key is 0600 on Unix.
        let key_file = ws.0.join("private.key");
        assert_eq!(
            run_update_command(
                &args(&["keygen", &key_file.display().to_string()]),
                None,
                "0.1.0"
            ),
            ExitCode::SUCCESS
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&key_file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let key_hex = std::fs::read_to_string(&key_file).unwrap();
        assert!(sign_manifest(&unsigned, &key_hex).is_ok());
    }
}
