//! Mention parsing and resolution.
//!
//! A mention is a compact reference the user (or a model) writes in a prompt:
//!
//! ```text
//! @src/lib.rs            a file
//! @"path with spaces"    a quoted file path
//! @folder:src/components a folder
//! @git:diff  @git:branch repository metadata
//! @url:https://example.com/page
//! @thread:abc123         a conversation thread
//! #task-123  #123        a task reference
//! ```
//!
//! [`parse_mentions`] only recognises the syntax; it never touches the
//! filesystem. Emails (`foo@bar.com`), escaped mentions (`\@file`) and mentions
//! inside markdown code spans are ignored.
//!
//! [`resolve_mentions`] then validates every path (relative only, no drive
//! letters, no `..`, no NUL) and asks a [`MentionResolver`] for the content.
//! Resolved blocks are marked [`ContextBlock::untrusted`] for anything that
//! comes from a file, folder, URL or thread; git metadata is trusted.
//!
//! [`LocalResolver`] is the filesystem/process implementation used by the CLI.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::RepoIndexError;

/// A parsed mention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mention {
    /// A file path, for example `@src/lib.rs`.
    File { path: String },
    /// A folder, for example `@folder:src/components`.
    Folder { path: String },
    /// `@git:diff`.
    GitDiff,
    /// `@git:branch`.
    GitBranch,
    /// `@url:https://...`.
    Url { url: String },
    /// `@thread:abc123`.
    Thread { id: String },
    /// `#task-123` or `#123`.
    Task { id: String },
}

impl std::fmt::Display for Mention {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File { path } => write!(f, "@{}", quote_if_needed(path)),
            Self::Folder { path } => write!(f, "@folder:{path}"),
            Self::GitDiff => f.write_str("@git:diff"),
            Self::GitBranch => f.write_str("@git:branch"),
            Self::Url { url } => write!(f, "@url:{url}"),
            Self::Thread { id } => write!(f, "@thread:{id}"),
            Self::Task { id } => write!(f, "#{id}"),
        }
    }
}

fn quote_if_needed(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// Parse every mention in `input`, in source order.
///
/// Duplicates are preserved. Invalid fragments are skipped rather than
/// reported; resolution reports errors for mentions that parsed but cannot be
/// satisfied.
pub fn parse_mentions(input: &str) -> Vec<Mention> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() && matches!(bytes[i + 1], b'@' | b'#') => i += 2,
            b'`' => i = skip_code_span(input, i),
            b'@' => {
                if previous_is_word_like(bytes, i) {
                    i += 1;
                } else {
                    i = parse_at(input, i, &mut out);
                }
            }
            b'#' => i = parse_task(input, i, &mut out),
            _ => i += 1,
        }
    }
    out
}

fn previous_is_word_like(bytes: &[u8], index: usize) -> bool {
    if index == 0 {
        return false;
    }
    let previous = bytes[index - 1];
    previous.is_ascii_alphanumeric() || matches!(previous, b'.' | b'_' | b'%' | b'+' | b'-')
}

/// Skip a markdown code span or fenced block starting at `start`.
fn skip_code_span(input: &str, start: usize) -> usize {
    let bytes = input.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i] == b'`' {
        i += 1;
    }
    let ticks = i - start;
    let mut j = i;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let run_start = j;
            while j < bytes.len() && bytes[j] == b'`' {
                j += 1;
            }
            if j - run_start >= ticks {
                return j;
            }
        } else {
            j += 1;
        }
    }
    // Unmatched opener: only skip the backticks themselves.
    i
}

fn is_token_end(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'`' | b'"')
}

fn parse_at(input: &str, index: usize, out: &mut Vec<Mention>) -> usize {
    let bytes = input.as_bytes();
    let mut j = index + 1;
    if j >= bytes.len() {
        return j;
    }

    if bytes[j] == b'"' {
        let start = j + 1;
        let mut k = start;
        while k < bytes.len() && bytes[k] != b'"' {
            k += 1;
        }
        if k >= bytes.len() {
            return j + 1;
        }
        let path = input[start..k].trim();
        if !path.is_empty() {
            out.push(Mention::File {
                path: path.to_string(),
            });
        }
        return k + 1;
    }

    let start = j;
    while j < bytes.len() && !is_token_end(bytes[j]) {
        j += 1;
    }
    let token = &input[start..j];
    if !token.is_empty() {
        parse_at_token(token, out);
    }
    j
}

