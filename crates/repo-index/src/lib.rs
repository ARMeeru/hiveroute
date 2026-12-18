//! Repository understanding for HiveRoute.
//!
//! The crate is split into four independent pieces:
//!
//! * [`instructions`] - loads `AGENTS.md`, `CLAUDE.md` and `.hive/instructions.md`
//!   with a documented precedence order.
//! * [`mentions`] - parses `@file`, `@folder:`, `@git:`, `@url:`, `@thread:` and
//!   `#task` mentions and resolves them into untrusted context blocks.
//! * [`repo_map`] - deterministic repository map with per-file symbols and an
//!   incremental index.
//! * [`memory`] - small, persisted project-memory facts.
//!
//! All public items are re-exported here so callers can depend on the crate
//! root. Paths from models, issues or web pages are untrusted: [`mentions`]
//! rejects absolute paths, drive letters, `..` components and NUL bytes before
//! any resolver sees them.

pub mod error;
pub mod instructions;
pub mod memory;
pub mod mentions;
pub mod repo_map;

pub use error::RepoIndexError;
pub use instructions::{
    load_instructions, InstructionKind, InstructionSet, InstructionSource, INSTRUCTION_FILES,
};
pub use memory::{MemoryFact, MemoryStore};
pub use mentions::{
    parse_mentions, resolve_mentions, ContextBlock, LocalResolver, Mention, MentionResolver,
    ResolveLimits, ResolvedContext,
};
pub use repo_map::{build_repo_map, FileEntry, RefreshStats, RepoIndex, RepoMap, Symbol};
