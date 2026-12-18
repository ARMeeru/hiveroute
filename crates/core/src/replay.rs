//! Replay a thread from persisted events, turns and verifications.

use crate::error::CoreError;
use crate::models::{ProviderEventRecord, Thread, Turn, VerificationRecord};
use crate::store::Store;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaySession {
    pub thread: Thread,
    pub turns: Vec<Turn>,
    pub events: Vec<ProviderEventRecord>,
    pub verifications: Vec<VerificationRecord>,
    pub transcript: String,
}

/// Reconstruct a readable replay of a thread from SQLite (no provider calls).
pub fn replay_thread(store: &Store, thread_id: &str) -> Result<ReplaySession, CoreError> {
    let thread = store.get_thread(thread_id)?;
    let turns = store.list_turns_by_thread(thread_id)?;
    let events = store.list_events_for_thread(thread_id)?;
    let mut verifications = Vec::new();
    for t in &turns {
        if let Ok(task_id) = store.get_task(&t.task_id).map(|k| k.id) {
            let mut vs = store.list_verifications(&task_id)?;
            vs.retain(|v| v.turn_id.as_deref() == Some(t.id.as_str()) || v.turn_id.is_none());
            verifications.extend(vs);
        }
    }
    let mut transcript = String::new();
    transcript.push_str(&format!(
        "# Replay of thread {} — {}\n\n",
        thread.id, thread.title
    ));
    for t in &turns {
        transcript.push_str(&format!(
            "## turn {} [{}] {} / {} (effort {}, tier {}) — {}\n",
            t.id, t.task_type, t.provider, t.model, t.effort, t.tier, t.status
        ));
        transcript.push_str(&format!("prompt: {}\n", t.prompt));
        if let Some(resp) = &t.response {
            transcript.push_str(&format!("response: {resp}\n"));
        }
        if let Some(err) = &t.error {
            transcript.push_str(&format!("error: {err}\n"));
        }
        transcript.push_str(&format!(
            "tokens: {}  cost_pct: {:.2} (estimated={})  duration_ms: {}\n",
            t.tokens, t.cost_pct, t.cost_is_estimated, t.duration_ms
        ));
        for ev in events
            .iter()
            .filter(|e| e.turn_id.as_deref() == Some(t.id.as_str()))
        {
            let compact: String = ev.payload_json.chars().take(240).collect();
            transcript.push_str(&format!("  event {}: {}\n", ev.kind, compact));
        }
        for v in verifications
            .iter()
            .filter(|v| v.turn_id.as_deref() == Some(t.id.as_str()))
        {
            transcript.push_str(&format!(
                "  verification [{}]: {} ({})\n",
                v.status,
                v.command,
                v.output
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect::<String>()
            ));
        }
        transcript.push('\n');
    }
    if turns.is_empty() {
        transcript.push_str("(no turns recorded)\n");
    }
    Ok(ReplaySession {
        thread,
        turns,
        events,
        verifications,
        transcript,
    })
}

/// Reconstruct a replay from event rows only (useful for partial/crashed sessions).
pub fn replay_events(events: &[ProviderEventRecord]) -> String {
    let mut out = String::new();
    for e in events {
        out.push_str(&format!(
            "[{}] {} {} {}\n",
            e.id,
            e.kind,
            e.provider.as_deref().unwrap_or("-"),
            e.payload_json
        ));
    }
    out
}
