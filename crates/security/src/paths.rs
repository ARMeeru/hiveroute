//! Path containment.
//!
//! Every path that comes from a model, an issue, a web page or a tool result is
//! untrusted. Before the orchestrator reads or writes through such a path it is
//! resolved with [`resolve_within`], which:
//!
//! 1. makes the path absolute and lexically normalises `.` / `..`,
//! 2. canonicalises the longest existing ancestor (so symlinks and Windows
//!    junctions are followed),
//! 3. re-appends the non-existent tail,
//! 4. rejects the result unless it is inside the canonical base.
//!
//! The comparison is case-insensitive on Windows and case-sensitive elsewhere,
//! so `C:\Proj` and `c:\proj` are the same directory on Windows.

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// Errors produced by the security crate.
#[derive(Debug, Error)]
pub enum SecurityError {
    /// The candidate path resolves outside the base directory.
    #[error("path escapes base directory: {path}")]
    PathEscape { path: String },
    /// The path could not be represented as an absolute path.
    #[error("invalid path: {path}")]
    InvalidPath { path: String },
    /// A command policy pattern is not a valid regular expression.
    #[error("invalid policy pattern {pattern:?}: {message}")]
    InvalidPattern { pattern: String, message: String },
    /// A URL could not be parsed for network policy evaluation.
    #[error("invalid URL: {url}")]
    InvalidUrl { url: String },
    /// Wrapped I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Resolve `candidate` against `base`, rejecting anything that escapes `base`.
///
/// Existing parents are canonicalised, so a symlink or junction that points
/// outside the base is rejected even when its lexical path looks contained.
/// The file itself does not have to exist yet.
pub fn resolve_within(base: &Path, candidate: &Path) -> Result<PathBuf, SecurityError> {
    let base_abs = absolute_normalized(base)?;
    let base_resolved = resolve_existing_prefix(&base_abs);

    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base_abs.join(candidate)
    };
    let normalized = lexical_normalize(&joined);
    let resolved = resolve_existing_prefix(&normalized);

    if is_within_resolved(&base_resolved, &resolved) {
        Ok(resolved)
    } else {
        Err(SecurityError::PathEscape {
            path: candidate.display().to_string(),
        })
    }
}

/// Whether `target` is `base` or lives underneath it.
///
/// A relative `target` is interpreted relative to `base`. Existing path
/// components are canonicalised before the comparison, so symlink escapes are
/// detected here as well. Returns `false` when either path is invalid.
pub fn is_within(base: &Path, target: &Path) -> bool {
    let Ok(base_abs) = absolute_normalized(base) else {
        return false;
    };
    let target_abs = if target.is_absolute() {
        lexical_normalize(target)
    } else {
        lexical_normalize(&base_abs.join(target))
    };
    let base_resolved = resolve_existing_prefix(&base_abs);
    let target_resolved = resolve_existing_prefix(&target_abs);
    is_within_resolved(&base_resolved, &target_resolved)
}

fn absolute_normalized(path: &Path) -> Result<PathBuf, SecurityError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|_| SecurityError::InvalidPath {
                path: path.display().to_string(),
            })?
            .join(path)
    };
    Ok(lexical_normalize(&absolute))
}

/// Remove `.` components and resolve `..` lexically without touching the
/// filesystem. A leading `..` on a relative path is preserved.
pub(crate) fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

/// Canonicalise the longest existing prefix and re-append the rest.
fn resolve_existing_prefix(path: &Path) -> PathBuf {
    let mut probe = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match probe.canonicalize() {
            Ok(mut canonical) => {
                for part in tail.iter().rev() {
                    canonical.push(part);
                }
                return canonical;
            }
            Err(_) => {
                let Some(name) = probe.file_name().map(|n| n.to_os_string()) else {
                    if !probe.pop() {
                        break;
                    }
                    continue;
                };
                tail.push(name);
                if !probe.pop() {
                    break;
                }
            }
        }
    }
    path.to_path_buf()
}

fn is_within_resolved(base: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        let base = base
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        let target = target.to_string_lossy().replace('/', "\\").to_lowercase();
        if base.is_empty() {
            return true;
        }
        target == base || target.starts_with(&format!("{base}\\"))
    }
    #[cfg(not(windows))]
    {
        target.starts_with(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn accepts_nested_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = resolve_within(dir.path(), Path::new("a/b/c.txt")).unwrap();
        assert!(resolved.starts_with(dir.path().canonicalize().unwrap()));
        assert!(resolved.ends_with(Path::new("a").join("b").join("c.txt")));
    }

    #[test]
    fn accepts_existing_file_inside_base() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        fs::write(&file, b"hi").unwrap();
        let resolved = resolve_within(dir.path(), Path::new("notes.txt")).unwrap();
        assert_eq!(resolved, file.canonicalize().unwrap());
    }

    #[test]
    fn rejects_parent_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let err = resolve_within(dir.path(), Path::new("../outside.txt")).unwrap_err();
        assert!(matches!(err, SecurityError::PathEscape { .. }));
    }

    #[test]
    fn rejects_traversal_after_normalisation() {
        let dir = tempfile::tempdir().unwrap();
        let err = resolve_within(dir.path(), Path::new("a/../../outside.txt")).unwrap_err();
        assert!(matches!(err, SecurityError::PathEscape { .. }));
    }

    #[test]
    fn rejects_absolute_path_outside_base() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("file.txt");
        let err = resolve_within(dir.path(), &outside).unwrap_err();
        assert!(matches!(err, SecurityError::PathEscape { .. }));
    }

    #[test]
    fn accepts_absolute_path_inside_base() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.txt");
        let resolved = resolve_within(dir.path(), &inner).unwrap();
        assert!(resolved.starts_with(dir.path().canonicalize().unwrap()));
    }

    #[test]
    fn nonexistent_file_inside_base_resolves() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = resolve_within(dir.path(), Path::new("does/not/exist.txt")).unwrap();
        assert!(resolved.ends_with(Path::new("does").join("not").join("exist.txt")));
    }

    #[test]
    fn is_within_checks_prefix_boundary() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_within(dir.path(), Path::new("child/file.txt")));
        assert!(is_within(dir.path(), dir.path()));
    }

    #[test]
    fn is_within_rejects_sibling_with_shared_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let sibling = PathBuf::from(format!("{}-other", dir.path().display()));
        assert!(!is_within(dir.path(), &sibling));
    }

    #[test]
    fn rejects_symlink_escape() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let link = dir.path().join("escape");

        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_dir(outside.path(), &link).is_ok();
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(outside.path(), &link).is_ok();

        if !created {
            // Symlink creation needs privileges on Windows; skip gracefully.
            eprintln!("skipping symlink test: OS denied symlink creation");
            return;
        }

        let err = resolve_within(dir.path(), Path::new("escape/file.txt")).unwrap_err();
        assert!(matches!(err, SecurityError::PathEscape { .. }));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_case_insensitive() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let upper = PathBuf::from(base.to_string_lossy().to_uppercase());
        assert!(is_within(&base, &upper.join("child.txt")));
    }

    #[test]
    fn dot_components_are_normalised() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = resolve_within(dir.path(), Path::new("./a/./b/../c.txt")).unwrap();
        assert!(resolved.ends_with(Path::new("a").join("c.txt")));
    }
}
