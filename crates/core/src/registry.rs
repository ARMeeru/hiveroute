//! Provider registry with per-provider circuit breakers.

use crate::error::CoreError;
use crate::health::{BreakerPolicy, CircuitBreaker, HealthStatus};
use hive_providers::{
    AuthState, Detection, ModelInfo, Provider, ProviderCapabilities, ProviderKind, UsageSnapshot,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type SharedProvider = Arc<Mutex<Box<dyn Provider>>>;

pub struct ProviderRegistry {
    entries: BTreeMap<String, SharedProvider>,
    breakers: Mutex<HashMap<String, CircuitBreaker>>,
    policy: BreakerPolicy,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::with_policy(BreakerPolicy::default())
    }

    pub fn with_policy(policy: BreakerPolicy) -> Self {
        Self {
            entries: BTreeMap::new(),
            breakers: Mutex::new(HashMap::new()),
            policy,
        }
    }

    /// Register a provider. Replacing an existing id is rejected to avoid accidental shadowing.
    pub fn register(&mut self, provider: Box<dyn Provider>) -> Result<(), CoreError> {
        let id = provider.id().to_string();
        if self.entries.contains_key(&id) {
            return Err(CoreError::Invalid(format!(
                "provider id {id:?} is already registered"
            )));
        }
        self.entries
            .insert(id.clone(), Arc::new(Mutex::new(provider)));
        self.breakers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, CircuitBreaker::new(self.policy));
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<SharedProvider> {
        self.entries.get(id).cloned()
    }

    pub fn ids(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn is_available(&self, id: &str) -> bool {
        let breakers = self.breakers.lock().unwrap_or_else(|p| p.into_inner());
        breakers
            .get(id)
            .map(|b| b.is_available(Instant::now()))
            .unwrap_or(false)
    }

    pub fn note_success(&self, id: &str) {
        if let Some(b) = self
            .breakers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(id)
        {
            b.record_success();
        }
    }

    pub fn note_failure(&self, id: &str, error: impl Into<String>) {
        if let Some(b) = self
            .breakers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(id)
        {
            b.record_failure(Instant::now(), error);
        }
    }

    pub fn health(&self) -> Vec<HealthStatus> {
        let now = Instant::now();
        let breakers = self.breakers.lock().unwrap_or_else(|p| p.into_inner());
        let mut out: Vec<HealthStatus> = breakers.iter().map(|(id, b)| b.status(id, now)).collect();
        out.sort_by(|a, b| a.provider.cmp(&b.provider));
        out
    }

    pub fn detect_all(&self) -> Vec<(String, ProviderKind, Detection)> {
        let mut out = Vec::new();
        for (id, shared) in &self.entries {
            let guard = shared.lock().unwrap_or_else(|p| p.into_inner());
            out.push((id.clone(), guard.kind(), guard.detect()));
        }
        out
    }

    pub fn auth_state(&self, id: &str) -> Option<AuthState> {
        let shared = self.entries.get(id)?;
        let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
        Some(guard.auth_state())
    }

    pub fn capabilities(&self, id: &str) -> Option<ProviderCapabilities> {
        let shared = self.entries.get(id)?;
        let guard = shared.lock().unwrap_or_else(|p| p.into_inner());
        Some(guard.capabilities())
    }

    pub fn list_models(&self, id: &str) -> Result<Vec<ModelInfo>, CoreError> {
        let shared = self
            .entries
            .get(id)
            .ok_or_else(|| CoreError::NotFound(format!("provider {id}")))?;
        let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
        guard.list_models().map_err(CoreError::from)
    }

    pub fn usage(&self, id: &str) -> Result<UsageSnapshot, CoreError> {
        let shared = self
            .entries
            .get(id)
            .ok_or_else(|| CoreError::NotFound(format!("provider {id}")))?;
        let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
        guard.usage().map_err(CoreError::from)
    }
}
