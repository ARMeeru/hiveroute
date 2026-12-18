//! Deterministic repository map and incremental index.
//!
//! [`build_repo_map`] walks a project once, skips dependency/build/VCS
//! directories, ignores very large or binary files, and extracts lightweight
//! symbols per language. [`RepoIndex`] keeps that map up to date: a refresh
//! re-stats every file and only re-reads files whose length or modification
//! time changed.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::{DirEntry, WalkDir};

use crate::error::RepoIndexError;

/// Directories that never contribute to a repository map.
pub const IGNORED_DIRS: [&str; 15] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".hive",
    ".idea",
    ".vscode",
    "coverage",
    "__pycache__",
    "venv",
    ".venv",
    ".next",
    ".gradle",
    ".cache",
];

/// Files larger than this are skipped.
pub const MAX_FILE_BYTES: u64 = 512 * 1024;

/// Maximum symbols kept per file.
pub const MAX_SYMBOLS_PER_FILE: usize = 80;

/// One extracted symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    /// Symbol name.
    pub name: String,
    /// Symbol kind, for example `fn`, `class` or `def`.
    pub kind: String,
    /// 1-based line number.
    pub line: usize,
}

/// One indexed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Root-relative path with forward slashes.
    pub path: String,
    /// Language derived from the extension.
    pub language: String,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Extracted symbols, at most [`MAX_SYMBOLS_PER_FILE`].
    pub symbols: Vec<Symbol>,
}

/// A deterministic snapshot of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMap {
    /// Root the paths are relative to.
    pub root: PathBuf,
    /// Indexed files, sorted by path.
    pub files: Vec<FileEntry>,
    /// Number of indexable files found before `max_files` truncation.
    pub total_files: usize,
    /// Whether `files` was truncated by `max_files`.
    pub truncated: bool,
}

/// Counters returned by [`RepoIndex::refresh`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshStats {
    /// Regular files visited during the walk (ignored directories excluded).
    pub scanned: usize,
    /// Files indexed for the first time.
    pub added: usize,
    /// Files dropped because they disappeared or became unindexable.
    pub removed: usize,
    /// Files re-extracted because their length or modification time changed.
    pub changed: usize,
}

#[derive(Debug, Clone)]
struct CachedFile {
    len: u64,
    modified: Option<SystemTime>,
    entry: FileEntry,
}

/// Incremental repository index.
#[derive(Debug, Clone)]
pub struct RepoIndex {
    root: PathBuf,
    cache: BTreeMap<String, CachedFile>,
    map: RepoMap,
}

impl RepoIndex {
    /// Create an empty index for `root`. Call [`RepoIndex::refresh`] to fill it.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            map: RepoMap {
                root: root.clone(),
                ..RepoMap::default()
            },
            root,
            cache: BTreeMap::new(),
        }
    }

    /// Re-scan the project and update the map.
    ///
    /// Unchanged files are reused without being read again: only their
    /// metadata is compared. Determinism comes from sorting by relative path.
    pub fn refresh(&mut self) -> RefreshStats {
        let paths = walk_project_files(&self.root);
        let mut stats = RefreshStats {
            scanned: paths.len(),
            ..RefreshStats::default()
        };
        let mut next: BTreeMap<String, CachedFile> = BTreeMap::new();

        for path in paths {
            let rel = relative_path(&self.root, &path);
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            let len = metadata.len();
            let modified = metadata.modified().ok();

            if let Some(cached) = self.cache.get(&rel) {
                if cached.len == len && cached.modified == modified {
                    next.insert(rel, cached.clone());
                    continue;
                }
            }

            if let Some(entry) = load_file_entry(&self.root, &path) {
                if self.cache.contains_key(&rel) {
                    stats.changed += 1;
                } else {
                    stats.added += 1;
                }
                next.insert(
                    rel,
                    CachedFile {
                        len,
                        modified,
                        entry,
                    },
                );
            }
        }

        stats.removed = self
            .cache
            .keys()
            .filter(|key| !next.contains_key(*key))
            .count();
        self.cache = next;

        let files: Vec<FileEntry> = self.cache.values().map(|file| file.entry.clone()).collect();
        let total_files = files.len();
        self.map = RepoMap {
            root: self.root.clone(),
            files,
            total_files,
            truncated: false,
        };
        stats
    }

    /// Current map.
    pub fn map(&self) -> &RepoMap {
        &self.map
    }
}

