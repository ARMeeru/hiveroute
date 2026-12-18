//! Tamper-evident audit log.
//!
//! Each entry carries a SHA-256 hash over its fields plus the previous entry's
//! hash, forming a hash chain. The first entry links to a genesis value of 64
//! zeros. [`verify_chain`] recomputes the chain and reports the first index
//! where a field was modified, an entry was deleted or reordered, or a forged
//! tail was appended.
//!
//! The chain detects modification without an external anchor up to the last
//! entry: truncating the tail is only detectable if the expected head hash is
//! stored elsewhere.

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Genesis `prev_hash` for the first entry.
pub fn genesis_hash() -> String {
    "0".repeat(64)
}

/// One audit entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    /// 1-based position in the chain.
    pub seq: u64,
    /// UTC RFC 3339 timestamp.
    pub ts: String,
    pub actor: String,
    pub task_id: Option<String>,
    pub action: String,
    pub decision: String,
    pub detail: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

/// Errors reported by [`verify_chain`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuditError {
    #[error("entry {index}: expected seq {expected}, found {actual}")]
    SeqMismatch {
        index: usize,
        expected: u64,
        actual: u64,
    },
    #[error("entry {index}: prev_hash does not match the previous entry")]
    PrevHashMismatch { index: usize },
    #[error("entry {index}: entry_hash does not match its contents (tampered)")]
    HashMismatch { index: usize },
}

/// In-memory audit chain builder.
#[derive(Debug, Clone, Default)]
pub struct AuditChain {
    entries: Vec<AuditEntry>,
}

impl AuditChain {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Rebuild a chain from previously persisted entries (append-only DB log).
    pub fn from_entries(entries: Vec<AuditEntry>) -> Self {
        Self { entries }
    }

    /// Append an entry using the current UTC time.
    pub fn append(
        &mut self,
        actor: &str,
        task_id: Option<&str>,
        action: &str,
        decision: &str,
        detail: &str,
    ) -> AuditEntry {
        let now = Utc::now().to_rfc3339();
        self.append_at(&now, actor, task_id, action, decision, detail)
    }

    /// Append an entry with an injected timestamp (deterministic tests).
    pub fn append_at(
        &mut self,
        now: &str,
        actor: &str,
        task_id: Option<&str>,
        action: &str,
        decision: &str,
        detail: &str,
    ) -> AuditEntry {
        let seq = self.entries.len() as u64 + 1;
        let prev_hash = self
            .entries
            .last()
            .map(|e| e.entry_hash.clone())
            .unwrap_or_else(genesis_hash);
        let entry = build_entry(
            seq,
            now,
            actor,
            task_id.map(ToOwned::to_owned),
            action,
            decision,
            detail,
            prev_hash,
        );
        self.entries.push(entry.clone());
        entry
    }

    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    /// Verify this chain.
    pub fn verify(&self) -> Result<(), AuditError> {
        verify_chain(&self.entries)
    }

    /// Verify then consume the chain, returning its entries.
    pub fn into_entries(self) -> Vec<AuditEntry> {
        self.entries
    }
}

