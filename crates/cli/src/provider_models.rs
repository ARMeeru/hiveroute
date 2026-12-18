//! Runtime provider model pool listing and per-model enable/disable preferences.
//!
//! The JSON shapes in this module are a public contract consumed by the desktop bridge:
//! `hive providers models [--provider P] --json` and
//! `hive providers model <provider> <model> enable|disable --json`.

use crate::{i18n, ui};
use hive_core::store::Store;
use hive_core::{CoreError, ProviderRegistry};
use hive_providers::CostClass;
use serde::Serialize;
use std::collections::HashSet;

/// One model in a provider's runtime pool. Field names are the desktop contract.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub default_effort: String,
    pub supported_efforts: Vec<String>,
    pub context_window: u64,
    pub supports_tools: bool,
    pub supports_vision: bool,
    /// free | subscription | metered
    pub cost_class: String,
    pub enabled: bool,
}

/// A provider's model pool plus a soft error (listing failures never fail the command).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProviderModels {
    pub provider: String,
    pub models: Vec<ModelEntry>,
    pub error: Option<String>,
}

/// The full runtime pool, one entry per registered provider (ordered by provider id).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProviderModelsList {
    pub providers: Vec<ProviderModels>,
}

/// Result of persisting one enable/disable preference.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelToggleResult {
    pub provider: String,
    pub model: String,
    pub enabled: bool,
}

pub fn cost_class_name(class: CostClass) -> &'static str {
    match class {
        CostClass::Free => "free",
        CostClass::Subscription => "subscription",
        CostClass::Metered => "metered",
    }
}

/// Load all explicitly disabled `(provider, model)` pairs from the store.
pub fn disabled_models(store: &Store) -> Result<HashSet<(String, String)>, CoreError> {
    Ok(store.list_disabled_models()?.into_iter().collect())
}

/// List one provider's runtime model pool with enabled state.
pub fn provider_models(
    registry: &ProviderRegistry,
    provider: &str,
    disabled: &HashSet<(String, String)>,
) -> ProviderModels {
    if registry.get(provider).is_none() {
        return ProviderModels {
            provider: provider.to_string(),
            models: Vec::new(),
            error: Some(if i18n::is_ru() {
                format!("провайдер {provider:?} не зарегистрирован в рабочем реестре")
            } else {
                format!("provider {provider:?} is not registered in the runtime provider registry")
            }),
        };
    }
    match registry.list_models(provider) {
        Ok(models) => {
            let mut entries: Vec<ModelEntry> = models
                .into_iter()
                .filter(|m| !m.hidden)
                .map(|m| ModelEntry {
                    enabled: !disabled.contains(&(provider.to_string(), m.id.clone())),
                    id: m.id,
                    provider: provider.to_string(),
                    display_name: m.display_name,
                    default_effort: m.default_effort,
                    supported_efforts: m.supported_efforts,
                    context_window: m.context_window,
                    supports_tools: m.supports_tools,
                    supports_vision: m.supports_vision,
                    cost_class: cost_class_name(m.cost_class).to_string(),
                })
                .collect();
            entries.sort_by(|a, b| a.id.cmp(&b.id));
            ProviderModels {
                provider: provider.to_string(),
                models: entries,
                error: None,
            }
        }
        Err(error) => ProviderModels {
            provider: provider.to_string(),
            models: Vec::new(),
            error: Some(error.to_string()),
        },
    }
}

/// List every registered provider's runtime model pool.
pub fn all_provider_models(
    registry: &ProviderRegistry,
    disabled: &HashSet<(String, String)>,
) -> ProviderModelsList {
    ProviderModelsList {
        providers: registry
            .ids()
            .iter()
            .map(|id| provider_models(registry, id, disabled))
            .collect(),
    }
}

pub fn present_provider_models(result: &ProviderModels) {
    println!("  {}", ui::bold(&result.provider));
    if let Some(error) = &result.error {
        println!("    {} {}", ui::warn_badge(), error);
        return;
    }
    if result.models.is_empty() {
        println!(
            "    {}",
            ui::muted(i18n::t("no models reported", "модели не получены"))
        );
        return;
    }
    for model in &result.models {
        let state = if model.enabled {
            i18n::t("enabled", "включена")
        } else {
            i18n::t("disabled", "отключена")
        };
        println!(
            "    {:<36} {:<24} {:<9} {}",
            model.id,
            model.display_name,
            state,
            ui::muted(&model.cost_class)
        );
    }
}

