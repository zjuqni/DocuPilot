-- C1: v2 recovery coordinates are identity-based; v1 remains available for
-- legacy TXT recovery until C2 migrates that publisher.
PRAGMA foreign_keys = ON;
BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS conversion_recovery_v2 (
  job_id TEXT PRIMARY KEY REFERENCES conversion_journal(job_id) ON DELETE CASCADE,
  coordinate_version INTEGER NOT NULL CHECK(coordinate_version = 2),
  parent_path TEXT NOT NULL,
  parent_volume_serial BLOB NOT NULL CHECK(typeof(parent_volume_serial) = 'blob' AND length(parent_volume_serial) = 8),
  parent_file_id BLOB NOT NULL CHECK(typeof(parent_file_id) = 'blob' AND length(parent_file_id) = 16),
  final_name TEXT NOT NULL,
  contract_id TEXT NOT NULL CHECK(contract_id = 'docx'),
  publish_mode TEXT CHECK(publish_mode IS NULL OR publish_mode IN ('create','replace')),
  expected_previous_hash TEXT CHECK(expected_previous_hash IS NULL OR length(expected_previous_hash) > 0),
  cleanup_state TEXT NOT NULL CHECK(cleanup_state IN ('pending','complete','attention')),
  updated_at TEXT NOT NULL,
  CHECK(CASE
    WHEN publish_mode IS NULL THEN expected_previous_hash IS NULL
    WHEN publish_mode = 'create' THEN expected_previous_hash IS NULL
    WHEN publish_mode = 'replace' THEN expected_previous_hash IS NOT NULL
    ELSE 0
  END)
);

COMMIT;
