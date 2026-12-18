//! Runtime discovery of Codex on Windows, macOS, Linux and WSL.
//!
//! Credentials are never read: only executable locations are checked and `--version` is run.

use crate::Detection;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WslDetection {
    pub distro: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub note: Option<String>,
}

fn version_of(command: &Path) -> Option<String> {
    let output = Command::new(command).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().find(|l| !l.trim().is_empty())?;
    Some(first.trim().to_string())
}

/// Inspect a command/path without running it as a server. `--version` is invoked to fill the
/// version field when available.
pub fn detect_command(command: &Path) -> Detection {
    let path = if command.components().count() > 1 || command.is_absolute() {
        command.is_file().then(|| command.to_path_buf())
    } else {
        find_on_path(command)
    };
    let Some(path) = path else {
        return Detection {
            installed: false,
            notes: vec![format!("{} not found", command.display())],
            ..Default::default()
        };
    };
    let version = version_of(&path);
    let notes = if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("codex") || n.eq_ignore_ascii_case("codex.exe"))
    {
        Vec::new()
    } else {
        vec![format!(
            "custom Codex-compatible command: {}",
            path.display()
        )]
    };
    Detection {
        installed: true,
        path: Some(path),
        version,
        channel: None,
        notes,
        wsl: Vec::new(),
    }
}

/// Locate an executable on PATH, handling PATHEXT on Windows.
pub fn find_on_path(name: &Path) -> Option<PathBuf> {
    let exe = name.to_string_lossy().to_string();
    let path_var = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(&exe);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) && Path::new(&exe).extension().is_none() {
            for ext in &exts {
                let candidate = dir.join(format!("{exe}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn candidate_install_paths() -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            out.push((
                local
                    .join("Programs")
                    .join("OpenAI")
                    .join("Codex")
                    .join("bin")
                    .join("codex.exe"),
                "native installer",
            ));
            out.push((
                local.join("Programs").join("Codex").join("codex.exe"),
                "native installer",
            ));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let appdata = PathBuf::from(appdata);
            out.push((appdata.join("npm").join("codex.cmd"), "npm global"));
            out.push((appdata.join("npm").join("codex.exe"), "npm global"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            out.push((
                PathBuf::from(program_files)
                    .join("OpenAI")
                    .join("Codex")
                    .join("codex.exe"),
                "system install",
            ));
        }
    } else {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            out.push((
                home.join(".local").join("bin").join("codex"),
                "install script",
            ));
            out.push((
                home.join(".npm-global").join("bin").join("codex"),
                "npm global",
            ));
        }
        out.push((PathBuf::from("/usr/local/bin/codex"), "system package"));
        out.push((PathBuf::from("/opt/homebrew/bin/codex"), "homebrew"));
        out.push((PathBuf::from("/usr/bin/codex"), "system package"));
    }
    out
}

/// Discovery of Codex: configured override, PATH, standard install locations, and WSL.
pub fn detect_codex() -> Detection {
    if let Some(override_path) = std::env::var_os("HIVE_CODEX_BIN") {
        let p = PathBuf::from(override_path);
        let mut d = detect_command(&p);
        if d.installed {
            d.channel = Some("override".into());
        }
        if d.installed {
            return d;
        }
    }
    let mut detection = detect_command(Path::new("codex"));
    if detection.installed {
        detection.channel.get_or_insert_with(|| "PATH".into());
    } else {
        for (path, channel) in candidate_install_paths() {
            if path.is_file() {
                let version = version_of(&path);
                detection = Detection {
                    installed: true,
                    path: Some(path),
                    version,
                    channel: Some(channel.into()),
                    notes: Vec::new(),
                    wsl: Vec::new(),
                };
                break;
            }
        }
    }
    detection.wsl = detect_wsl_codex();
    if !detection.installed {
        detection.notes.push(
            "Install Codex or run `codex login`; HiveRoute will never read or copy your credentials.".into(),
        );
    }
    detection
}

/// Build the argument list used to probe Codex inside WSL.
pub fn wsl_probe_command(distro: &str) -> Vec<String> {
    vec![
        "-d".into(),
        distro.into(),
        "-e".into(),
        "sh".into(),
        "-lc".into(),
        "command -v codex >/dev/null 2>&1 && (command -v codex; codex --version 2>/dev/null | head -n 1)".into(),
    ]
}

/// Translate a Windows path to its WSL `/mnt/<drive>/...` form (best effort; pure function).
pub fn windows_path_to_wsl(path: &Path) -> Option<String> {
    let s = path.to_string_lossy().replace('\\', "/");
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = &s[2..];
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        return Some(format!("/mnt/{drive}/{rest}"));
    }
    None
}

/// Translate a WSL UNC path (`\\wsl$\Distro\path` or `\\wsl.localhost\Distro\path`) to `/path`.
pub fn wsl_unc_to_linux(path: &str) -> Option<String> {
    let norm = path.replace('/', "\\");
    let rest = norm
        .strip_prefix("\\\\wsl$\\")
        .or_else(|| norm.strip_prefix("\\\\wsl.localhost\\"))?;
    let mut parts = rest.splitn(2, '\\');
    let distro = parts.next()?;
    if distro.is_empty() {
        return None;
    }
    let inner = parts.next().unwrap_or("");
    Some(format!("/{}", inner.replace('\\', "/")))
}

fn detect_wsl_codex() -> Vec<WslDetection> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let output = match Command::new("wsl.exe").args(["-l", "-q"]).output() {
        Ok(o) if o.status.success() => o,
        _ => return out,
    };
    // wsl.exe outputs UTF-16LE by default on Windows.
    let distros = decode_wsl_output(&output.stdout);
    for distro in distros.into_iter().take(4) {
        // Only probe real Linux distros; skip docker-desktop data distros.
        if distro.contains("docker-desktop") {
            continue;
        }
        let probe = match Command::new("wsl.exe")
            .args(wsl_probe_command(&distro))
            .output()
        {
            Ok(o) if o.status.success() => o,
            _ => {
                out.push(WslDetection {
                    distro,
                    path: None,
                    version: None,
                    note: Some("codex not found in WSL distro".into()),
                });
                continue;
            }
        };
        let text = String::from_utf8_lossy(&probe.stdout);
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let path = lines.next().map(str::to_string);
        let version = lines.next().map(str::to_string);
        out.push(WslDetection {
            distro,
            path,
            version,
            note: None,
        });
    }
    out
}

fn decode_wsl_output(bytes: &[u8]) -> Vec<String> {
    // Try UTF-16LE when there are NUL bytes (typical for wsl.exe).
    let text = if bytes.contains(&0) {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    };
    text.replace('\0', "")
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}
