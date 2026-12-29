-- Additive recovery coordinates for Phase 2A publication. Kept separate so
-- this migration is idempotent on installations which already ran 0002.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS conversion_recovery (
  job_id TEXT PRIMARY KEY REFERENCES conversion_journal(job_id) ON DELETE CASCADE,
  staging_path TEXT NOT NULL,
  destination_path TEXT NOT NULL,
  backup_path TEXT,
  backup_hash TEXT,
  updated_at TEXT NOT NULL
);
COMMIT;