fn parse_at_token(token: &str, out: &mut Vec<Mention>) {
    // Bare paths swallow trailing prose punctuation; URLs keep it because a
    // trailing `/`, `?` or `.` can be part of the URL.
    let trimmed = token.trim_end_matches([',', '.', ';', ':', ')']);

    if let Some(rest) = trimmed.strip_prefix("folder:") {
        if !rest.is_empty() {
            out.push(Mention::Folder {
                path: rest.to_string(),
            });
        }
    } else if trimmed == "git:diff" {
        out.push(Mention::GitDiff);
    } else if trimmed == "git:branch" {
        out.push(Mention::GitBranch);
    } else if let Some(url) = token.strip_prefix("url:") {
        if !url.is_empty() {
            out.push(Mention::Url {
                url: url.to_string(),
            });
        }
    } else if let Some(id) = trimmed.strip_prefix("thread:") {
        if !id.is_empty() {
            out.push(Mention::Thread { id: id.to_string() });
        }
    } else if !trimmed.is_empty() {
        out.push(Mention::File {
            path: trimmed.to_string(),
        });
    }
}

fn parse_task(input: &str, index: usize, out: &mut Vec<Mention>) -> usize {
    let bytes = input.as_bytes();
    if index > 0 {
        let previous = bytes[index - 1];
        if previous.is_ascii_alphanumeric() || matches!(previous, b'_' | b'-') {
            return index + 1;
        }
    }
    let mut j = index + 1;
    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'-' | b'_')) {
        j += 1;
    }
    let token = &input[index + 1..j];
    let valid = match token.strip_prefix("task-") {
        Some(rest) => !rest.is_empty(),
        None => !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()),
    };
    if valid {
        out.push(Mention::Task {
            id: token.to_string(),
        });
    }
    j
}

/// Supplies content for parsed mentions.
///
/// Paths passed here are still untrusted. Implementations must resolve them
/// against their own root and reject anything that escapes it.
pub trait MentionResolver {
    /// Read a project-relative file.
    fn read_file(&self, rel_path: &str) -> Result<String, RepoIndexError>;
    /// List at most `max_files` project-relative files under a folder.
    fn read_folder(&self, rel_path: &str, max_files: usize) -> Result<Vec<String>, RepoIndexError>;
    /// `git diff` for the repository at `root`.
    fn git_diff(&self, root: &Path) -> Result<String, RepoIndexError>;
    /// Current branch name for the repository at `root`.
    fn git_branch(&self, root: &Path) -> Result<String, RepoIndexError>;
    /// Fetch an `http`/`https` URL.
    fn read_url(&self, url: &str) -> Result<String, RepoIndexError>;
    /// Read a conversation thread by id.
    fn read_thread(&self, id: &str) -> Result<String, RepoIndexError>;
}

/// One resolved mention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBlock {
    /// Stable source label, for example `file:src/lib.rs` or `git:diff`.
    pub source: String,
    /// Resolved text.
    pub content: String,
    /// Whether the content is untrusted data (files, folders, URLs, threads).
    pub untrusted: bool,
}

/// All blocks produced from one input string.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedContext {
    /// Blocks in mention order. Task mentions produce no block.
    pub blocks: Vec<ContextBlock>,
}

/// Caps applied while resolving mentions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveLimits {
    /// Maximum bytes kept from one file.
    pub max_file_bytes: usize,
    /// Maximum files listed for one folder.
    pub max_folder_entries: usize,
    /// Maximum bytes kept from one URL response.
    pub max_url_bytes: usize,
}

impl Default for ResolveLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 200_000,
            max_folder_entries: 100,
            max_url_bytes: 100_000,
        }
    }
}