/// Build a repository map for `root`, keeping at most `max_files` files.
///
/// Files are sorted by their forward-slash relative path before truncation, so
/// the result is deterministic. [`RepoMap::total_files`] counts every
/// indexable file, [`RepoMap::truncated`] says whether `max_files` cut it.
pub fn build_repo_map(root: &Path, max_files: usize) -> Result<RepoMap, RepoIndexError> {
    let root_meta = fs::metadata(root)?;
    if !root_meta.is_dir() {
        return Err(RepoIndexError::Io(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            format!("not a directory: {}", root.display()),
        )));
    }

    let mut files: Vec<FileEntry> = walk_project_files(root)
        .iter()
        .filter_map(|path| load_file_entry(root, path))
        .collect();
    let total_files = files.len();
    let truncated = total_files > max_files;
    files.truncate(max_files);

    Ok(RepoMap {
        root: root.to_path_buf(),
        files,
        total_files,
        truncated,
    })
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_ignored_dir(entry: &DirEntry) -> bool {
    entry.depth() > 0
        && entry.file_type().is_dir()
        && entry
            .file_name()
            .to_str()
            .map(|name| IGNORED_DIRS.contains(&name))
            .unwrap_or(false)
}

/// Walk `root`, pruning ignored directories, sorted by relative path.
fn walk_project_files(root: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<(String, PathBuf)> = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !is_ignored_dir(entry))
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            let path = entry.into_path();
            let rel = relative_path(root, &path);
            (rel, path)
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.dedup_by(|a, b| a.0 == b.0);
    entries.into_iter().map(|(_, path)| path).collect()
}

fn is_binary(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return true;
    };
    let mut buffer = [0u8; 8192];
    match file.read(&mut buffer) {
        Ok(read) => buffer[..read].contains(&0),
        Err(_) => true,
    }
}

fn load_file_entry(root: &Path, path: &Path) -> Option<FileEntry> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    if is_binary(path) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let content = String::from_utf8_lossy(&bytes);
    let language = language_for(path);
    let symbols = extract_symbols(language, &content);
    Some(FileEntry {
        path: relative_path(root, path),
        language: language.to_string(),
        size_bytes: metadata.len(),
        symbols,
    })
}

/// Language name for a path, based on its extension.
pub fn language_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("rs") => "rust",
        Some("ts" | "tsx") => "typescript",
        Some("js" | "jsx" | "mjs" | "cjs") => "javascript",
        Some("py") => "python",
        Some("go") => "go",
        Some("cs") => "csharp",
        Some("toml") => "toml",
        Some("json") => "json",
        Some("md" | "markdown") => "markdown",
        _ => "text",
    }
}

fn extract_symbols(language: &str, content: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    if !matches!(
        language,
        "rust" | "typescript" | "javascript" | "python" | "go" | "csharp"
    ) {
        return symbols;
    }
    for (index, line) in content.lines().enumerate() {
        if symbols.len() >= MAX_SYMBOLS_PER_FILE {
            break;
        }
        let line_number = index + 1;
        match language {
            "rust" => extract_rust(line, line_number, &mut symbols),
            "typescript" | "javascript" => extract_ts(line, line_number, &mut symbols),
            "python" => extract_python(line, line_number, &mut symbols),
            "go" => extract_go(line, line_number, &mut symbols),
            "csharp" => extract_csharp(line, line_number, &mut symbols),
            _ => {}
        }
    }
    symbols
}

fn push_symbol(out: &mut Vec<Symbol>, name: impl Into<String>, kind: &str, line: usize) {
    if out.len() >= MAX_SYMBOLS_PER_FILE {
        return;
    }
    let name = name.into();
    if name.is_empty() {
        return;
    }
    out.push(Symbol {
        name,
        kind: kind.to_string(),
        line,
    });
}

fn rust_symbol_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(?:extern\s+"[^"]*"\s+)?(fn|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)"#,
        )
        .expect("valid rust symbol regex")
    })
}

