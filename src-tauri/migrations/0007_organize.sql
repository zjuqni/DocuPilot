CREATE TABLE IF NOT EXISTS rename_batches (
  id TEXT PRIMARY KEY REFERENCES jobs(id),
  created_at TEXT NOT NULL,
  phase TEXT NOT NULL CHECK(phase IN ('staging','publishing','applied','returning','restoring')),
  entries TEXT NOT NULL CHECK(json_valid(entries))
);
