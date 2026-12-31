//! Downloading manifests and verified packages via system `curl` or local files.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use retype_config::Config;

use crate::manifest::{file_sha256, Manifest};

/// GitHub Releases location of the project's signed per-target manifests.
pub const DEFAULT_RELEASES_URL: &str = "https://github.com/darqus/retype/releases/latest/download";

/// Manifests are tiny text files; anything larger is rejected.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Upper bound for a downloaded installer package (2 GiB).
pub const MAX_PACKAGE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default per-target manifest URL for this build.
///
/// Each OS and architecture publishes its own signed manifest, because one
/// manifest names exactly one package `url` and `sha256`.
pub fn default_manifest_url() -> String {
    format!(
        "{DEFAULT_RELEASES_URL}/update-{}-{}.txt",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// Manifest location to use: `update-url` when set, otherwise the default
/// per-target URL on GitHub Releases.
pub fn manifest_url(config: &Config) -> String {
    let configured = config.update_url.trim();
    if configured.is_empty() {
        default_manifest_url()
    } else {
        configured.to_string()
    }
}

/// Directory where user-requested update downloads are stored.
pub fn default_download_dir() -> PathBuf {
    retype_config::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("updates")
}

/// Read an update manifest from an http(s) URL or a local path (`file://` allowed).
pub fn fetch_update_text(url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("the update URL is empty".into());
    }
    if is_http_url(url) {
        let temp = TempDir::new("manifest")?;
        let file = temp.path().join("manifest.txt");
        run_curl_download(url, &file, MAX_MANIFEST_BYTES, 10, 30)?;
        let size = fs::metadata(&file)
            .map_err(|error| format!("cannot read downloaded manifest: {error}"))?
            .len();
        if size > MAX_MANIFEST_BYTES {
            return Err("the update manifest is too large".into());
        }
        fs::read_to_string(&file).map_err(|error| format!("invalid UTF-8 manifest: {error}"))
    } else {
        let path = local_path(url);
        let size = fs::metadata(path)
            .map_err(|error| format!("{path}: {error}"))?
            .len();
        if size > MAX_MANIFEST_BYTES {
            return Err(format!("{url}: the update manifest is too large"));
        }
        fs::read_to_string(path).map_err(|error| format!("{url}: {error}"))
    }
}

/// Download (or copy locally) the package named by a verified `manifest` into
/// `dir` and check its SHA-256 against `manifest.sha256`.
///
/// If `dir` already contains a file with the expected SHA-256, it is returned
/// without any network access. Never installs or executes the package.
pub fn download_verified_package(manifest: &Manifest, dir: &Path) -> Result<PathBuf, String> {
    if manifest.url.trim().is_empty() {
        return Err("the manifest package URL is empty".into());
    }
    if manifest.url.contains(['\r', '\n', '\0']) {
        return Err("the manifest package URL contains invalid characters".into());
    }
    let expected = manifest.sha256.trim().to_lowercase();
    let decoded = crate::manifest::decode_hex(&expected)?;
    if decoded.len() != 32 {
        return Err("the manifest sha256 must be 64 hex characters".into());
    }

    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let file_name = package_file_name(&manifest.url, &manifest.version);
    let dest = dir.join(&file_name);

    // Reuse an already downloaded and verified package without touching the network.
    if dest.is_file() && file_sha256(&dest).ok().as_deref() == Some(expected.as_str()) {
        return Ok(dest);
    }

    let part = reserve_part_file(dir)?;
    let guard = RemoveOnDrop(part.clone());
    let source = manifest.url.trim();
    if is_http_url(source) {
        run_curl_download(source, &part, MAX_PACKAGE_BYTES, 15, 900)?;
    } else {
        let src = local_path(source);
        fs::copy(src, &part).map_err(|error| format!("cannot copy {src}: {error}"))?;
    }

    let size = fs::metadata(&part)
        .map_err(|error| format!("cannot stat the downloaded package: {error}"))?
        .len();
    if size > MAX_PACKAGE_BYTES {
        return Err("the downloaded package exceeds the size limit".into());
    }
    let digest = file_sha256(&part)?;
    if digest != expected {
        return Err(format!(
            "checksum mismatch: downloaded {} (SHA-256 {digest}) does not match the signed sha256",
            manifest.url
        ));
    }

    // Place only the verified file at its final name (atomic on the same filesystem).
    if let Err(first) = fs::rename(&part, &dest) {
        if dest.exists() {
            fs::remove_file(&dest)
                .map_err(|error| format!("cannot replace {}: {error}", dest.display()))?;
            fs::rename(&part, &dest)
                .map_err(|error| format!("cannot save {}: {error}", dest.display()))?;
        } else {
            return Err(format!("cannot save {}: {first}", dest.display()));
        }
    }
    drop(guard);
    Ok(dest)
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn local_path(url: &str) -> &str {
    url.strip_prefix("file://").unwrap_or(url)
}

fn package_file_name(url: &str, version: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let without_scheme = local_path(without_query);
    let last = without_scheme
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches('.');
    if cleaned.is_empty() || cleaned.len() > 128 {
        format!("retype-{version}")
    } else {
        cleaned.to_string()
    }
}

/// Run `curl` into `out`, enforcing timeouts, HTTP(S)-only transfers and a size limit.
fn run_curl_download(
    url: &str,
    out: &Path,
    max_bytes: u64,
    connect_timeout_secs: u32,
    max_time_secs: u32,
) -> Result<(), String> {
    if !is_http_url(url) || url.contains(['\r', '\n', '\0']) {
        return Err(format!("refusing non-HTTP(S) URL `{url}`"));
    }
    let mut command = ProcessCommand::new(curl_program());
    command
        .arg("-fsSL")
        .arg("--connect-timeout")
        .arg(connect_timeout_secs.to_string())
        .arg("--max-time")
        .arg(max_time_secs.to_string())
        .arg("--max-redirs")
        .arg("5")
        .arg("--proto")
        .arg("=http,https")
        .arg("--proto-redir")
        .arg("=http,https")
        .arg("--max-filesize")
        .arg(max_bytes.to_string())
        .arg("--output")
        .arg(out)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|error| format!("cannot run curl: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            format!("cannot fetch {url}: {}", output.status)
        } else {
            format!("cannot fetch {url}: {stderr}")
        });
    }
    Ok(())
}

