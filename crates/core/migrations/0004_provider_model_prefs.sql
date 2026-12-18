-- Version 4: per-provider, per-model enable/disable preferences for routing and model pickers.
CREATE TABLE IF NOT EXISTS provider_model_prefs (
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (provider, model)
);
