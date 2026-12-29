PRAGMA foreign_keys = ON;
BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS media_tool_use (
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  tool TEXT NOT NULL CHECK(tool IN('ffmpeg','ffprobe')),
  resolver_kind TEXT NOT NULL CHECK(resolver_kind IN('direct','chocolatey-shim')),
  requested_path TEXT NOT NULL,
  requested_sha256 TEXT NOT NULL,
  canonical_path TEXT NOT NULL,
  canonical_size INTEGER NOT NULL,
  volume_serial BLOB NOT NULL CHECK(typeof(volume_serial)='blob' AND length(volume_serial)=8),
  pre_file_id BLOB NOT NULL CHECK(typeof(pre_file_id)='blob' AND length(pre_file_id)=16),
  pre_sha256 TEXT NOT NULL,
  post_file_id BLOB CHECK(post_file_id IS NULL OR (typeof(post_file_id)='blob' AND length(post_file_id)=16)),
  post_sha256 TEXT,
  version_line TEXT NOT NULL,
  configuration_sha256 TEXT NOT NULL,
  checked_at TEXT NOT NULL,
  accepted_at TEXT,
  PRIMARY KEY(job_id,tool)
);

CREATE TABLE IF NOT EXISTS media_job_details (
  job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
  route_id TEXT NOT NULL CHECK(route_id IN (
    'gif-to-mp4','gif-to-webp','mp3-to-wav','wav-to-mp3','flac-to-mp3',
    'mp3-to-aac','wav-to-flac','m4a-to-mp3','ogg-to-mp3','aiff-to-mp3',
    'mp4-to-avi','avi-to-mp4','mov-to-mp4','mkv-to-mp4','webm-to-mp4'
  )),
  output_extension TEXT NOT NULL,
  output_mime TEXT NOT NULL,
  options_json TEXT NOT NULL,
  validation_json TEXT NOT NULL
);

COMMIT;