/// Resolve every mention in `input`.
///
/// Task mentions are deliberately skipped: the caller attaches the task
/// itself. Oversized file and URL content is truncated with a
/// `[truncated]` marker; folder listings honour
/// [`ResolveLimits::max_folder_entries`].
pub fn resolve_mentions(
    input: &str,
    project_root: &Path,
    resolver: &dyn MentionResolver,
    limits: &ResolveLimits,
) -> Result<ResolvedContext, RepoIndexError> {
    let mut blocks = Vec::new();

    for mention in parse_mentions(input) {
        match &mention {
            Mention::Task { .. } => {}
            Mention::File { path } => {
                validate_mention_path(&mention, path)?;
                let content = resolver
                    .read_file(path)
                    .map_err(|error| unresolved(&mention, error))?;
                blocks.push(ContextBlock {
                    source: format!("file:{path}"),
                    content: cap_content(&content, limits.max_file_bytes),
                    untrusted: true,
                });
            }
            Mention::Folder { path } => {
                validate_mention_path(&mention, path)?;
                let entries = resolver
                    .read_folder(path, limits.max_folder_entries)
                    .map_err(|error| unresolved(&mention, error))?;
                let mut content = String::new();
                for entry in entries {
                    let file_content = resolver
                        .read_file(&entry)
                        .map_err(|error| unresolved(&mention, error))?;
                    if !content.is_empty() {
                        content.push('\n');
                    }
                    content.push_str(&format!("### {entry}\n"));
                    content.push_str(&cap_content(&file_content, limits.max_file_bytes));
                    if !content.ends_with('\n') {
                        content.push('\n');
                    }
                }
                blocks.push(ContextBlock {
                    source: format!("folder:{path}"),
                    content,
                    untrusted: true,
                });
            }
            Mention::GitDiff => {
                let content = resolver
                    .git_diff(project_root)
                    .map_err(|error| unresolved(&mention, error))?;
                blocks.push(ContextBlock {
                    source: "git:diff".to_string(),
                    content,
                    untrusted: false,
                });
            }
            Mention::GitBranch => {
                let content = resolver
                    .git_branch(project_root)
                    .map_err(|error| unresolved(&mention, error))?;
                blocks.push(ContextBlock {
                    source: "git:branch".to_string(),
                    content,
                    untrusted: false,
                });
            }
            Mention::Url { url } => {
                validate_url(url).map_err(|reason| RepoIndexError::InvalidMention {
                    mention: mention.to_string(),
                    reason,
                })?;
                let content = resolver
                    .read_url(url)
                    .map_err(|error| unresolved(&mention, error))?;
                blocks.push(ContextBlock {
                    source: format!("url:{url}"),
                    content: cap_content(&content, limits.max_url_bytes),
                    untrusted: true,
                });
            }
            Mention::Thread { id } => {
                let content = resolver
                    .read_thread(id)
                    .map_err(|error| unresolved(&mention, error))?;
                blocks.push(ContextBlock {
                    source: format!("thread:{id}"),
                    content,
                    untrusted: true,
                });
            }
        }
    }

    Ok(ResolvedContext { blocks })
}

fn validate_mention_path(mention: &Mention, path: &str) -> Result<(), RepoIndexError> {
    validate_relative_path(path).map_err(|reason| RepoIndexError::InvalidMention {
        mention: mention.to_string(),
        reason,
    })
}

fn unresolved(mention: &Mention, error: RepoIndexError) -> RepoIndexError {
    RepoIndexError::UnresolvedMention {
        mention: mention.to_string(),
        reason: error.to_string(),
    }
}

fn cap_content(content: &str, max_bytes: usize) -> String {
    if content.len() <= max_bytes {
        return content.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !content.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = content[..end].to_string();
    out.push_str("\n… [truncated]");
    out
}

/// Reject absolute paths, drive letters, `..` components and NUL bytes.
///
/// Backslashes and forward slashes are both treated as separators so the check
/// behaves the same on Windows and Unix.
pub fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path is empty".to_string());
    }
    if path.contains('\0') {
        return Err("path contains NUL".to_string());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err("absolute paths are not allowed".to_string());
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err("drive-letter paths are not allowed".to_string());
    }
    if path.split(['/', '\\']).any(|component| component == "..") {
        return Err("parent traversal is not allowed".to_string());
    }
    Ok(())
}

/// Accept only absolute `http`/`https` URLs with a host.
pub fn validate_url(url: &str) -> Result<(), String> {
    let lower = url.to_ascii_lowercase();
    let rest = if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else if let Some(rest) = lower.strip_prefix("http://") {
        rest
    } else {
        return Err("only http and https URLs are allowed".to_string());
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err("URL is missing a host".to_string());
    }
    Ok(())
}

