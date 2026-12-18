-- Version 3: preserve pre-existing untracked files in snapshots (hex-encoded JSON map).
ALTER TABLE snapshots ADD COLUMN untracked_blobs_json TEXT;
