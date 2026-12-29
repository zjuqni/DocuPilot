CREATE TABLE IF NOT EXISTS workspace_outputs (
  job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  hash TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS local_recovery (
  id TEXT PRIMARY KEY REFERENCES jobs(id),
  original TEXT NOT NULL,
  hash TEXT NOT NULL,
  size INTEGER NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS repeat_conversions (
  job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
  request TEXT NOT NULL CHECK(json_valid(request))
);