fn rust_impl_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\s*(?:unsafe\s+)?impl\b(.*)$").expect("valid impl regex"))
}

fn extract_rust(line: &str, line_number: usize, out: &mut Vec<Symbol>) {
    if let Some(captures) = rust_impl_regex().captures(line) {
        let rest = captures.get(1).map(|m| m.as_str()).unwrap_or("");
        if let Some(name) = impl_target_name(rest) {
            push_symbol(out, name, "impl", line_number);
        }
        return;
    }
    if let Some(captures) = rust_symbol_regex().captures(line) {
        let kind = captures.get(1).map(|m| m.as_str()).unwrap_or("item");
        let name = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        push_symbol(out, name, kind, line_number);
    }
}

fn impl_target_name(rest: &str) -> Option<String> {
    let mut rest = rest.trim();
    if rest.starts_with('<') {
        let mut depth = 0usize;
        for (index, character) in rest.char_indices() {
            match character {
                '<' => depth += 1,
                '>' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        rest = &rest[index + 1..];
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let rest = rest.trim();
    let target = match rest.split_once(" for ") {
        Some((_, after)) => after.trim(),
        None => rest,
    };
    let target = target.split(" where ").next().unwrap_or(target).trim();
    let token = target
        .split(|c: char| c == '<' || c == '{' || c.is_whitespace())
        .next()?
        .trim();
    let name = token.rsplit("::").next()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn ts_symbol_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:async\s+)?(function\*?|class|interface|type|const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)",
        )
        .expect("valid ts symbol regex")
    })
}

fn extract_ts(line: &str, line_number: usize, out: &mut Vec<Symbol>) {
    if let Some(captures) = ts_symbol_regex().captures(line) {
        let kind = captures.get(1).map(|m| m.as_str()).unwrap_or("item");
        let kind = kind.trim_end_matches('*');
        let name = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        push_symbol(out, name, kind, line_number);
    }
}

fn python_symbol_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^\s*(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)")
            .expect("valid python symbol regex")
    })
}

fn extract_python(line: &str, line_number: usize, out: &mut Vec<Symbol>) {
    if let Some(captures) = python_symbol_regex().captures(line) {
        let kind = captures.get(1).map(|m| m.as_str()).unwrap_or("item");
        let name = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        push_symbol(out, name, kind, line_number);
    }
}

fn go_symbol_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^\s*(func|type)\s+(?:\([^)]*\)\s*)?([A-Za-z_][A-Za-z0-9_]*)")
            .expect("valid go symbol regex")
    })
}

fn extract_go(line: &str, line_number: usize, out: &mut Vec<Symbol>) {
    if let Some(captures) = go_symbol_regex().captures(line) {
        let kind = captures.get(1).map(|m| m.as_str()).unwrap_or("item");
        let name = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        push_symbol(out, name, kind, line_number);
    }
}

fn csharp_symbol_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"^\s*(?:(?:public|private|protected|internal|static|sealed|abstract|partial|readonly|unsafe|new)\s+)*(class|interface|record|struct|enum)\s+([A-Za-z_][A-Za-z0-9_]*)",
        )
        .expect("valid csharp symbol regex")
    })
}