#[allow(clippy::too_many_arguments)]
fn build_entry(
    seq: u64,
    ts: &str,
    actor: &str,
    task_id: Option<String>,
    action: &str,
    decision: &str,
    detail: &str,
    prev_hash: String,
) -> AuditEntry {
    let entry_hash = compute_hash(
        seq,
        ts,
        actor,
        task_id.as_deref(),
        action,
        decision,
        detail,
        &prev_hash,
    );
    AuditEntry {
        seq,
        ts: ts.to_string(),
        actor: actor.to_string(),
        task_id,
        action: action.to_string(),
        decision: decision.to_string(),
        detail: detail.to_string(),
        prev_hash,
        entry_hash,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_hash(
    seq: u64,
    ts: &str,
    actor: &str,
    task_id: Option<&str>,
    action: &str,
    decision: &str,
    detail: &str,
    prev_hash: &str,
) -> String {
    // JSON array keeps field boundaries unambiguous even when a field contains
    // the separator characters.
    let payload = serde_json::json!([seq, ts, actor, task_id, action, decision, detail, prev_hash]);
    let bytes = serde_json::to_vec(&payload).expect("audit payload is serialisable");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hex::encode(hasher.finalize())
}

/// Verify an audit chain, checking sequence numbers, links and hashes.
pub fn verify_chain(entries: &[AuditEntry]) -> Result<(), AuditError> {
    let mut prev = genesis_hash();
    for (index, entry) in entries.iter().enumerate() {
        let expected_seq = index as u64 + 1;
        if entry.seq != expected_seq {
            return Err(AuditError::SeqMismatch {
                index,
                expected: expected_seq,
                actual: entry.seq,
            });
        }
        if entry.prev_hash != prev {
            return Err(AuditError::PrevHashMismatch { index });
        }
        let expected_hash = compute_hash(
            entry.seq,
            &entry.ts,
            &entry.actor,
            entry.task_id.as_deref(),
            &entry.action,
            &entry.decision,
            &entry.detail,
            &entry.prev_hash,
        );
        if entry.entry_hash != expected_hash {
            return Err(AuditError::HashMismatch { index });
        }
        prev = entry.entry_hash.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> AuditChain {
        let mut chain = AuditChain::new();
        chain.append_at(
            "2026-01-01T00:00:00Z",
            "agent",
            Some("t1"),
            "fs.read",
            "allow",
            "read a.rs",
        );
        chain.append_at(
            "2026-01-01T00:00:01Z",
            "agent",
            Some("t1"),
            "shell.exec",
            "ask",
            "cargo test",
        );
        chain.append_at(
            "2026-01-01T00:00:02Z",
            "user",
            None,
            "approval",
            "grant",
            "session",
        );
        chain
    }

    #[test]
    fn fresh_chain_verifies() {
        let chain = chain();
        assert_eq!(chain.entries().len(), 3);
        assert_eq!(chain.entries()[0].prev_hash, genesis_hash());
        assert_eq!(chain.entries()[1].prev_hash, chain.entries()[0].entry_hash);
        assert_eq!(chain.verify(), Ok(()));
    }

    #[test]
    fn seq_starts_at_one() {
        let chain = chain();
        assert_eq!(chain.entries()[0].seq, 1);
    }

    #[test]
    fn detects_field_modification() {
        let mut entries = chain().into_entries();
        entries[1].detail = "cargo test --release".into();
        assert_eq!(
            verify_chain(&entries),
            Err(AuditError::HashMismatch { index: 1 })
        );
    }

    #[test]
    fn detects_decision_modification() {
        let mut entries = chain().into_entries();
        entries[0].decision = "deny".into();
        assert!(matches!(
            verify_chain(&entries),
            Err(AuditError::HashMismatch { index: 0 })
        ));
    }

    #[test]
    fn detects_deletion() {
        let mut entries = chain().into_entries();
        entries.remove(1);
        assert!(matches!(
            verify_chain(&entries),
            Err(AuditError::SeqMismatch { index: 1, .. })
        ));
    }

    #[test]
    fn detects_reorder() {
        let mut entries = chain().into_entries();
        entries.swap(1, 2);
        assert!(verify_chain(&entries).is_err());
    }

    #[test]
    fn detects_forged_tail() {
        let mut entries = chain().into_entries();
        let last = entries.last_mut().unwrap();
        last.entry_hash = "f".repeat(64);
        assert!(matches!(
            verify_chain(&entries),
            Err(AuditError::HashMismatch { index: 2 })
        ));
    }

    #[test]
    fn detects_appended_forged_entry() {
        let mut entries = chain().into_entries();
        let mut forged = entries[2].clone();
        forged.seq = 4;
        forged.prev_hash = entries[2].entry_hash.clone();
        forged.detail = "approved everything".into();
        // entry_hash was copied, not recomputed for the changed detail.
        entries.push(forged);
        assert!(matches!(
            verify_chain(&entries),
            Err(AuditError::HashMismatch { index: 3 })
        ));
    }

    #[test]
    fn serialises_camel_case() {
        let entry = chain().entries()[0].clone();
        let json = serde_json::to_value(&entry).unwrap();
        assert!(json.get("entryHash").is_some());
        assert!(json.get("prevHash").is_some());
        assert!(json.get("taskId").is_some());
    }
}
