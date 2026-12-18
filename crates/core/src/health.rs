//! Provider health: circuit breaker with exponential backoff and half-open probing.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BreakerPolicy {
    pub failure_threshold: u32,
    pub base_backoff_secs: u64,
    pub max_backoff_secs: u64,
}

impl Default for BreakerPolicy {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            base_backoff_secs: 30,
            max_backoff_secs: 15 * 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthStatus {
    pub provider: String,
    pub state: BreakerState,
    pub available: bool,
    pub consecutive_failures: u32,
    pub open_count: u32,
    pub retry_after_ms: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CircuitBreaker {
    policy: BreakerPolicy,
    consecutive_failures: u32,
    open_count: u32,
    opened_at: Option<Instant>,
    open_until: Option<Instant>,
    last_error: Option<String>,
}

impl CircuitBreaker {
    pub fn new(policy: BreakerPolicy) -> Self {
        Self {
            policy,
            consecutive_failures: 0,
            open_count: 0,
            opened_at: None,
            open_until: None,
            last_error: None,
        }
    }

    pub fn state(&self, now: Instant) -> BreakerState {
        match self.open_until {
            None => BreakerState::Closed,
            Some(until) if now >= until => BreakerState::HalfOpen,
            Some(_) => BreakerState::Open,
        }
    }

    pub fn is_available(&self, now: Instant) -> bool {
        !matches!(self.state(now), BreakerState::Open)
    }

    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.open_count = 0;
        self.opened_at = None;
        self.open_until = None;
        self.last_error = None;
    }

    pub fn record_failure(&mut self, now: Instant, error: impl Into<String>) {
        self.last_error = Some(error.into());
        let state = self.state(now);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let should_open = match state {
            BreakerState::Closed => self.consecutive_failures >= self.policy.failure_threshold,
            BreakerState::HalfOpen => true,
            BreakerState::Open => false,
        };
        if should_open {
            self.open_count = self.open_count.saturating_add(1);
            self.opened_at = Some(now);
            let exp = (self.open_count.saturating_sub(1)).min(16);
            let backoff = self
                .policy
                .base_backoff_secs
                .saturating_mul(1u64 << exp)
                .min(self.policy.max_backoff_secs);
            self.open_until = Some(now + Duration::from_secs(backoff));
        }
    }

    pub fn status(&self, provider: &str, now: Instant) -> HealthStatus {
        let state = self.state(now);
        let retry_after_ms = self
            .open_until
            .and_then(|u| u.checked_duration_since(now))
            .map(|d| d.as_millis() as u64);
        HealthStatus {
            provider: provider.to_string(),
            state,
            available: state != BreakerState::Open,
            consecutive_failures: self.consecutive_failures,
            open_count: self.open_count,
            retry_after_ms: if state == BreakerState::Open {
                retry_after_ms
            } else {
                None
            },
            last_error: self.last_error.clone(),
        }
    }
}