fn extract_csharp(line: &str, line_number: usize, out: &mut Vec<Symbol>) {
    if let Some(captures) = csharp_symbol_regex().captures(line) {
        let kind = captures.get(1).map(|m| m.as_str()).unwrap_or("item");
        let name = captures.get(2).map(|m| m.as_str()).unwrap_or("");
        push_symbol(out, name, kind, line_number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(root: &Path, relative: &str, content: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn write_text(root: &Path, relative: &str, content: &str) {
        write(root, relative, content.as_bytes());
    }

    fn entry<'a>(map: &'a RepoMap, path: &str) -> &'a FileEntry {
        map.files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("missing {path} in {:?}", map.files))
    }

    fn symbol_names(entry: &FileEntry) -> Vec<&str> {
        entry.symbols.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn maps_files_and_extracts_symbols_per_language() {
        let dir = tempfile::tempdir().unwrap();
        write_text(
            dir.path(),
            "src/main.rs",
            "pub struct Config {}\npub enum Mode { A }\npub trait Run {}\nimpl Config {\n    pub async fn load() {}\n}\n",
        );
        write_text(
            dir.path(),
            "web/app.ts",
            "export function boot() {}\nclass App {}\ninterface Props {}\ntype Id = string;\nexport const value = 1;\n",
        );
        write_text(
            dir.path(),
            "web/legacy.js",
            "function old() {}\nconst helper = () => 1;\n",
        );
        write_text(
            dir.path(),
            "py/service.py",
            "class Service:\n    async def run(self):\n        pass\n",
        );
        write_text(
            dir.path(),
            "go/main.go",
            "type Server struct{}\nfunc (s *Server) Start() {}\nfunc main() {}\n",
        );
        write_text(
            dir.path(),
            "cs/Program.cs",
            "public class Program {}\npublic interface IRun {}\npublic sealed record Job(int Id);\n",
        );

        let map = build_repo_map(dir.path(), usize::MAX).unwrap();
        assert_eq!(map.total_files, 6);
        assert!(!map.truncated);

        let rust = entry(&map, "src/main.rs");
        assert_eq!(rust.language, "rust");
        let names = symbol_names(rust);
        assert!(names.contains(&"Config"));
        assert!(names.contains(&"Mode"));
        assert!(names.contains(&"Run"));
        assert!(names.contains(&"load"));
        assert!(rust.symbols.iter().any(|s| s.kind == "impl"));
        assert!(rust.symbols.iter().any(|s| s.line == 5));

        let ts = entry(&map, "web/app.ts");
        assert_eq!(ts.language, "typescript");
        let names = symbol_names(ts);
        for expected in ["boot", "App", "Props", "Id", "value"] {
            assert!(names.contains(&expected), "missing {expected}: {names:?}");
        }

        let js = entry(&map, "web/legacy.js");
        assert_eq!(js.language, "javascript");
        assert!(symbol_names(js).contains(&"old"));
        assert!(symbol_names(js).contains(&"helper"));

        let python = entry(&map, "py/service.py");
        assert_eq!(python.language, "python");
        assert_eq!(symbol_names(python), vec!["Service", "run"]);

        let go = entry(&map, "go/main.go");
        assert_eq!(go.language, "go");
        let names = symbol_names(go);
        assert!(names.contains(&"Server"));
        assert!(names.contains(&"Start"));
        assert!(names.contains(&"main"));

        let csharp = entry(&map, "cs/Program.cs");
        assert_eq!(csharp.language, "csharp");
        let names = symbol_names(csharp);
        assert!(names.contains(&"Program"));
        assert!(names.contains(&"IRun"));
        assert!(names.contains(&"Job"));
    }

    #[test]
    fn paths_are_forward_slashed_and_sorted() {
        let dir = tempfile::tempdir().unwrap();
        write_text(dir.path(), "b/z.rs", "fn z() {}");
        write_text(dir.path(), "a/y.rs", "fn y() {}");
        write_text(dir.path(), "a/x.rs", "fn x() {}");
        let map = build_repo_map(dir.path(), usize::MAX).unwrap();
        let paths: Vec<&str> = map.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["a/x.rs", "a/y.rs", "b/z.rs"]);
        assert!(!paths.iter().any(|p| p.contains('\\')));
    }

    #[test]
    fn ignored_directories_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        write_text(dir.path(), "src/keep.rs", "fn keep() {}");
        for ignored in [
            "node_modules",
            "target",
            "dist",
            "build",
            ".git",
            ".hive",
            "__pycache__",
        ] {
            write_text(dir.path(), &format!("{ignored}/skip.rs"), "fn skip() {}");
        }
        let map = build_repo_map(dir.path(), usize::MAX).unwrap();
        assert_eq!(map.files.len(), 1);
        assert_eq!(map.files[0].path, "src/keep.rs");
    }

    #[test]
    fn binary_and_oversized_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "bin.dat", b"abc\0def");
        write(
            dir.path(),
            "huge.rs",
            &vec![b'a'; (MAX_FILE_BYTES as usize) + 1],
        );
        write_text(dir.path(), "ok.rs", "fn ok() {}");
        let map = build_repo_map(dir.path(), usize::MAX).unwrap();
        assert_eq!(map.files.len(), 1);
        assert_eq!(map.files[0].path, "ok.rs");
    }

    #[test]
    fn max_files_truncates_after_sorting() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["c.rs", "a.rs", "b.rs"] {
            write_text(dir.path(), name, "fn f() {}");
        }
        let map = build_repo_map(dir.path(), 2).unwrap();
        assert_eq!(map.total_files, 3);
        assert!(map.truncated);
        assert_eq!(map.files.len(), 2);
        assert_eq!(map.files[0].path, "a.rs");
        assert_eq!(map.files[1].path, "b.rs");
    }

    #[test]
    fn symbol_limit_is_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let source: String = (0..200).map(|i| format!("fn f{i}() {{}}\n")).collect();
        write_text(dir.path(), "many.rs", &source);
        let map = build_repo_map(dir.path(), usize::MAX).unwrap();
        assert_eq!(map.files[0].symbols.len(), MAX_SYMBOLS_PER_FILE);
    }

    #[test]
    fn missing_root_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        assert!(build_repo_map(&missing, 10).is_err());
    }

    #[test]
    fn refresh_tracks_added_modified_and_removed_files() {
        let dir = tempfile::tempdir().unwrap();
        write_text(dir.path(), "src/a.rs", "fn alpha() {}");
        write_text(dir.path(), "src/b.ts", "function bee() {}");

        let mut index = RepoIndex::new(dir.path());
        let first = index.refresh();
        assert_eq!(first.scanned, 2);
        assert_eq!(first.added, 2);
        assert_eq!(first.removed, 0);
        assert_eq!(first.changed, 0);
        assert_eq!(index.map().files.len(), 2);

        // Nothing changed: metadata only, no re-extraction.
        let second = index.refresh();
        assert_eq!(second.scanned, 2);
        assert_eq!(second.added, 0);
        assert_eq!(second.removed, 0);
        assert_eq!(second.changed, 0);

        // Modify with a different length so mtime/len detection is reliable.
        write_text(dir.path(), "src/a.rs", "fn alpha() {}\nfn beta() {}");
        let third = index.refresh();
        assert_eq!(third.changed, 1);
        assert_eq!(third.added, 0);
        assert_eq!(third.removed, 0);
        let a = index
            .map()
            .files
            .iter()
            .find(|f| f.path == "src/a.rs")
            .unwrap();
        assert!(symbol_names(a).contains(&"beta"));

        // Add one, remove another.
        write_text(dir.path(), "src/c.py", "def see(): pass");
        fs::remove_file(dir.path().join("src/b.ts")).unwrap();
        let fourth = index.refresh();
        assert_eq!(fourth.scanned, 2);
        assert_eq!(fourth.added, 1);
        assert_eq!(fourth.removed, 1);
        assert_eq!(fourth.changed, 0);
        let paths: Vec<&str> = index.map().files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["src/a.rs", "src/c.py"]);
    }

    #[test]
    fn refresh_skips_binary_and_large_files() {
        let dir = tempfile::tempdir().unwrap();
        write_text(dir.path(), "ok.rs", "fn ok() {}");
        write(dir.path(), "bin.dat", b"x\0y");
        write(
            dir.path(),
            "huge.rs",
            &vec![b'a'; (MAX_FILE_BYTES as usize) + 1],
        );
        let mut index = RepoIndex::new(dir.path());
        let stats = index.refresh();
        assert_eq!(stats.scanned, 3);
        assert_eq!(stats.added, 1);
        assert_eq!(index.map().files.len(), 1);
        assert_eq!(index.map().files[0].path, "ok.rs");
    }

    #[test]
    fn refresh_ignores_ignored_directories() {
        let dir = tempfile::tempdir().unwrap();
        write_text(dir.path(), "src/a.rs", "fn a() {}");
        write_text(dir.path(), "target/generated.rs", "fn g() {}");
        let mut index = RepoIndex::new(dir.path());
        let stats = index.refresh();
        assert_eq!(stats.scanned, 1);
        assert_eq!(index.map().files.len(), 1);
    }
}
