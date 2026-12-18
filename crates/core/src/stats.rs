//! Statistics and the "savings vs always-high" calculation with an explicit coverage ratio.

use crate::error::CoreError;
use crate::models::{ModelStatRow, Turn};
use crate::store::Store;
use serde::{Deserialize, Serialize};

pub const SAVINGS_METHODOLOGY: &str = "For each turn with cost data, saved_pct = max(0, baseline_cost_pct - actual_cost_pct), where baseline_cost_pct is the configured weekly-limit cost of the highest (tier high) route and actual_cost_pct is the measured weekly limit delta or, when a delta is unavailable, the router's expected cost (marked estimated). Turns without cost data are excluded and counted in coverage.";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavingsSummary {
    pub total_turns: usize,
    pub turns_with_cost_data: usize,
    pub measured_turns: usize,
    pub estimated_turns: usize,
    pub baseline_cost_pct: f64,
    pub actual_cost_pct: f64,
    pub saved_pct: f64,
    pub coverage_ratio: f64,
    pub methodology: String,
}

/// Compute savings against an always-high baseline for the given turns.
pub fn savings_summary(turns: &[Turn], high_tier_cost_pct: f64) -> SavingsSummary {
    let total_turns = turns.len();
    let mut turns_with_cost_data = 0usize;
    let mut measured_turns = 0usize;
    let mut estimated_turns = 0usize;
    let mut baseline_cost_pct = 0.0;
    let mut actual_cost_pct = 0.0;
    let mut saved_pct = 0.0;
    for t in turns {
        if !t.cost_pct.is_finite() || t.cost_pct < 0.0 {
            continue;
        }
        // A zero cost on a local model is valid cost data; a zero cost on a non-local turn is
        // treated as missing unless it was explicitly estimated.
        turns_with_cost_data += 1;
        if t.cost_is_estimated {
            estimated_turns += 1;
        } else {
            measured_turns += 1;
        }
        let baseline = high_tier_cost_pct.max(0.0);
        baseline_cost_pct += baseline;
        actual_cost_pct += t.cost_pct;
        saved_pct += (baseline - t.cost_pct).max(0.0);
    }
    let coverage_ratio = if total_turns == 0 {
        0.0
    } else {
        turns_with_cost_data as f64 / total_turns as f64
    };
    SavingsSummary {
        total_turns,
        turns_with_cost_data,
        measured_turns,
        estimated_turns,
        baseline_cost_pct,
        actual_cost_pct,
        saved_pct,
        coverage_ratio,
        methodology: SAVINGS_METHODOLOGY.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StatsReport {
    pub model_stats: Vec<ModelStatRow>,
    pub savings: SavingsSummary,
    pub total_turns: usize,
    pub total_tokens: i64,
    pub total_cost_pct: f64,
    pub success_rate: f64,
}

pub fn build_stats_report(
    store: &Store,
    high_tier_cost_pct: f64,
) -> Result<StatsReport, CoreError> {
    let model_stats = store.model_stats()?;
    let turns = store.all_turns()?;
    let savings = savings_summary(&turns, high_tier_cost_pct);
    let total_turns = turns.len();
    let total_tokens: i64 = turns.iter().map(|t| t.tokens).sum();
    let total_cost_pct: f64 = turns.iter().map(|t| t.cost_pct).sum();
    let successes = turns.iter().filter(|t| t.status == "completed").count();
    Ok(StatsReport {
        model_stats,
        savings,
        total_turns,
        total_tokens,
        total_cost_pct,
        success_rate: if total_turns == 0 {
            0.0
        } else {
            successes as f64 / total_turns as f64
        },
    })
}
