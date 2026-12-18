//! Project instruction loading.
//!
//! Only three files are read, and only from the project root:
//!
//! 1. `.hive/instructions.md` ([`InstructionKind::Hive`], highest precedence)
//! 2. `AGENTS.md` ([`InstructionKind::Agents`])
//! 3. `CLAUDE.md` ([`InstructionKind::Claude`], lowest precedence)
//!
//! Missing, unreadable, empty and whitespace-only files are ignored. The
//! [`InstructionSet::effective`] text concatenates every file that was found in
//! precedence order, each under a markdown header that names the source and its
//! precedence. [`InstructionSet::authoritative`] is the kind of the
//! highest-precedence file that was found.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Which instruction file a source came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstructionKind {
    /// `.hive/instructions.md`, the highest precedence.
    Hive,
    /// `AGENTS.md`.
    Agents,
    /// `CLAUDE.md`, the lowest precedence.
    Claude,
}

impl InstructionKind {
    /// Relative path of the file for this kind.
    pub fn relative_path(self) -> &'static str {
        match self {
            Self::Hive => ".hive/instructions.md",
            Self::Agents => "AGENTS.md",
            Self::Claude => "CLAUDE.md",
        }
    }

    /// Short stable name used in rendered headers.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hive => "hive",
            Self::Agents => "agents",
            Self::Claude => "claude",
        }
    }
}

/// Known instruction files in precedence order (highest first).
pub const INSTRUCTION_FILES: [(InstructionKind, &str); 3] = [
    (InstructionKind::Hive, ".hive/instructions.md"),
    (InstructionKind::Agents, "AGENTS.md"),
    (InstructionKind::Claude, "CLAUDE.md"),
];

/// One instruction file that was found and is non-empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionSource {
    /// Absolute or root-relative path that was read.
    pub path: PathBuf,
    /// Which of the three known files this is.
    pub kind: InstructionKind,
    /// Raw file contents.
    pub content: String,
}

/// Result of [`load_instructions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionSet {
    /// Found sources, ordered by precedence (highest first).
    pub sources: Vec<InstructionSource>,
    /// All sources rendered into one markdown document.
    pub effective: String,
    /// Highest-precedence kind that was found.
    pub authoritative: Option<InstructionKind>,
}

/// Load instruction files from `project_root`.
///
/// Files in subdirectories other than `.hive/instructions.md` are never read.
/// Read errors are treated as missing files so that a broken checkout still
/// yields the instructions that *are* readable.
pub fn load_instructions(project_root: &Path) -> InstructionSet {
    let mut sources = Vec::new();

    for (kind, relative) in INSTRUCTION_FILES {
        let path = project_root.join(relative);
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        sources.push(InstructionSource {
            path,
            kind,
            content,
        });
    }

    let authoritative = sources.first().map(|source| source.kind);
    let effective = render_effective(&sources);

    InstructionSet {
        sources,
        effective,
        authoritative,
    }
}

fn render_effective(sources: &[InstructionSource]) -> String {
    let mut out = String::new();
    for (index, source) in sources.iter().enumerate() {
        let precedence = index + 1;
        if !out.is_empty() {
            out.push_str("\n\n---\n\n");
        }
        out.push_str(&format!(
            "<!-- hive-instruction source=\"{}\" kind=\"{}\" precedence=\"{}\" -->\n",
            source.path.display(),
            source.kind.as_str(),
            precedence
        ));
        out.push_str(&format!(
            "## {} (precedence {})\n\n",
            source.path.display(),
            precedence
        ));
        out.push_str(source.content.trim_end());
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn empty_project_has_no_instructions() {
        let dir = tempfile::tempdir().unwrap();
        let set = load_instructions(dir.path());
        assert!(set.sources.is_empty());
        assert_eq!(set.effective, "");
        assert_eq!(set.authoritative, None);
    }

    #[test]
    fn single_file_becomes_authoritative() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "CLAUDE.md", "claude rules");
        let set = load_instructions(dir.path());
        assert_eq!(set.sources.len(), 1);
        assert_eq!(set.authoritative, Some(InstructionKind::Claude));
        assert!(set.effective.contains("CLAUDE.md (precedence 1)"));
        assert!(set.effective.contains("claude rules"));
    }

    #[test]
    fn agents_wins_over_claude() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "CLAUDE.md", "claude rules");
        write(dir.path(), "AGENTS.md", "agents rules");
        let set = load_instructions(dir.path());
        assert_eq!(
            set.sources.iter().map(|s| s.kind).collect::<Vec<_>>(),
            vec![InstructionKind::Agents, InstructionKind::Claude]
        );
        assert_eq!(set.authoritative, Some(InstructionKind::Agents));
        let agents = set.effective.find("agents rules").unwrap();
        let claude = set.effective.find("claude rules").unwrap();
        assert!(agents < claude, "precedence order must be reflected");
    }

    #[test]
    fn hive_wins_over_everything() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "CLAUDE.md", "claude rules");
        write(dir.path(), "AGENTS.md", "agents rules");
        write(dir.path(), ".hive/instructions.md", "hive rules");
        let set = load_instructions(dir.path());
        assert_eq!(
            set.sources.iter().map(|s| s.kind).collect::<Vec<_>>(),
            vec![
                InstructionKind::Hive,
                InstructionKind::Agents,
                InstructionKind::Claude
            ]
        );
        assert_eq!(set.authoritative, Some(InstructionKind::Hive));
        let hive = set.effective.find("hive rules").unwrap();
        let agents = set.effective.find("agents rules").unwrap();
        let claude = set.effective.find("claude rules").unwrap();
        assert!(hive < agents && agents < claude);
        assert!(set.effective.contains("precedence 1"));
        assert!(set.effective.contains("precedence 3"));
    }

    #[test]
    fn empty_and_whitespace_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "AGENTS.md", "   \n\t\n");
        write(dir.path(), "CLAUDE.md", "");
        let set = load_instructions(dir.path());
        assert!(set.sources.is_empty());
        assert_eq!(set.authoritative, None);
    }

    #[test]
    fn only_root_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "sub/AGENTS.md", "nested rules");
        write(dir.path(), "sub/.hive/instructions.md", "nested hive");
        let set = load_instructions(dir.path());
        assert!(set.sources.is_empty());
    }

    #[test]
    fn effective_has_one_header_per_source() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "AGENTS.md", "# agent\nbody");
        write(dir.path(), "CLAUDE.md", "# claude\nbody");
        let set = load_instructions(dir.path());
        assert_eq!(set.effective.matches("## ").count(), 2);
        assert_eq!(set.effective.matches("hive-instruction").count(), 2);
        assert_eq!(set.effective.matches("---").count(), 1);
    }
}
