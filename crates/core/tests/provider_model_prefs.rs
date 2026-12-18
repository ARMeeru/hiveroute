//! Per-provider, per-model enable/disable preferences: persistence and migration.
use hive_core::store::Store;
use hive_core::CoreError;
use tempfile::TempDir;

#[test]
fn model_prefs_default_enabled_and_upsert() {
    let store = Store::open_in_memory().unwrap();

    // No row: enabled by default.
    assert!(store.is_model_enabled("codex", "runtime-model").unwrap());
    assert!(store.list_disabled_models().unwrap().is_empty());

    // Disable creates a row; repeating the same toggle stays a single row.
    store
        .set_model_enabled("codex", "runtime-model", false)
        .unwrap();
    store
        .set_model_enabled("codex", "runtime-model", false)
        .unwrap();
    assert!(!store.is_model_enabled("codex", "runtime-model").unwrap());
    assert_eq!(
        store.list_disabled_models().unwrap(),
        vec![("codex".to_string(), "runtime-model".to_string())]
    );

    // Enable updates the same row and removes it from the disabled list.
    store
        .set_model_enabled("codex", "runtime-model", true)
        .unwrap();
    assert!(store.is_model_enabled("codex", "runtime-model").unwrap());
    assert!(store.list_disabled_models().unwrap().is_empty());

    // Preferences are independent per provider and model.
    store.set_model_enabled("codex", "a", false).unwrap();
    store.set_model_enabled("codex", "b", false).unwrap();
    store.set_model_enabled("opencode", "a", false).unwrap();
    assert_eq!(store.list_disabled_models().unwrap().len(), 3);
    assert!(store.is_model_enabled("opencode", "b").unwrap());

    // Empty ids are rejected instead of persisted.
    for (provider, model) in [("", "m"), ("p", ""), ("   ", "m"), ("p", "  ")] {
        assert!(
            matches!(
                store.set_model_enabled(provider, model, false),
                Err(CoreError::Invalid(_))
            ),
            "expected Invalid for provider={provider:?} model={model:?}"
        );
    }
    assert_eq!(store.list_disabled_models().unwrap().len(), 3);
}

#[test]
fn model_prefs_persist_across_reopen_and_migration_is_version_4() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("data").join("hiveroute.db");
    {
        let store = Store::open(&db).unwrap();
        assert_eq!(store.db().schema_version().unwrap(), 4);
        store.set_model_enabled("codex", "gone", false).unwrap();
    }
    // Reopen: the preference is still there and migrations are idempotent.
    let store = Store::open(&db).unwrap();
    assert_eq!(store.db().schema_version().unwrap(), 4);
    assert!(store.migrate().unwrap().is_empty());
    assert!(!store.is_model_enabled("codex", "gone").unwrap());
    assert_eq!(
        store.list_disabled_models().unwrap(),
        vec![("codex".to_string(), "gone".to_string())]
    );
}
