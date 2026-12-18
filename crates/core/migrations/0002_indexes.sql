-- Version 2: project last-opened marker + query indexes used by statistics and replay.
ALTER TABLE projects ADD COLUMN last_opened_at TEXT;

CREATE INDEX IF NOT EXISTS idx_turns_task_created ON turns(task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_turns_provider_model ON turns(provider, model, status);
CREATE INDEX IF NOT EXISTS idx_events_turn ON provider_events(turn_id, id);
CREATE INDEX IF NOT EXISTS idx_events_thread ON provider_events(thread_id, id);
CREATE INDEX IF NOT EXISTS idx_tasks_project_status ON tasks(project_id, status);
CREATE INDEX IF NOT EXISTS idx_tasks_thread ON tasks(thread_id);
CREATE INDEX IF NOT EXISTS idx_swarm_tasks_run ON swarm_tasks(run_id, status);
CREATE INDEX IF NOT EXISTS idx_claims_run_active ON swarm_claims(run_id, active, file_path);
CREATE INDEX IF NOT EXISTS idx_merge_queue_run_status ON merge_queue(run_id, status);
CREATE INDEX IF NOT EXISTS idx_usage_provider_time ON usage_samples(provider, captured_at);