pub fn present_all_provider_models(result: &ProviderModelsList) {
    ui::print_header(
        i18n::t("Models", "Модели"),
        i18n::t(
            "runtime model pool · toggle with `hive providers model <provider> <model> enable|disable`",
            "рабочий пул моделей · переключение: `hive providers model <provider> <model> enable|disable`",
        ),
    );
    if result.providers.is_empty() {
        println!(
            "  {}",
            ui::muted(i18n::t(
                "No providers registered.",
                "Провайдеры не зарегистрированы."
            ))
        );
        return;
    }
    for provider in &result.providers {
        present_provider_models(provider);
    }
}

pub fn present_toggle(result: &ModelToggleResult) {
    let badge = if result.enabled {
        ui::ok_badge()
    } else {
        ui::warn_badge()
    };
    let state = if result.enabled {
        i18n::t("enabled", "включена")
    } else {
        i18n::t("disabled", "отключена")
    };
    println!("  {badge} {}/{} {state}", result.provider, result.model);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_providers::{FakeProvider, ModelInfo};
    use serde_json::json;

    fn registry(ids: &[&str]) -> ProviderRegistry {
        let mut registry = ProviderRegistry::new();
        for id in ids {
            registry.register(Box::new(FakeProvider::new(*id))).unwrap();
        }
        registry
    }

    fn model(id: &str, hidden: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            display_name: id.to_uppercase(),
            provider: "ignored".into(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into()],
            context_window: 128_000,
            supports_tools: true,
            supports_vision: false,
            input_modalities: vec!["text".into()],
            is_default: false,
            hidden,
            cost_class: CostClass::Subscription,
            strength_hint: 3,
        }
    }

    #[test]
    fn model_entry_matches_the_documented_json_contract() {
        let reg = registry(&["fake-pro"]);
        let result = provider_models(&reg, "fake-pro", &HashSet::new());
        assert_eq!(result.error, None);
        assert_eq!(result.models.len(), 2);
        let value = serde_json::to_value(&result.models[0]).unwrap();
        assert_eq!(
            value,
            json!({
                "id": "fake-deep",
                "provider": "fake-pro",
                "displayName": "Fake Deep",
                "defaultEffort": "medium",
                "supportedEfforts": ["low", "medium", "high"],
                "contextWindow": 200_000,
                "supportsTools": true,
                "supportsVision": true,
                "costClass": "subscription",
                "enabled": true
            })
        );
        // Sorted by model id.
        let ids: Vec<&str> = result.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["fake-deep", "fake-fast"]);
    }

    #[test]
    fn disabled_models_are_flagged_and_hidden_models_are_skipped() {
        let mut reg = ProviderRegistry::new();
        reg.register(Box::new(FakeProvider::new("fake-pro").with_models(vec![
            model("z-model", false),
            model("hidden-model", true),
            model("a-model", false),
        ])))
        .unwrap();
        let disabled: HashSet<(String, String)> = [("fake-pro".to_string(), "z-model".to_string())]
            .into_iter()
            .collect();
        let result = provider_models(&reg, "fake-pro", &disabled);
        let ids: Vec<&str> = result.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["a-model", "z-model"]);
        assert!(result.models[0].enabled);
        assert!(!result.models[1].enabled);
    }

    #[test]
    fn unknown_provider_returns_an_error_envelope_instead_of_failing() {
        let reg = registry(&["fake-pro"]);
        let result = provider_models(&reg, "missing-provider", &HashSet::new());
        assert_eq!(result.provider, "missing-provider");
        assert!(result.models.is_empty());
        assert!(result
            .error
            .as_deref()
            .unwrap_or("")
            .contains("not registered"));
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["models"], json!([]));
        assert!(value["error"].is_string());
        assert!(value.get("provider").is_some());
    }

    #[test]
    fn all_providers_are_ordered_by_provider_id() {
        let reg = registry(&["b-provider", "a-provider"]);
        let result = all_provider_models(&reg, &HashSet::new());
        let ids: Vec<&str> = result
            .providers
            .iter()
            .map(|p| p.provider.as_str())
            .collect();
        assert_eq!(ids, vec!["a-provider", "b-provider"]);
        let value = serde_json::to_value(&result).unwrap();
        assert!(value["providers"].is_array());
    }
}
