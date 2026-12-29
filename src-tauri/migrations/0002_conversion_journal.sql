-- Phase 2 slice: durable publication intent. Paths never enter the event log.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS conversion_journal (
  job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
  state TEXT NOT NULL CHECK(state IN ('staged','validated','publishing','published','rolled_back','failed')),
  input_hash TEXT NOT NULL,
  staged_hash TEXT,
  output_name TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_conversion_journal_state ON conversion_journal(state, updated_at ASC);
COMMIT;
