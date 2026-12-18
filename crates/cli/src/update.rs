//! Update checking and self-updating from GitHub Releases of `endeprys/hiveroute`.
//!
//! The module returns structured results only; the CLI is responsible for rendering them
//! (see [`UpdateCheck`] and [`InstallResult`]). Network access happens exclusively through
//! [`ureq`]; every failure is captured in the `error` field instead of panicking.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REPO_OWNER: &str = "endeprys";
const REPO_NAME: &str = "hiveroute";
const DEFAULT_API_BASE: &str = "https://api.github.com";
const CHECKSUM_ASSET: &str = "SHA256SUMS.txt";
const MAX_DOWNLOAD_BYTES: u64 = 250 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Result of checking the latest GitHub release against the running version.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub release_name: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksum_url: Option<String>,
    pub checked_at: String,
    pub error: Option<String>,
}

/// Result of attempting to install the latest release over the running binary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub updated: bool,
    pub current: String,
    pub latest: Option<String>,
    pub installed_path: Option<String>,
    pub restart_required: bool,
    pub message: String,
    pub error: Option<String>,
}

/// Version of the running `hive` binary.
pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Check GitHub for a newer release. Never panics; failures land in [`UpdateCheck::error`].
pub fn check_update() -> UpdateCheck {
    let current = current_version();
    let url = format!(
        "{}/repos/{}/{}/releases/latest",
        api_base(),
        REPO_OWNER,
        REPO_NAME
    );
    match http_get_json(&url) {
        Ok(json) => parse_release(
            &json,
            &current,
            std::env::consts::OS,
            std::env::consts::ARCH,
        ),
        Err(error) => UpdateCheck {
            current,
            latest: None,
            update_available: false,
            release_url: None,
            release_name: None,
            published_at: None,
            notes: None,
            asset_name: None,
            asset_url: None,
            checksum_url: None,
            checked_at: now_rfc3339(),
            error: Some(error),
        },
    }
}

/// Download, verify and install the latest release over the running binary.
///
/// On Windows the running executable cannot be replaced, so the new binary is staged next
/// to it and a detached helper script swaps it once this process exits
/// ([`InstallResult::restart_required`] is then `true`).
pub fn install_update() -> InstallResult {
    let check = check_update();
    let current = check.current.clone();
    let latest = check.latest.clone();

    if let Some(error) = check.error.clone() {
        return InstallResult {
            updated: false,
            current,
            latest,
            installed_path: None,
            restart_required: false,
            message: crate::i18n::t("Update check failed.", "Не удалось проверить обновления.")
                .to_string(),
            error: Some(error),
        };
    }

    if !check.update_available {
        return InstallResult {
            updated: false,
            current,
            latest,
            installed_path: None,
            restart_required: false,
            message: crate::i18n::t("Already up to date.", "Уже установлена последняя версия.")
                .to_string(),
            error: None,
        };
    }

    match perform_install(&check) {
        Ok((path, restart_required)) => InstallResult {
            updated: true,
            current,
            latest,
            installed_path: Some(path.display().to_string()),
            restart_required,
            message: if restart_required {
                crate::i18n::t(
                    "Update downloaded. It will replace hive after this process exits.",
                    "Обновление загружено. Оно заменит hive после завершения этого процесса.",
                )
            } else {
                crate::i18n::t("Update installed.", "Обновление установлено.")
            }
            .to_string(),
            error: None,
        },
        Err(error) => InstallResult {
            updated: false,
            current,
            latest,
            installed_path: None,
            restart_required: false,
            message: crate::i18n::t("Update failed.", "Не удалось обновить.").to_string(),
            error: Some(error),
        },
    }
}

/// Compare two semver-ish versions (a leading `v` and any pre-release/build suffix are
/// ignored). Returns `true` when `latest` is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    version_tuple(latest) > version_tuple(current)
}

