-- HiveRoute initial schema (version 1). Append-only: never edit after release.
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS threads (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    provider TEXT,
    model TEXT,
    effort TEXT,
    status TEXT NOT NULL DEFAULT 'idle',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL,
    parent_task_id TEXT,
    title TEXT NOT NULL,
    prompt TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'coder',
    status TEXT NOT NULL DEFAULT 'queued',
    priority INTEGER NOT NULL DEFAULT 0,
    urgent INTEGER NOT NULL DEFAULT 0,
    pinned_provider TEXT,
    pinned_model TEXT,
    pinned_effort TEXT,
    routing_mode TEXT,
    budget_pct REAL,
    attempts INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 3,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT
);

CREATE TABLE IF NOT EXISTS turns (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    thread_id TEXT,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    effort TEXT NOT NULL,
    tier TEXT NOT NULL,
    task_type TEXT NOT NULL DEFAULT 'other',
    prompt TEXT NOT NULL,
    response TEXT,
    tokens INTEGER NOT NULL DEFAULT 0,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    limit_before_json TEXT,
    limit_after_json TEXT,
    cost_pct REAL NOT NULL DEFAULT 0,
    cost_is_estimated INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    error TEXT,
    escalation INTEGER NOT NULL DEFAULT 0,
    router_decision_json TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS verifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL,
    turn_id TEXT,
    command TEXT NOT NULL,
    status TEXT NOT NULL,
    baseline_status TEXT,
    output TEXT,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS provider_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id TEXT,
    task_id TEXT,
    turn_id TEXT,
    provider TEXT,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY,
    project_id TEXT,
    task_id TEXT,
    kind TEXT NOT NULL,
    name TEXT,
    mime_type TEXT,
    sha256 TEXT,
    path TEXT,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    width INTEGER,
    height INTEGER,
    meta_json TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT
);

CREATE TABLE IF NOT EXISTS audit_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    actor TEXT NOT NULL,
    task_id TEXT,
    action TEXT NOT NULL,
    decision TEXT NOT NULL,
    detail TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS feedback (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    turn_id TEXT NOT NULL,
    task_id TEXT,
    rating INTEGER,
    wrong_decision INTEGER NOT NULL DEFAULT 0,
    comment TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS usage_samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot_id TEXT,
    provider TEXT NOT NULL,
    turn_id TEXT,
    task_id TEXT,
    captured_at TEXT NOT NULL,
    window_mins INTEGER,
    used_pct REAL,
    remaining_pct REAL,
    resets_at_unix INTEGER,
    raw_json TEXT
);

CREATE TABLE IF NOT EXISTS router_feedback (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    turn_id TEXT NOT NULL,
    task_id TEXT,
    wrong INTEGER NOT NULL DEFAULT 0,
    reason TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS swarm_runs (
    id TEXT PRIMARY KEY,
    project_id TEXT,
    goal TEXT NOT NULL,
    recipe TEXT,
    status TEXT NOT NULL,
    integration_branch TEXT,
    critical_path_json TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    finished_at TEXT,
    est_low_pct REAL,
    est_high_pct REAL
);

CREATE TABLE IF NOT EXISTS swarm_tasks (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES swarm_runs(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    prompt TEXT,
    role TEXT NOT NULL,
    deps_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL,
    pinned_provider TEXT,
    pinned_model TEXT,
    pinned_effort TEXT,
    claimed_files_json TEXT NOT NULL DEFAULT '[]',
    provider TEXT,
    model TEXT,
    effort TEXT,
    branch TEXT,
    worktree_path TEXT,
    snapshot_ref TEXT,
    progress REAL NOT NULL DEFAULT 0,
    tokens INTEGER NOT NULL DEFAULT 0,
    est_cost_pct REAL NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0,
    budget_pct REAL,
    timeout_secs INTEGER,
    max_steps INTEGER,
    error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS swarm_claims (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT,
    task_id TEXT NOT NULL,
    file_path TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS blackboard (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL,
    task_id TEXT,
    text TEXT NOT NULL,
    kind TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS merge_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued',
    attempt INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS queue_jobs (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    project_id TEXT,
    run_id TEXT,
    reason TEXT,
    due_at_unix INTEGER,
    urgent INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'deferred',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshots (
    id TEXT PRIMARY KEY,
    project_id TEXT,
    run_id TEXT,
    task_id TEXT,
    git_ref TEXT,
    head_sha TEXT,
    patch TEXT,
    untracked_json TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
    name TEXT PRIMARY KEY,
    command TEXT,
    args_json TEXT,
    url TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    projects_json TEXT,
    config_json TEXT
);

CREATE TABLE IF NOT EXISTS project_memory (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    fact TEXT NOT NULL,
    confirmed INTEGER NOT NULL DEFAULT 0,
    source TEXT,
    created_at TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
    text,
    kind UNINDEXED,
    ref_id UNINDEXED,
    task_id UNINDEXED,
    project_id UNINDEXED,
    tokenize = 'unicode61'
);

-- Fixture at schema version 1 (before migration 0002 adds projects.last_opened_at + indexes).
INSERT INTO schema_migrations(version, applied_at) VALUES (1, '2026-01-01T00:00:00.000Z');
INSERT INTO projects(id, name, root_path, created_at, updated_at) VALUES ('prj_legacy', 'Legacy Project', 'C:\legacy\project', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');
INSERT INTO threads(id, project_id, title, provider, model, effort, status, created_at, updated_at) VALUES ('thr_legacy', 'prj_legacy', 'Legacy thread', 'codex', 'runtime-deep', 'high', 'idle', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');
INSERT INTO tasks(id, project_id, thread_id, title, prompt, role, status, created_at, updated_at) VALUES ('tsk_legacy', 'prj_legacy', 'thr_legacy', 'Legacy task', 'Legacy prompt about parser', 'coder', 'done', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');
INSERT INTO turns(id, task_id, thread_id, provider, model, effort, tier, task_type, prompt, response, tokens, cost_pct, cost_is_estimated, duration_ms, status, created_at) VALUES ('trn_legacy', 'tsk_legacy', 'thr_legacy', 'codex', 'runtime-deep', 'high', 'high', 'bug_fix', 'Legacy prompt about parser', 'Legacy response fixed parser', 1234, 2.5, 1, 900, 'completed', '2026-01-01T00:00:00.000Z');