/// Filesystem, `git` and HTTP implementation of [`MentionResolver`].
///
/// Paths are resolved under [`LocalResolver::root`] and canonicalised before
/// use, so symlinks and Windows junctions cannot escape the project. URL reads
/// use a short timeout and a fixed response cap. Thread resolution is not
/// available here and returns [`RepoIndexError::Unsupported`].
#[derive(Debug, Clone)]
pub struct LocalResolver {
    /// Project root every relative path is resolved against.
    pub root: PathBuf,
}

const MAX_URL_BYTES: usize = 100_000;
const URL_TIMEOUT: Duration = Duration::from_secs(10);

impl LocalResolver {
    /// Create a resolver rooted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl MentionResolver for LocalResolver {
    fn read_file(&self, rel_path: &str) -> Result<String, RepoIndexError> {
        let path = self.contained(rel_path)?;
        if !path.is_file() {
            return Err(RepoIndexError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("not a file: {rel_path}"),
            )));
        }
        let bytes = fs::read(&path)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_folder(&self, rel_path: &str, max_files: usize) -> Result<Vec<String>, RepoIndexError> {
        let dir = self.contained(rel_path)?;
        if !dir.is_dir() {
            return Err(RepoIndexError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("not a directory: {rel_path}"),
            )));
        }
        let root = self.root.canonicalize()?;
        let mut files: Vec<String> = WalkDir::new(&dir)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| {
                entry
                    .path()
                    .strip_prefix(&root)
                    .ok()
                    .map(|path| path.to_string_lossy().replace('\\', "/"))
            })
            .collect();
        files.sort();
        files.truncate(max_files);
        Ok(files)
    }

    fn git_diff(&self, root: &Path) -> Result<String, RepoIndexError> {
        git_output(root, &["diff", "--no-color"])
    }

    fn git_branch(&self, root: &Path) -> Result<String, RepoIndexError> {
        git_output(root, &["rev-parse", "--abbrev-ref", "HEAD"])
    }

    fn read_url(&self, url: &str) -> Result<String, RepoIndexError> {
        validate_url(url).map_err(|reason| RepoIndexError::InvalidUrl {
            url: url.to_string(),
            reason,
        })?;
        let agent = ureq::AgentBuilder::new().timeout(URL_TIMEOUT).build();
        let response = agent
            .get(url)
            .call()
            .map_err(|error| RepoIndexError::Http {
                url: url.to_string(),
                message: error.to_string(),
            })?;
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(MAX_URL_BYTES as u64)
            .read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_thread(&self, _id: &str) -> Result<String, RepoIndexError> {
        Err(RepoIndexError::Unsupported(
            "thread resolution is not available in LocalResolver".to_string(),
        ))
    }
}

impl LocalResolver {
    fn contained(&self, rel_path: &str) -> Result<PathBuf, RepoIndexError> {
        validate_relative_path(rel_path).map_err(|reason| RepoIndexError::InvalidPath {
            path: rel_path.to_string(),
            reason,
        })?;
        let root = self.root.canonicalize()?;
        let target = self.root.join(rel_path).canonicalize()?;
        if !path_is_within(&target, &root) {
            return Err(RepoIndexError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path escapes the project root".to_string(),
            });
        }
        Ok(target)
    }
}

fn path_is_within(target: &Path, base: &Path) -> bool {
    #[cfg(windows)]
    {
        let base = base
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        let target = target.to_string_lossy().replace('/', "\\").to_lowercase();
        target == base || target.starts_with(&format!("{base}\\"))
    }
    #[cfg(not(windows))]
    {
        target.starts_with(base)
    }
}