/// Release asset name for a platform, or `None` when the platform is not supported.
pub fn asset_for_platform(os: &str, arch: &str) -> Option<&'static str> {
    let os = os.to_ascii_lowercase();
    let arch = arch.to_ascii_lowercase();
    if os.starts_with("windows") {
        if arch.contains("x86_64") || arch.contains("amd64") {
            return Some("hive-windows-x86_64.zip");
        }
        return None;
    }
    if os.starts_with("linux") {
        if arch.contains("x86_64") || arch.contains("amd64") {
            return Some("hive-linux-x86_64.tar.gz");
        }
        return None;
    }
    if os.starts_with("macos") || os.starts_with("darwin") {
        if arch.contains("aarch64") || arch.contains("arm64") {
            return Some("hive-macos-aarch64.tar.gz");
        }
        return None;
    }
    None
}

/// Parse a GitHub `releases/latest` payload into an [`UpdateCheck`] (pure, no I/O).
pub fn parse_release(json: &Value, current: &str, os: &str, arch: &str) -> UpdateCheck {
    let tag = json
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let latest = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag)
        .trim()
        .to_string();
    let latest = if latest.is_empty() {
        None
    } else {
        Some(latest)
    };
    let update_available = latest
        .as_deref()
        .map(|latest| is_newer(latest, current))
        .unwrap_or(false);

    let assets = json.get("assets").and_then(Value::as_array);
    let asset_url_for = |name: &str| -> Option<String> {
        assets
            .and_then(|list| {
                list.iter()
                    .find(|asset| asset.get("name").and_then(Value::as_str) == Some(name))
            })
            .and_then(|asset| asset.get("browser_download_url"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let asset_name = asset_for_platform(os, arch);
    let asset_url = asset_name.and_then(asset_url_for);
    let checksum_url = asset_url_for(CHECKSUM_ASSET);

    UpdateCheck {
        current: current.to_string(),
        latest,
        update_available,
        release_url: string_field(json, "html_url"),
        release_name: string_field(json, "name"),
        published_at: string_field(json, "published_at"),
        notes: string_field(json, "body"),
        asset_name: asset_name.map(str::to_string),
        asset_url,
        checksum_url,
        checked_at: now_rfc3339(),
        error: None,
    }
}

fn version_tuple(version: &str) -> (u64, u64, u64) {
    let version = version.trim();
    let version = version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let mut parts = core.split('.').map(|part| part.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn string_field(json: &Value, key: &str) -> Option<String> {
    json.get(key).and_then(Value::as_str).map(str::to_string)
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn api_base() -> String {
    std::env::var("HIVE_GITHUB_API_BASE")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string())
}

fn user_agent() -> String {
    format!("hiveroute/{}", current_version())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
}

fn allow_insecure_http() -> bool {
    matches!(
        std::env::var("HIVE_ALLOW_INSECURE_UPDATE_HTTP").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

fn require_secure_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if url.starts_with("http://") && allow_insecure_http() {
        return Ok(());
    }
    Err(format!(
        "refusing insecure URL {url}: https is required \
         (set HIVE_ALLOW_INSECURE_UPDATE_HTTP=1 only for a local mirror)"
    ))
}

fn http_get_json(url: &str) -> Result<Value, String> {
    require_secure_url(url)?;
    let response = agent()
        .get(url)
        .set("User-Agent", &user_agent())
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| format!("request to {url} failed: {error}"))?;
    response
        .into_json::<Value>()
        .map_err(|error| format!("invalid JSON from {url}: {error}"))
}

fn http_get_bytes(url: &str) -> Result<Vec<u8>, String> {
    require_secure_url(url)?;
    let response = agent()
        .get(url)
        .set("User-Agent", &user_agent())
        .call()
        .map_err(|error| format!("request to {url} failed: {error}"))?;
    let mut reader = response.into_reader().take(MAX_DOWNLOAD_BYTES + 1);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| format!("failed to read {url}: {error}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "download from {url} exceeded the {MAX_DOWNLOAD_BYTES} byte limit"
        ));
    }
    Ok(bytes)
}

fn perform_install(check: &UpdateCheck) -> Result<(PathBuf, bool), String> {
    let asset_name = check.asset_name.clone().ok_or_else(|| {
        format!(
            "no release asset for platform {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let asset_url = check
        .asset_url
        .clone()
        .ok_or_else(|| format!("release does not contain asset {asset_name}"))?;
    let checksum_url = check
        .checksum_url
        .clone()
        .ok_or_else(|| format!("release does not contain {CHECKSUM_ASSET}"))?;
    require_secure_url(&asset_url)?;
    require_secure_url(&checksum_url)?;

    let archive_bytes = http_get_bytes(&asset_url)?;
    let sums_bytes = http_get_bytes(&checksum_url)?;
    let sums_text = String::from_utf8(sums_bytes)
        .map_err(|_| format!("{CHECKSUM_ASSET} is not valid UTF-8"))?;
    let sums = parse_sha256sums(&sums_text);
    verify_checksum(&archive_bytes, &asset_name, &sums)?;

    let temp =
        tempfile::tempdir().map_err(|error| format!("failed to create temp dir: {error}"))?;
    let archive_path = temp.path().join(&asset_name);
    std::fs::write(&archive_path, &archive_bytes)
        .map_err(|error| format!("failed to write {}: {error}", archive_path.display()))?;
    let extract_dir = temp.path().join("extracted");
    std::fs::create_dir_all(&extract_dir)
        .map_err(|error| format!("failed to create {}: {error}", extract_dir.display()))?;
    extract_archive(&archive_path, &extract_dir)?;

    let exe_name = if cfg!(windows) { "hive.exe" } else { "hive" };
    let new_binary = locate_binary(&extract_dir, exe_name)
        .ok_or_else(|| format!("extracted archive does not contain {exe_name}"))?;

    let current = std::env::current_exe()
        .map_err(|error| format!("cannot locate the running executable: {error}"))?;
    let current = clean_exe_path(current);
    let restart_required = replace_binary(&current, &new_binary)?;
    Ok((current, restart_required))
}

fn parse_sha256sums(text: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next().unwrap_or_default().trim();
        let name = parts
            .next()
            .unwrap_or_default()
            .trim()
            .trim_start_matches('*')
            .trim();
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && !name.is_empty() {
            entries.push((hash.to_ascii_lowercase(), name.to_string()));
        }
    }
    entries
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn verify_checksum(bytes: &[u8], filename: &str, sums: &[(String, String)]) -> Result<(), String> {
    let expected = sums
        .iter()
        .find(|(_, name)| name == filename)
        .map(|(hash, _)| hash.as_str())
        .ok_or_else(|| format!("no checksum entry for {filename} in {CHECKSUM_ASSET}"))?;
    let actual = sha256_hex(bytes);
    if constant_time_eq(expected.as_bytes(), actual.as_bytes()) {
        Ok(())
    } else {
        Err(format!(
            "checksum mismatch for {filename}: expected {expected}, got {actual}"
        ))
    }
}

fn extract_archive(archive: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        extract_zip_windows(archive, destination)
    }
    #[cfg(not(windows))]
    {
        extract_tar_unix(archive, destination)
    }
}

#[cfg(windows)]
fn extract_zip_windows(archive: &Path, destination: &Path) -> Result<(), String> {
    let script = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        ps_quote(&archive.to_string_lossy()),
        ps_quote(&destination.to_string_lossy())
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("failed to run powershell: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "failed to extract {}: {}",
            archive.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn ps_quote(value: &str) -> String {
    value.replace('\'', "''")
}

#[cfg(not(windows))]
fn extract_tar_unix(archive: &Path, destination: &Path) -> Result<(), String> {
    let output = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(destination)
        .output()
        .map_err(|error| format!("failed to run tar: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "failed to extract {}: {}",
            archive.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn locate_binary(root: &Path, exe_name: &str) -> Option<PathBuf> {
    let direct = root.join(exe_name);
    if direct.is_file() {
        return Some(direct);
    }
    let mut dirs = vec![root.to_path_buf()];
    for _ in 0..2 {
        let mut next = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let candidate = path.join(exe_name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                    next.push(path);
                }
            }
        }
        dirs = next;
    }
    None
}

fn clean_exe_path(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        if let Some(rest) = path.to_string_lossy().strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn replace_binary(current: &Path, new_binary: &Path) -> Result<bool, String> {
    let _ = std::fs::remove_file(append_suffix(current, ".old"));
    #[cfg(windows)]
    {
        replace_binary_windows(current, new_binary)
    }
    #[cfg(not(windows))]
    {
        replace_binary_unix(current, new_binary)
    }
}

#[cfg(windows)]
fn replace_binary_windows(current: &Path, new_binary: &Path) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let staged = append_suffix(current, ".new.exe");
    std::fs::copy(new_binary, &staged)
        .map_err(|error| format!("failed to write {}: {error}", staged.display()))?;

    let script = std::env::temp_dir().join(format!(
        "hive-update-{}-{}.cmd",
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    ));
    let pid = std::process::id();
    let body = format!(
        "@echo off\r\n\
         :wait\r\n\
         tasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\n\
         if not errorlevel 1 (\r\n\
           timeout /t 1 /nobreak >nul\r\n\
           goto wait\r\n\
         )\r\n\
         move /Y \"{staged}\" \"{current}\" >nul\r\n\
         del \"%~f0\" >nul 2>&1\r\n",
        staged = staged.display(),
        current = current.display(),
    );
    std::fs::write(&script, body)
        .map_err(|error| format!("failed to write {}: {error}", script.display()))?;

    std::process::Command::new("cmd")
        .args(["/C", "start", "", "/B"])
        .arg(&script)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("failed to schedule binary replacement: {error}"))?;
    Ok(true)
}

#[cfg(not(windows))]
fn replace_binary_unix(current: &Path, new_binary: &Path) -> Result<bool, String> {
    use std::os::unix::fs::PermissionsExt;

    let staged = append_suffix(current, ".new");
    std::fs::copy(new_binary, &staged)
        .map_err(|error| format!("failed to write {}: {error}", staged.display()))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("failed to chmod {}: {error}", staged.display()))?;
    std::fs::rename(&staged, current).map_err(|error| {
        let _ = std::fs::remove_file(&staged);
        format!("failed to replace {}: {error}", current.display())
    })?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release_fixture() -> Value {
        json!({
            "tag_name": "v0.2.0",
            "name": "HiveRoute 0.2.0",
            "html_url": "https://github.com/endeprys/hiveroute/releases/tag/v0.2.0",
            "published_at": "2026-12-01T10:00:00Z",
            "body": "Notes",
            "assets": [
                {"name": "hive-windows-x86_64.zip", "browser_download_url": "https://example.invalid/hive-windows-x86_64.zip"},
                {"name": "hive-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/hive-linux-x86_64.tar.gz"},
                {"name": "hive-macos-aarch64.tar.gz", "browser_download_url": "https://example.invalid/hive-macos-aarch64.tar.gz"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/SHA256SUMS.txt"}
            ]
        })
    }

    #[test]
    fn is_newer_compares_numeric_versions() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.1.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0-beta"));
    }

    #[test]
    fn asset_for_platform_maps_supported_targets() {
        assert_eq!(
            asset_for_platform("windows", "x86_64"),
            Some("hive-windows-x86_64.zip")
        );
        assert_eq!(
            asset_for_platform("windows", "x86_64-pc-windows-msvc"),
            Some("hive-windows-x86_64.zip")
        );
        assert_eq!(
            asset_for_platform("linux", "x86_64"),
            Some("hive-linux-x86_64.tar.gz")
        );
        assert_eq!(
            asset_for_platform("macos", "aarch64"),
            Some("hive-macos-aarch64.tar.gz")
        );
        assert_eq!(
            asset_for_platform("macos", "arm64"),
            Some("hive-macos-aarch64.tar.gz")
        );
        assert_eq!(asset_for_platform("windows", "aarch64"), None);
        assert_eq!(asset_for_platform("linux", "aarch64"), None);
        assert_eq!(asset_for_platform("macos", "x86_64"), None);
        assert_eq!(asset_for_platform("freebsd", "x86_64"), None);
    }

    #[test]
    fn parse_release_selects_platform_asset_and_checksum() {
        let check = parse_release(&release_fixture(), "0.1.0", "windows", "x86_64");
        assert_eq!(check.current, "0.1.0");
        assert_eq!(check.latest.as_deref(), Some("0.2.0"));
        assert!(check.update_available);
        assert_eq!(check.asset_name.as_deref(), Some("hive-windows-x86_64.zip"));
        assert_eq!(
            check.asset_url.as_deref(),
            Some("https://example.invalid/hive-windows-x86_64.zip")
        );
        assert_eq!(
            check.checksum_url.as_deref(),
            Some("https://example.invalid/SHA256SUMS.txt")
        );
        assert_eq!(check.release_name.as_deref(), Some("HiveRoute 0.2.0"));
        assert_eq!(check.notes.as_deref(), Some("Notes"));
        assert!(check.error.is_none());
    }

    #[test]
    fn parse_release_flags_same_version_as_up_to_date() {
        let check = parse_release(&release_fixture(), "0.2.0", "linux", "x86_64");
        assert!(!check.update_available);
        assert_eq!(
            check.asset_name.as_deref(),
            Some("hive-linux-x86_64.tar.gz")
        );
        assert_eq!(check.latest.as_deref(), Some("0.2.0"));
    }

    #[test]
    fn parse_release_handles_unsupported_platform() {
        let check = parse_release(&release_fixture(), "0.1.0", "freebsd", "x86_64");
        assert!(check.update_available);
        assert!(check.asset_name.is_none());
        assert!(check.asset_url.is_none());
        assert!(check.checksum_url.is_some());
    }

    #[test]
    fn parse_sha256sums_reads_common_formats() {
        let text = "\
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  hive-windows-x86_64.zip
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824 *hive-linux-x86_64.tar.gz
# comment line
not-a-hash  skipped.txt

";
        let sums = parse_sha256sums(text);
        assert_eq!(sums.len(), 2);
        assert_eq!(sums[0].1, "hive-windows-x86_64.zip");
        assert_eq!(sums[1].1, "hive-linux-x86_64.tar.gz");
        assert_eq!(
            sums[0].0,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn verify_checksum_accepts_matching_and_rejects_mismatch() {
        let bytes = b"hello";
        let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let sums = vec![(hash.to_string(), "hive.zip".to_string())];
        assert!(verify_checksum(bytes, "hive.zip", &sums).is_ok());

        let bad = vec![("0".repeat(64), "hive.zip".to_string())];
        assert!(verify_checksum(bytes, "hive.zip", &bad).is_err());
        assert!(verify_checksum(bytes, "missing.zip", &sums).is_err());
    }

    #[test]
    fn require_secure_url_rejects_plain_http_by_default() {
        // The environment override is intentionally not set in unit tests.
        if std::env::var("HIVE_ALLOW_INSECURE_UPDATE_HTTP").is_err() {
            assert!(require_secure_url("http://example.invalid/hive.zip").is_err());
        }
        assert!(require_secure_url("https://example.invalid/hive.zip").is_ok());
        assert!(require_secure_url("ftp://example.invalid/hive.zip").is_err());
    }

    #[test]
    fn locate_binary_finds_nested_executable() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("hive-0.2.0").join("bin");
        std::fs::create_dir_all(&nested).unwrap();
        let exe = nested.join("hive.exe");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(locate_binary(temp.path(), "hive.exe"), Some(exe));
        assert_eq!(locate_binary(temp.path(), "missing.exe"), None);
    }
}
