PRAGMA foreign_keys = ON;
BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS jobs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('queued','preparing','running','paused','completed','failed','cancelled','rolling_back','rolled_back')),
  progress REAL CHECK(progress IS NULL OR (progress >= 0.0 AND progress <= 1.0)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  error_code TEXT,
  error_message_key TEXT,
  rollback_available INTEGER NOT NULL DEFAULT 0 CHECK(rollback_available IN (0,1)),
  CHECK((error_code IS NULL) = (error_message_key IS NULL))
);
CREATE TABLE IF NOT EXISTS job_inputs (
  id INTEGER PRIMARY KEY,
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  file_name TEXT NOT NULL,
  detected_mime TEXT,
  hash TEXT
);
CREATE TABLE IF NOT EXISTS job_outputs (
  id INTEGER PRIMARY KEY,
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  file_name TEXT NOT NULL,
  detected_mime TEXT,
  hash TEXT
);
CREATE TABLE IF NOT EXISTS job_events (
  id INTEGER PRIMARY KEY,
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  sequence INTEGER NOT NULL CHECK(sequence > 0),
  timestamp TEXT NOT NULL,
  level TEXT NOT NULL CHECK(level IN ('info','warning','error')),
  code TEXT NOT NULL,
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  UNIQUE(job_id, sequence)
);
CREATE TABLE IF NOT EXISTS capabilities (
  id TEXT PRIMARY KEY,
  registry_json TEXT NOT NULL CHECK(json_valid(registry_json)),
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS adapter_status (
  id TEXT PRIMARY KEY,
  version TEXT,
  path TEXT,
  status TEXT NOT NULL,
  checked_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS profiles (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  encrypted_values BLOB NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cleanup_plans (
  id TEXT PRIMARY KEY,
  root_label TEXT NOT NULL,
  summary_json TEXT NOT NULL CHECK(json_valid(summary_json)),
  bytes_recoverable INTEGER NOT NULL CHECK(bytes_recoverable >= 0),
  state TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cleanup_actions (
  id TEXT PRIMARY KEY,
  plan_id TEXT NOT NULL REFERENCES cleanup_plans(id) ON DELETE CASCADE,
  action_type TEXT NOT NULL,
  reason TEXT NOT NULL,
  confidence REAL NOT NULL CHECK(confidence >= 0.0 AND confidence <= 1.0),
  risk TEXT NOT NULL,
  reversible INTEGER NOT NULL CHECK(reversible IN (0,1))
);
CREATE TABLE IF NOT EXISTS recovery_entries (
  id TEXT PRIMARY KEY,
  original_path_redacted TEXT NOT NULL,
  recovery_path_redacted TEXT NOT NULL,
  hash TEXT NOT NULL,
  size INTEGER NOT NULL CHECK(size >= 0),
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  state TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL CHECK(json_valid(value_json)),
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS audit_events (
  id TEXT PRIMARY KEY,
  action TEXT NOT NULL,
  timestamp TEXT NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json))
);

CREATE INDEX IF NOT EXISTS idx_jobs_state_updated_at ON jobs(state, updated_at DESC, id ASC);
CREATE INDEX IF NOT EXISTS idx_job_inputs_job_id ON job_inputs(job_id);
CREATE INDEX IF NOT EXISTS idx_job_outputs_job_id ON job_outputs(job_id);
CREATE INDEX IF NOT EXISTS idx_job_events_job_sequence ON job_events(job_id, sequence);
CREATE INDEX IF NOT EXISTS idx_cleanup_actions_plan_id ON cleanup_actions(plan_id);
CREATE INDEX IF NOT EXISTS idx_recovery_entries_job_id ON recovery_entries(job_id);

COMMIT;