fn git_output(root: &Path, args: &[&str]) -> Result<String, RepoIndexError> {
    let command_line = format!("git {}", args.join(" "));
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| RepoIndexError::Command {
            command: command_line.clone(),
            message: error.to_string(),
        })?;
    if !output.status.success() {
        return Err(RepoIndexError::Command {
            command: command_line,
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::BTreeMap;

    // ----- parsing ---------------------------------------------------------

    #[test]
    fn parses_plain_and_quoted_files() {
        assert_eq!(
            parse_mentions("look at @src/lib.rs and @path/to/file.rs"),
            vec![
                Mention::File {
                    path: "src/lib.rs".into()
                },
                Mention::File {
                    path: "path/to/file.rs".into()
                },
            ]
        );
        assert_eq!(
            parse_mentions(r#"open @"path with spaces/file.rs" please"#),
            vec![Mention::File {
                path: "path with spaces/file.rs".into()
            }]
        );
    }

    #[test]
    fn parses_every_prefixed_form() {
        let input = "@folder:src/components @git:diff @git:branch \
                     @url:https://example.com/x @thread:abc123 #task-123 #123";
        assert_eq!(
            parse_mentions(input),
            vec![
                Mention::Folder {
                    path: "src/components".into()
                },
                Mention::GitDiff,
                Mention::GitBranch,
                Mention::Url {
                    url: "https://example.com/x".into()
                },
                Mention::Thread {
                    id: "abc123".into()
                },
                Mention::Task {
                    id: "task-123".into()
                },
                Mention::Task { id: "123".into() },
            ]
        );
    }

    #[test]
    fn preserves_order_and_duplicates() {
        let mentions = parse_mentions("@b.rs @a.rs @b.rs");
        assert_eq!(mentions.len(), 3);
        assert_eq!(
            mentions[0],
            Mention::File {
                path: "b.rs".into()
            }
        );
        assert_eq!(
            mentions[2],
            Mention::File {
                path: "b.rs".into()
            }
        );
    }

    #[test]
    fn ignores_emails() {
        assert!(parse_mentions("mail foo@bar.com or john.doe@example.org").is_empty());
        // A leading @ that is not part of a word still parses.
        assert_eq!(parse_mentions("(@a.rs)").len(), 1);
    }

    #[test]
    fn ignores_escaped_mentions() {
        assert!(parse_mentions(r"\@src/lib.rs and \#123").is_empty());
        assert_eq!(
            parse_mentions(r"\@ignored @kept.rs"),
            vec![Mention::File {
                path: "kept.rs".into()
            }]
        );
    }

    #[test]
    fn ignores_mentions_in_code_spans_and_fences() {
        assert!(parse_mentions("`@file.rs`").is_empty());
        assert!(parse_mentions("```\n@file.rs\n```").is_empty());
        assert_eq!(
            parse_mentions("`@no.rs` then @yes.rs"),
            vec![Mention::File {
                path: "yes.rs".into()
            }]
        );
    }

    #[test]
    fn trims_trailing_punctuation_from_paths() {
        assert_eq!(
            parse_mentions("see @src/lib.rs, @a/b. @c/d; @e/f: @g/h)"),
            vec![
                Mention::File {
                    path: "src/lib.rs".into()
                },
                Mention::File { path: "a/b".into() },
                Mention::File { path: "c/d".into() },
                Mention::File { path: "e/f".into() },
                Mention::File { path: "g/h".into() },
            ]
        );
    }

    #[test]
    fn does_not_trim_url_punctuation() {
        assert_eq!(
            parse_mentions("@url:https://example.com/a?b=1"),
            vec![Mention::Url {
                url: "https://example.com/a?b=1".into()
            }]
        );
    }

    #[test]
    fn ignores_bare_at_and_hash_headings() {
        assert!(parse_mentions("@ # Heading #FFFFFF").is_empty());
    }

    #[test]
    fn mention_serde_is_internally_tagged() {
        let value = serde_json::to_value(Mention::GitDiff).unwrap();
        assert_eq!(value, serde_json::json!({"kind": "git_diff"}));
        let value = serde_json::to_value(Mention::File {
            path: "a.rs".into(),
        })
        .unwrap();
        assert_eq!(value, serde_json::json!({"kind": "file", "path": "a.rs"}));
        let roundtrip: Mention = serde_json::from_value(value).unwrap();
        assert_eq!(
            roundtrip,
            Mention::File {
                path: "a.rs".into()
            }
        );
    }

    #[test]
    fn display_roundtrips_through_the_parser() {
        let mentions = vec![
            Mention::File {
                path: "a b/c.rs".into(),
            },
            Mention::Folder { path: "src".into() },
            Mention::GitDiff,
            Mention::GitBranch,
            Mention::Url {
                url: "https://example.com".into(),
            },
            Mention::Thread { id: "t1".into() },
            Mention::Task { id: "7".into() },
        ];
        let rendered = mentions
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(parse_mentions(&rendered), mentions);
    }

    // ----- resolution ------------------------------------------------------

    #[derive(Default)]
    struct FakeResolver {
        files: BTreeMap<String, String>,
        folders: BTreeMap<String, Vec<String>>,
        diff: String,
        branch: String,
        urls: BTreeMap<String, String>,
        threads: BTreeMap<String, String>,
        folder_limit: Cell<Option<usize>>,
    }

    impl MentionResolver for FakeResolver {
        fn read_file(&self, rel_path: &str) -> Result<String, RepoIndexError> {
            self.files
                .get(rel_path)
                .cloned()
                .ok_or_else(|| RepoIndexError::Unsupported(format!("no file {rel_path}")))
        }

        fn read_folder(
            &self,
            rel_path: &str,
            max_files: usize,
        ) -> Result<Vec<String>, RepoIndexError> {
            self.folder_limit.set(Some(max_files));
            Ok(self
                .folders
                .get(rel_path)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .take(max_files)
                .collect())
        }

        fn git_diff(&self, _root: &Path) -> Result<String, RepoIndexError> {
            Ok(self.diff.clone())
        }

        fn git_branch(&self, _root: &Path) -> Result<String, RepoIndexError> {
            Ok(self.branch.clone())
        }

        fn read_url(&self, url: &str) -> Result<String, RepoIndexError> {
            self.urls
                .get(url)
                .cloned()
                .ok_or_else(|| RepoIndexError::Unsupported(format!("no url {url}")))
        }

        fn read_thread(&self, id: &str) -> Result<String, RepoIndexError> {
            self.threads
                .get(id)
                .cloned()
                .ok_or_else(|| RepoIndexError::Unsupported(format!("no thread {id}")))
        }
    }

    fn fake() -> FakeResolver {
        let mut files = BTreeMap::new();
        files.insert("src/lib.rs".to_string(), "pub fn lib() {}".to_string());
        files.insert("src/a.rs".to_string(), "fn a() {}".to_string());
        files.insert("src/b.rs".to_string(), "fn b() {}".to_string());
        let mut folders = BTreeMap::new();
        folders.insert(
            "src".to_string(),
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()],
        );
        let mut urls = BTreeMap::new();
        urls.insert("https://example.com/x".to_string(), "page".to_string());
        let mut threads = BTreeMap::new();
        threads.insert("abc".to_string(), "thread body".to_string());
        FakeResolver {
            files,
            folders,
            diff: "diff --git".to_string(),
            branch: "main".to_string(),
            urls,
            threads,
            folder_limit: Cell::new(None),
        }
    }

    #[test]
    fn resolves_all_mention_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let input = "@src/lib.rs @folder:src @git:diff @git:branch \
                     @url:https://example.com/x @thread:abc #task-1";
        let resolved =
            resolve_mentions(input, dir.path(), &resolver, &ResolveLimits::default()).unwrap();
        let sources: Vec<&str> = resolved
            .blocks
            .iter()
            .map(|block| block.source.as_str())
            .collect();
        assert_eq!(
            sources,
            vec![
                "file:src/lib.rs",
                "folder:src",
                "git:diff",
                "git:branch",
                "url:https://example.com/x",
                "thread:abc",
            ]
        );
        assert_eq!(resolved.blocks[0].content, "pub fn lib() {}");
        assert!(resolved.blocks[1].content.contains("### src/a.rs"));
        assert!(resolved.blocks[1].content.contains("### src/b.rs"));
        assert_eq!(resolved.blocks[2].content, "diff --git");
        assert_eq!(resolved.blocks[3].content, "main");
    }

    #[test]
    fn file_folder_url_and_thread_are_untrusted_git_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let resolved = resolve_mentions(
            "@src/lib.rs @folder:src @git:diff @git:branch @url:https://example.com/x @thread:abc",
            dir.path(),
            &resolver,
            &ResolveLimits::default(),
        )
        .unwrap();
        let flags: Vec<bool> = resolved.blocks.iter().map(|b| b.untrusted).collect();
        assert_eq!(flags, vec![true, true, false, false, true, true]);
    }

    #[test]
    fn task_mentions_produce_no_block() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let resolved = resolve_mentions(
            "#123 only",
            dir.path(),
            &resolver,
            &ResolveLimits::default(),
        )
        .unwrap();
        assert!(resolved.blocks.is_empty());
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        for input in ["@../secret", "@/etc/passwd", "@C:/Windows/win.ini"] {
            let error = resolve_mentions(input, dir.path(), &resolver, &ResolveLimits::default())
                .unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("invalid mention"),
                "unexpected error for {input}: {message}"
            );
        }
    }

    #[test]
    fn rejects_nul_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let error = resolve_mentions("@a\0b", dir.path(), &resolver, &ResolveLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains("NUL"));
    }

    #[test]
    fn rejects_non_http_urls() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let error = resolve_mentions(
            "@url:ftp://example.com",
            dir.path(),
            &resolver,
            &ResolveLimits::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("http"));
    }

    #[test]
    fn unresolved_mention_is_reported_with_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let error = resolve_mentions(
            "@missing.rs",
            dir.path(),
            &resolver,
            &ResolveLimits::default(),
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("@missing.rs"), "{message}");
        assert!(message.contains("unresolved"), "{message}");
    }

    #[test]
    fn file_content_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let limits = ResolveLimits {
            max_file_bytes: 4,
            ..ResolveLimits::default()
        };
        let resolved = resolve_mentions("@src/lib.rs", dir.path(), &resolver, &limits).unwrap();
        assert!(resolved.blocks[0].content.starts_with("pub "));
        assert!(resolved.blocks[0].content.contains("[truncated]"));
    }

    #[test]
    fn folder_limit_is_passed_to_the_resolver() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = fake();
        let limits = ResolveLimits {
            max_folder_entries: 1,
            ..ResolveLimits::default()
        };
        let resolved = resolve_mentions("@folder:src", dir.path(), &resolver, &limits).unwrap();
        assert_eq!(resolver.folder_limit.get(), Some(1));
        assert!(resolved.blocks[0].content.contains("### src/a.rs"));
        assert!(!resolved.blocks[0].content.contains("### src/b.rs"));
    }

    #[test]
    fn default_limits_match_the_documented_values() {
        let limits = ResolveLimits::default();
        assert_eq!(limits.max_file_bytes, 200_000);
        assert_eq!(limits.max_folder_entries, 100);
        assert_eq!(limits.max_url_bytes, 100_000);
    }

    // ----- LocalResolver ---------------------------------------------------

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn local_resolver_reads_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/b.rs", "b");
        write(dir.path(), "src/a.rs", "a");
        write(dir.path(), "src/nested/c.rs", "c");
        let resolver = LocalResolver::new(dir.path());

        assert_eq!(resolver.read_file("src/a.rs").unwrap(), "a");
        let files = resolver.read_folder("src", 2).unwrap();
        assert_eq!(files.len(), 2);
        // Sorted, forward slashes, relative to the root.
        assert_eq!(files[0], "src/a.rs");
        assert_eq!(files[1], "src/b.rs");
    }

    #[test]
    fn local_resolver_rejects_escapes() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "inside.txt", "x");
        let resolver = LocalResolver::new(dir.path());
        assert!(resolver.read_file("../outside.txt").is_err());
        assert!(resolver.read_file("C:/Windows/win.ini").is_err());
        assert!(resolver.read_file("missing.txt").is_err());
    }

    #[test]
    fn local_resolver_thread_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = LocalResolver::new(dir.path());
        assert!(matches!(
            resolver.read_thread("x"),
            Err(RepoIndexError::Unsupported(_))
        ));
    }

    #[test]
    fn local_resolver_rejects_bad_url_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = LocalResolver::new(dir.path());
        assert!(matches!(
            resolver.read_url("ftp://example.com"),
            Err(RepoIndexError::InvalidUrl { .. })
        ));
    }

    #[test]
    fn local_resolver_git_fails_outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = LocalResolver::new(dir.path());
        // No network and no repository: git must report an error, not hang.
        assert!(resolver.git_diff(dir.path()).is_err());
        assert!(resolver.git_branch(dir.path()).is_err());
    }
}