#[cfg(windows)]
fn curl_program() -> &'static str {
    "curl.exe"
}

#[cfg(not(windows))]
fn curl_program() -> &'static str {
    "curl"
}

fn reserve_part_file(dir: &Path) -> Result<PathBuf, String> {
    for _ in 0..100 {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".retype-part-{}-{n}.tmp", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "cannot create a temporary file in {}: {error}",
                    dir.display()
                ));
            }
        }
    }
    Err("cannot allocate a unique temporary download file".into())
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A private, uniquely named temporary directory (0700 on Unix), removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Result<Self, String> {
        for _ in 0..100 {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate =
                std::env::temp_dir().join(format!("retype-{tag}-{}-{n}", std::process::id()));
            let builder = fs::DirBuilder::new();
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt as _;
                let mut builder = builder;
                builder.mode(0o700);
                builder
            };
            match builder.create(&candidate) {
                Ok(()) => return Ok(Self(candidate)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("cannot create a temp directory: {error}")),
            }
        }
        Err("cannot create a unique temp directory".into())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{encode_hex, generate_keypair, sign_manifest};
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    struct TestWorkspace(PathBuf);

    impl TestWorkspace {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "retype-update-test-{}-{}",
                std::process::id(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn signed_for(url: &str, sha256: &str, version: &str, private_key: &str) -> Manifest {
        let unsigned = format!("version = {version}\nurl = {url}\nsha256 = {sha256}\n");
        let signed = sign_manifest(&unsigned, private_key).unwrap();
        Manifest::parse(&signed).unwrap()
    }

    #[test]
    fn manifest_url_falls_back_to_per_target_default() {
        let mut config = Config::default();
        let default = manifest_url(&config);
        assert_eq!(default, default_manifest_url());
        assert!(default.starts_with(DEFAULT_RELEASES_URL));
        assert!(default.contains(std::env::consts::OS));
        assert!(default.contains(std::env::consts::ARCH));
        assert!(default.ends_with(".txt"));

        config.update_url = "  /tmp/custom.txt  ".into();
        assert_eq!(manifest_url(&config), "/tmp/custom.txt");
    }

    #[test]
    fn package_names_are_sanitized() {
        assert_eq!(
            package_file_name(
                "https://example.test/a/retype_0.2.0_amd64.deb?x=1#f",
                "0.2.0"
            ),
            "retype_0.2.0_amd64.deb"
        );
        assert_eq!(
            package_file_name("C:\\releases\\retype.exe", "0.2.0"),
            "retype.exe"
        );
        assert_eq!(
            package_file_name("https://example.test/", "0.2.0"),
            "retype-0.2.0"
        );
        assert_eq!(
            package_file_name("https://example.test/a/b..", "0.2.0"),
            "b"
        );
        assert_eq!(package_file_name("..", "0.2.0"), "retype-0.2.0");
    }

    #[test]
    fn downloads_local_package_and_verifies_hash() {
        let ws = TestWorkspace::new();
        let (_, private) = generate_keypair().unwrap();
        let source = ws.0.join("retype-test.deb");
        fs::write(&source, b"hello package").unwrap();
        let digest = file_sha256(&source).unwrap();

        let manifest = signed_for(&source.display().to_string(), &digest, "9.9.9", &private);
        let dest_dir = ws.0.join("downloads");
        let path = download_verified_package(&manifest, &dest_dir).unwrap();
        assert_eq!(path, dest_dir.join("retype-test.deb"));
        assert_eq!(fs::read(&path).unwrap(), b"hello package");

        // A second download reuses the verified file with no source access.
        fs::remove_file(&source).unwrap();
        let again = download_verified_package(&manifest, &dest_dir).unwrap();
        assert_eq!(again, path);

        // A tampered destination is replaced by a verified copy from source.
        fs::write(&source, b"hello package").unwrap();
        fs::write(&path, b"tampered").unwrap();
        let restored = download_verified_package(&manifest, &dest_dir).unwrap();
        assert_eq!(fs::read(&restored).unwrap(), b"hello package");
    }

    #[test]
    fn checksum_mismatch_leaves_no_package_or_part_files() {
        let ws = TestWorkspace::new();
        let (_, private) = generate_keypair().unwrap();
        let source = ws.0.join("pkg.bin");
        fs::write(&source, b"payload").unwrap();
        let wrong_digest = "00".repeat(32);
        assert_ne!(digest_str(&source), wrong_digest);

        let manifest = signed_for(
            &source.display().to_string(),
            &wrong_digest,
            "9.9.9",
            &private,
        );
        let dest_dir = ws.0.join("out");
        let error = download_verified_package(&manifest, &dest_dir).unwrap_err();
        assert!(error.contains("checksum mismatch"), "{error}");
        assert!(!dest_dir.join("pkg.bin").exists());
        let leftovers: Vec<_> = fs::read_dir(&dest_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .collect();
        assert!(leftovers.is_empty(), "leftover files: {leftovers:?}");

        // Malformed sha256 is rejected before touching any network/file.
        let bad = signed_for("http://127.0.0.1:1/unused", "abc", "9.9.9", &private);
        assert!(download_verified_package(&bad, &dest_dir).is_err());
    }

    fn digest_str(path: &Path) -> String {
        file_sha256(path).unwrap()
    }

    #[test]
    fn file_url_and_local_manifest_fetch() {
        let ws = TestWorkspace::new();
        let manifest_path = ws.0.join("manifest.txt");
        let text = "version = 1.2.3\nurl = x\nsha256 = ab\n";
        fs::write(&manifest_path, text).unwrap();
        assert_eq!(
            fetch_update_text(&manifest_path.display().to_string()).unwrap(),
            text
        );
        assert_eq!(
            fetch_update_text(&format!("file://{}", manifest_path.display())).unwrap(),
            text
        );
        assert!(fetch_update_text(&ws.0.join("missing.txt").display().to_string()).is_err());
    }

    /// Minimal one-shot HTTP/1.1 server on loopback for exercising `curl`.
    fn serve_once(status_line: &str, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let status_line = status_line.to_string();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let header = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        format!("http://{addr}/update.txt")
    }

    #[test]
    fn fetches_manifest_over_http_and_rejects_http_errors() {
        let url = serve_once("200 OK", b"version = 1.2.3\n".to_vec());
        assert_eq!(fetch_update_text(&url).unwrap(), "version = 1.2.3\n");

        let url = serve_once("404 Not Found", b"missing".to_vec());
        assert!(fetch_update_text(&url).is_err());

        // Oversized response is rejected by --max-filesize before buffering it.
        let big_body = vec![b'a'; (MAX_MANIFEST_BYTES + 1) as usize];
        let big_url = serve_once("200 OK", big_body);
        assert!(fetch_update_text(&big_url).is_err());
    }

    #[test]
    fn refuses_non_http_urls_for_curl() {
        let out = std::env::temp_dir().join("should-not-exist");
        assert!(run_curl_download("file:///etc/passwd", &out, 1024, 1, 1).is_err());
        assert!(run_curl_download("-Kevil", &out, 1024, 1, 1).is_err());
    }

    #[test]
    fn sha256_hex_encoding_is_lowercase() {
        assert_eq!(encode_hex(&[0xab, 0xcd]), "abcd");
    }
}
