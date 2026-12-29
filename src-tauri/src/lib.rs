use chrono::Utc;
use rusqlite::{
    params,
    types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef},
    Connection,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

#[cfg(windows)]
use publication::{
    probe_recovery_artifact, safe_final_name, CleanupState, DestinationPermit, OutputContractId,
    PublishMode, RecoveryArtifactState, SealedArtifact, SealedDestination, SealedPreimage,
    SealedSandbox, ValidatedSha256,
};

mod cleaner;
mod organize;
mod workspace;
#[cfg(not(windows))]
use workspace::{create_conversion_job, open_job_output_directory};
pub mod media_contract;
pub mod media_parser;
pub mod media_plan;
mod media_tools;
#[cfg(windows)]
pub mod publication;
mod secure_process;

#[cfg(windows)]
use std::{
    ffi::{c_void, OsStr},
    mem,
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle},
    },
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, SetHandleInformation, GENERIC_READ, HANDLE, HANDLE_FLAG_INHERIT,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
    Storage::FileSystem::{
        CreateFileW, FileIdInfo, FlushFileBuffers, GetFileInformationByHandleEx,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_INFO, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    },
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
    System::Pipes::CreatePipe,
    System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, UpdateProcThreadAttribute, WaitForSingleObject,
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
        PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
        STARTF_USESTDHANDLES, STARTUPINFOEXW,
    },
};

const CAPABILITIES_JSON: &str = include_str!("../../src/capabilities.json");
const TXT_ACTIVE_PROCESS_LIMIT: u32 = 2;
const _: () = assert!(TXT_ACTIVE_PROCESS_LIMIT <= 2);
#[cfg(test)]
static TEST_FAIL_STAGED_SYNC_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
/// 1=after durable publishing intent, 2=after namespace mutation,
/// 3=after postcondition validation before terminal persistence.
#[cfg(test)]
static TEST_POST_COMMIT_FAILURE_SEAM: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static TEST_POST_COMMIT_FAILURE_MUTEX: Mutex<()> = Mutex::new(());
#[cfg(test)]
static TEST_POST_COMMIT_FAILURE_SOURCE: Mutex<Option<PathBuf>> = Mutex::new(None);
#[cfg(test)]
type ResolverFilesystemHook = Arc<(Mutex<(bool, bool)>, Condvar)>;
#[cfg(test)]
static TEST_RESOLVER_FILESYSTEM_HOOK: Mutex<Option<ResolverFilesystemHook>> = Mutex::new(None);
#[cfg(test)]
static TEST_STAGED_VALIDATION_HOOK: Mutex<Option<ResolverFilesystemHook>> = Mutex::new(None);
#[cfg(test)]
static TEST_OUTPUT_RESOLUTION_HOOK: Mutex<Option<ResolverFilesystemHook>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    static TEST_FAIL_RECOVERY_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_foundation.sql"),
    include_str!("../migrations/0002_conversion_journal.sql"),
    include_str!("../migrations/0003_conversion_recovery.sql"),
    include_str!("../migrations/0004_media_contract.sql"),
    include_str!("../migrations/0005_conversion_recovery_v2.sql"),
    include_str!("../migrations/0006_workspace.sql"),
    include_str!("../migrations/0007_organize.sql"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DomainError {
    pub code: String,
    pub message_key: String,
    pub safe_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}
impl DomainError {
    fn new(code: &str, key: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message_key: key.into(),
            safe_message: message.into(),
            details: None,
        }
    }
}
type DomainResult<T> = Result<T, DomainError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub id: String,
    pub display_name_key: String,
    pub category: String,
    pub input_formats: Vec<String>,
    pub output_formats: Vec<String>,
    pub adapter_id: String,
    pub fidelity: String,
    pub options_schema: serde_json::Value,
    pub required_tools: Vec<String>,
    pub preflight_checks: Vec<String>,
    pub output_validators: Vec<String>,
}
#[derive(Deserialize)]
struct CapabilityRoot {
    version: u32,
    capabilities: Vec<Capability>,
}
pub fn capabilities() -> DomainResult<Vec<Capability>> {
    let root: CapabilityRoot = serde_json::from_str(CAPABILITIES_JSON).map_err(|_| {
        DomainError::new(
            "REGISTRY_INVALID",
            "error.registry",
            "The capability registry is invalid.",
        )
    })?;
    if root.version != 1
        || root.capabilities.len() != 50
        || root.capabilities.iter().any(|c| {
            c.id.is_empty()
                || c.display_name_key.is_empty()
                || c.input_formats.is_empty()
                || c.output_formats.is_empty()
                || c.required_tools.is_empty()
                || !matches!(
                    c.fidelity.as_str(),
                    "lossless" | "lossy-media" | "structural" | "rendered" | "semantic"
                )
                || c.options_schema
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    != Some("object")
                || c.options_schema
                    .get("properties")
                    .and_then(serde_json::Value::as_object)
                    .is_none_or(|properties| properties.is_empty())
                || c.options_schema.get("additionalProperties")
                    != Some(&serde_json::Value::Bool(false))
                || c.output_validators.is_empty()
        })
        || root
            .capabilities
            .iter()
            .map(|c| &c.id)
            .collect::<HashSet<_>>()
            .len()
            != 50
    {
        return Err(DomainError::new(
            "REGISTRY_INVALID",
            "error.registry",
            "The capability registry does not meet its contract.",
        ));
    }
    Ok(root.capabilities)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileAsset {
    pub id: String,
    pub canonical_path: String,
    pub name: String,
    pub extension: String,
    pub detected_mime: String,
    pub size: u64,
    pub created_at: Option<String>,
    pub modified_at: String,
    pub hash: String,
    pub safe_metadata: serde_json::Value,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    pub id: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub status: String,
    pub capabilities: Vec<String>,
    pub safe_command: String,
    pub checked_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Preparing,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
    RollingBack,
    RolledBack,
}

impl JobStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::RollingBack => "rolling_back",
            Self::RolledBack => "rolled_back",
        }
    }
}

impl ToSql for JobStatus {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

impl FromSql for JobStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let value = value.as_str()?;
        match value {
            "queued" => Ok(Self::Queued),
            "preparing" => Ok(Self::Preparing),
            "running" => Ok(Self::Running),
            "paused" => Ok(Self::Paused),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "rolling_back" => Ok(Self::RollingBack),
            "rolled_back" => Ok(Self::RolledBack),
            _ => Err(FromSqlError::Other(Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid job status",
            )))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub state: JobStatus,
    pub progress: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
    pub error: Option<DomainError>,
    pub rollback_available: bool,
    #[serde(default)]
    pub retry_available: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub language: String,
    pub theme: String,
    pub output_directory: String,
    pub naming_policy: String,
    pub concurrency: u8,
    pub recovery_directory: String,
    pub recovery_limit_mb: u32,
    pub history_retention_days: u32,
    pub temporary_retention_days: u32,
    pub adapter_paths: serde_json::Value,
    pub whisper_model: String,
    pub voice: String,
    pub ocr_packages: Vec<String>,
    pub reduced_motion: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobEvent {
    pub sequence: u64,
    pub timestamp: String,
    pub level: String,
    pub code: String,
    pub payload: serde_json::Value,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub encrypted_values: String,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedField {
    pub page: u32,
    pub rect: [f64; 4],
    pub field_type: String,
    pub label: String,
    pub confidence: f64,
    pub mapped_value: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPlan {
    pub id: String,
    pub root: String,
    pub summary: String,
    pub bytes_recoverable: u64,
    pub state: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupAction {
    pub id: String,
    pub action_type: String,
    pub origin: String,
    pub destination: Option<String>,
    pub reason: String,
    pub confidence: f64,
    pub risk: String,
    pub reversible: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryEntry {
    pub id: String,
    pub original_path: String,
    pub recovery_path: String,
    pub hash: String,
    pub size: u64,
    pub job_id: String,
    pub state: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderDocument {
    pub id: String,
    pub pages: u32,
    pub blocks: u32,
    pub ocr: bool,
    pub confidence: Option<f64>,
    pub headings: Vec<String>,
    pub bookmarks: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    pub id: String,
    pub strategy: String,
    pub inputs: Vec<String>,
    pub filters: Vec<String>,
    pub statistics: serde_json::Value,
    pub changes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: String,
    pub action: String,
    pub timestamp: String,
    pub safe_metadata: serde_json::Value,
}
impl Default for Settings {
    fn default() -> Self {
        let language = std::env::var("DOCUPILOT_LANGUAGE")
            .ok()
            .filter(|lang| matches!(lang.as_str(), "es" | "en"))
            .unwrap_or_else(|| locale_language(sys_locale::get_locale().as_deref()).into());
        Self {
            language,
            theme: "dark".into(),
            output_directory: String::new(),
            naming_policy: "number".into(),
            concurrency: 1,
            recovery_directory: String::new(),
            recovery_limit_mb: 512,
            history_retention_days: 30,
            temporary_retention_days: 7,
            adapter_paths: serde_json::json!({}),
            whisper_model: String::new(),
            voice: String::new(),
            ocr_packages: vec!["eng".into(), "spa".into()],
            reduced_motion: false,
        }
    }
}
fn locale_language(locale: Option<&str>) -> &'static str {
    if locale.is_some_and(|value| value.to_ascii_lowercase().starts_with("es-")) {
        "es"
    } else {
        "en"
    }
}

pub struct AppState {
    db: Arc<Mutex<Connection>>,
    runtimes: Arc<Mutex<HashMap<String, Arc<ActiveRuntime>>>>,
}
struct ActiveRuntime {
    phase: Mutex<RuntimePhase>,
    done: (Mutex<bool>, Condvar),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RuntimePhase {
    Running,
    CancelRequested,
    Committing,
    Finished,
}
impl ActiveRuntime {
    fn new() -> Self {
        Self {
            phase: Mutex::new(RuntimePhase::Running),
            done: (Mutex::new(false), Condvar::new()),
        }
    }
    fn is_cancelled(&self) -> bool {
        *self.phase.lock().expect("runtime phase") == RuntimePhase::CancelRequested
    }
    fn request_cancel(&self) {
        let mut phase = self.phase.lock().expect("runtime phase");
        if *phase == RuntimePhase::Committing || *phase == RuntimePhase::Finished {
            return;
        }
        *phase = RuntimePhase::CancelRequested;
    }
    fn finish(&self) {
        *self.phase.lock().expect("runtime phase") = RuntimePhase::Finished;
        let (lock, cv) = &self.done;
        *lock.lock().expect("runtime done mutex") = true;
        cv.notify_all();
    }
    fn begin_commit(&self) -> bool {
        let mut phase = self.phase.lock().expect("runtime phase");
        if *phase != RuntimePhase::Running {
            return false;
        }
        *phase = RuntimePhase::Committing;
        true
    }
    fn wait_done(&self, timeout: Duration) -> bool {
        let (lock, cv) = &self.done;
        let done = lock.lock().expect("runtime done mutex");
        cv.wait_timeout_while(done, timeout, |value| !*value)
            .expect("runtime wait")
            .0
            .to_owned()
    }
}
impl AppState {
    fn new(path: &Path) -> DomainResult<Self> {
        let connection = Connection::open(path).map_err(|_| db_error())?;
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration)
                .map_err(|_| db_error())?;
        }
        recover_interrupted(&connection).map_err(|_| db_error())?;
        let retention = get_settings_from_db(&connection)
            .map(|s| s.history_retention_days)
            .unwrap_or(30);
        connection.execute("DELETE FROM jobs WHERE state IN ('completed','rolled_back','failed','cancelled') AND julianday(updated_at)<julianday('now')-?1 AND NOT EXISTS (SELECT 1 FROM rename_batches WHERE id=jobs.id) AND NOT EXISTS (SELECT 1 FROM local_recovery WHERE id=jobs.id) AND NOT EXISTS (SELECT 1 FROM conversion_journal WHERE job_id=jobs.id)",[retention]).map_err(|_|db_error())?;
        for cap in capabilities()? {
            let serialized = serde_json::to_string(&cap).map_err(|_| {
                DomainError::new(
                    "REGISTRY_INVALID",
                    "error.registry",
                    "The capability registry cannot be stored.",
                )
            })?;
            connection.execute("INSERT OR REPLACE INTO capabilities (id, registry_json, updated_at) VALUES (?1, ?2, ?3)", params![cap.id, serialized, now()]).map_err(|_| db_error())?;
        }
        Ok(Self {
            db: Arc::new(Mutex::new(connection)),
            runtimes: Arc::new(Mutex::new(HashMap::new())),
        })
    }
}
fn now() -> String {
    Utc::now().to_rfc3339()
}
fn db_error() -> DomainError {
    DomainError::new(
        "STORAGE_UNAVAILABLE",
        "error.storage",
        "Local storage is unavailable.",
    )
}

fn insert_job_event(
    db: &rusqlite::Transaction<'_>,
    job_id: &str,
    level: &str,
    code: &str,
) -> Result<(), rusqlite::Error> {
    db.execute(
        "INSERT INTO job_events (job_id, sequence, timestamp, level, code, payload_json) \
         VALUES (?1, COALESCE((SELECT MAX(sequence) + 1 FROM job_events WHERE job_id = ?1), 1), ?2, ?3, ?4, '{}')",
        params![job_id, now(), level, code],
    )?;
    Ok(())
}

fn recover_interrupted(db: &Connection) -> Result<(), rusqlite::Error> {
    #[cfg(windows)]
    recover_conversion_journals(db)?;
    let transaction = db.unchecked_transaction()?;
    let mut statement = transaction.prepare(
        "SELECT id FROM jobs WHERE state IN ('queued','preparing','running','paused') ORDER BY id ASC",
    )?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    for id in ids {
        transaction.execute(
            "UPDATE jobs SET state = 'failed', error_code = 'INTERRUPTED_BY_SHUTDOWN', \
             error_message_key = 'job.interrupted', updated_at = ?1 WHERE id = ?2",
            params![now(), id],
        )?;
        insert_job_event(&transaction, &id, "warning", "INTERRUPTED_BY_SHUTDOWN")?;
        transaction.execute(
            "UPDATE conversion_journal SET state = 'failed', updated_at = ?1 WHERE job_id = ?2 AND state IN ('staged','validated','publishing')",
            params![now(), id],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

#[allow(dead_code)] // retained only for historical test fixtures; v2 recovery never calls it
fn restore_recovery_backup(
    backup: &Path,
    destination: &Path,
    expected_hash: &str,
) -> DomainResult<()> {
    if sha256_path(backup).ok().as_deref() != Some(expected_hash) {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The recovery backup could not be verified.",
        ));
    }
    let parent = destination.parent().ok_or_else(|| {
        conversion_error(
            "RECOVERY_FAILED",
            "The recovery destination is unavailable.",
        )
    })?;
    let restore = parent.join(format!(".docupilot-restore-{}.docx", Uuid::new_v4()));
    fs::copy(backup, &restore).map_err(|_| {
        conversion_error(
            "RECOVERY_FAILED",
            "The recovery backup could not be restored.",
        )
    })?;
    if let Err(error) = sync_recovery_backup_file(&restore) {
        let _ = fs::remove_file(&restore);
        return Err(error);
    }
    if sha256_path(&restore).ok().as_deref() != Some(expected_hash) {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The recovery backup did not match its expected hash.",
        ));
    }
    #[cfg(windows)]
    if destination.exists() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let destination_wide = wide(destination);
        let restore_wide = wide(&restore);
        if unsafe {
            ReplaceFileW(
                destination_wide.as_ptr(),
                restore_wide.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(conversion_error(
                "RECOVERY_FAILED",
                "The recovery backup could not be restored.",
            ));
        }
    } else {
        fs::rename(&restore, destination).map_err(|_| {
            conversion_error(
                "RECOVERY_FAILED",
                "The recovery backup could not be restored.",
            )
        })?;
    }
    #[cfg(not(windows))]
    fs::rename(&restore, destination).map_err(|_| {
        conversion_error(
            "RECOVERY_FAILED",
            "The recovery backup could not be restored.",
        )
    })?;
    if sha256_path(destination).ok().as_deref() != Some(expected_hash) {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The restored output did not match its expected hash.",
        ));
    }
    #[cfg(windows)]
    flush_commit_directory(parent)?;
    Ok(())
}

#[cfg(windows)]
fn recover_conversion_journals(db: &Connection) -> Result<(), rusqlite::Error> {
    // v1 rows are deliberately never opened, canonicalized, hashed, removed,
    // or restored.  They predate sealed coordinates and must be surfaced for a
    // human rather than treated as filesystem authority.
    let mut statement = db.prepare("SELECT j.job_id,j.state,j.staged_hash,v.parent_path,v.parent_volume_serial,v.parent_file_id,v.final_name,v.contract_id,v.publish_mode,v.expected_previous_hash,v.cleanup_state FROM conversion_journal j LEFT JOIN conversion_recovery_v2 v ON v.job_id=j.job_id WHERE j.state IN ('staged','validated','publishing')")?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<Vec<u8>>>(4)?,
                row.get::<_, Option<Vec<u8>>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    for (
        id,
        phase,
        staged_hash,
        parent,
        volume,
        file_id,
        final_name,
        contract,
        mode,
        expected,
        cleanup,
    ) in rows
    {
        let attention = |db: &Connection| -> Result<(), rusqlite::Error> {
            let transaction = db.unchecked_transaction()?;
            transaction.execute(
                "UPDATE conversion_journal SET state='failed',updated_at=?1 WHERE job_id=?2",
                params![now(), id],
            )?;
            transaction.execute("UPDATE jobs SET state='failed',error_code='RECOVERY_NEEDS_ATTENTION',error_message_key='job.interrupted',updated_at=?1 WHERE id=?2", params![now(), id])?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'error','RECOVERY_NEEDS_ATTENTION','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='RECOVERY_NEEDS_ATTENTION')", params![id, now()])?;
            transaction.commit()
        };
        let (
            Some(parent),
            Some(volume),
            Some(file_id),
            Some(final_name),
            Some(contract),
            Some(cleanup),
        ) = (parent, volume, file_id, final_name, contract, cleanup)
        else {
            attention(db)?;
            continue;
        };
        let Ok(contract) = OutputContractId::from_persisted(&contract) else {
            attention(db)?;
            continue;
        };
        let persisted_final_name = final_name;
        let Some(stem) = persisted_final_name.strip_suffix(".docx") else {
            attention(db)?;
            continue;
        };
        let Ok(final_name) = safe_final_name(stem, contract) else {
            attention(db)?;
            continue;
        };
        if final_name.as_str() != persisted_final_name
            || volume.len() != 8
            || file_id.len() != 16
            || CleanupState::from_persisted(&cleanup).is_err()
        {
            attention(db)?;
            continue;
        }
        let Ok(destination) = SealedDestination::seal(Path::new(&parent), final_name, contract)
        else {
            attention(db)?;
            continue;
        };
        let (actual_volume, actual_file_id) = destination.identity_bytes();
        if actual_volume.as_slice() != volume.as_slice()
            || actual_file_id.as_slice() != file_id.as_slice()
        {
            attention(db)?;
            continue;
        }
        let Ok(_permit) = DestinationPermit::acquire(&destination, || false) else {
            attention(db)?;
            continue;
        };
        let uuid = match Uuid::parse_str(&id) {
            Ok(value) => value,
            Err(_) => {
                attention(db)?;
                continue;
            }
        };
        // Absence is the sole safe no-sandbox condition (the durable intent
        // can have survived a crash before `create_dir`).  Any extant but
        // unopenable/reparse/drifted sandbox is preserved for attention.
        let sandbox = match fs::symlink_metadata(destination.staging_directory(uuid)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => {
                attention(db)?;
                continue;
            }
            Ok(_) => match SealedSandbox::open(&destination, uuid) {
                Ok(value) => Some(value),
                Err(_) => {
                    attention(db)?;
                    continue;
                }
            },
        };
        if phase == "staged" || phase == "validated" {
            let transaction = db.unchecked_transaction()?;
            transaction.execute(
                "UPDATE conversion_journal SET state='rolled_back',updated_at=?1 WHERE job_id=?2",
                params![now(), id],
            )?;
            transaction.execute("UPDATE jobs SET state='failed',error_code='INTERRUPTED_BY_SHUTDOWN',error_message_key='job.interrupted',updated_at=?1 WHERE id=?2", params![now(), id])?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'warning','RECOVERY_ROLLED_BACK','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='RECOVERY_ROLLED_BACK')", params![id, now()])?;
            transaction.commit()?;
            if let Some(sandbox) = sandbox {
                cleanup_sandbox_v2(db, &id, &destination, sandbox);
            } else {
                db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2", params![now(), id])?;
            }
            continue;
        }
        let staged_hash = match staged_hash
            .as_deref()
            .ok_or(())
            .and_then(|value| ValidatedSha256::parse(value).map_err(|_| ()))
        {
            Ok(value) => value,
            Err(()) => {
                attention(db)?;
                continue;
            }
        };
        let mode = match mode
            .as_deref()
            .ok_or(())
            .and_then(|value| PublishMode::from_persisted(value).map_err(|_| ()))
        {
            Ok(value) => value,
            Err(()) => {
                attention(db)?;
                continue;
            }
        };
        let destination_path = destination.final_path();
        let destination_artifact = probe_recovery_artifact(&destination_path);
        let destination_hash = match &destination_artifact {
            RecoveryArtifactState::Sealed(value) => ValidatedSha256::parse(value.hash()).ok(),
            RecoveryArtifactState::Missing | RecoveryArtifactState::Unsafe => None,
        };
        let destination_unsafe = matches!(destination_artifact, RecoveryArtifactState::Unsafe);
        let native_valid = match &destination_artifact {
            RecoveryArtifactState::Sealed(value) => {
                value.revalidate().is_ok()
                    && contract.validate_native(&destination_path).is_ok()
                    && value.revalidate().is_ok()
            }
            RecoveryArtifactState::Missing | RecoveryArtifactState::Unsafe => false,
        };
        let expected = expected
            .as_deref()
            .and_then(|value| ValidatedSha256::parse(value).ok());
        let mut backup_artifact = sandbox
            .as_ref()
            .map(|value| probe_recovery_artifact(&value.backup_path(contract)));
        let backup = backup_artifact.as_ref().and_then(|state| match state {
            RecoveryArtifactState::Sealed(value) => ValidatedSha256::parse(value.hash()).ok(),
            RecoveryArtifactState::Missing | RecoveryArtifactState::Unsafe => None,
        });
        let decision = publication::decide_recovery(publication::RecoveryEvidence {
            coordinate_verified: sandbox.is_some() && !destination_unsafe,
            destination_hash: destination_hash.as_ref(),
            staged_hash: Some(&staged_hash),
            destination_native_valid: native_valid,
            mode: Some(mode),
            expected_previous_hash: expected.as_ref(),
            backup_hash: backup.as_ref(),
            backup_matches_expected: backup == expected && backup.is_some(),
        });
        let mark_rolled_back = |db: &Connection| -> Result<(), rusqlite::Error> {
            let transaction = db.unchecked_transaction()?;
            transaction.execute(
                "UPDATE conversion_journal SET state='rolled_back',updated_at=?1 WHERE job_id=?2",
                params![now(), id],
            )?;
            transaction.execute("UPDATE jobs SET state='failed',error_code='INTERRUPTED_BY_SHUTDOWN',error_message_key='job.interrupted',updated_at=?1 WHERE id=?2", params![now(), id])?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'warning','RECOVERY_ROLLED_BACK','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='RECOVERY_ROLLED_BACK')", params![id, now()])?;
            transaction.commit()
        };
        match decision {
            publication::RecoveryDecision::CompletePublished => {
                let transaction = db.unchecked_transaction()?;
                transaction.execute(
                    "UPDATE conversion_journal SET state='published',updated_at=?1 WHERE job_id=?2",
                    params![now(), id],
                )?;
                transaction.execute(
                    "UPDATE jobs SET state='completed',progress=1.0,updated_at=?1 WHERE id=?2",
                    params![now(), id],
                )?;
                transaction.execute("INSERT INTO job_outputs (job_id,file_name,detected_mime,hash) SELECT ?1,?2,?3,?4 WHERE NOT EXISTS (SELECT 1 FROM job_outputs WHERE job_id=?1)", params![id, destination.final_name().as_str(), contract.mime(), staged_hash.canonical_hex()])?;
                transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'info','CONVERSION_PUBLISHED','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='CONVERSION_PUBLISHED')", params![id, now()])?;
                transaction.commit()?;
                // The terminal decision is now durable.  Release retained
                // destination/backup proof handles before strict cleanup may
                // remove a staged backup or the sandbox directory.
                drop(destination_artifact);
                drop(backup_artifact);
                if let Some(sandbox) = sandbox {
                    cleanup_sandbox_v2(db, &id, &destination, sandbox);
                }
            }
            publication::RecoveryDecision::AlreadyRolledBack => {
                mark_rolled_back(db)?;
                drop(destination_artifact);
                drop(backup_artifact);
                if let Some(sandbox) = sandbox {
                    cleanup_sandbox_v2(db, &id, &destination, sandbox);
                }
            }
            publication::RecoveryDecision::RestoreBackup => {
                let Some(sandbox) = sandbox else {
                    attention(db)?;
                    continue;
                };
                let restored = match (expected.as_ref(), backup_artifact.as_mut()) {
                    (Some(expected), Some(RecoveryArtifactState::Sealed(backup))) => {
                        restore_verified_backup_v2(&destination, &sandbox, expected, backup)
                    }
                    _ => Err(conversion_error(
                        "RECOVERY_BACKUP_INVALID",
                        "The recovery backup could not be verified.",
                    )),
                };
                if restored.is_err() {
                    attention(db)?;
                } else {
                    mark_rolled_back(db)?;
                    drop(destination_artifact);
                    drop(backup_artifact);
                    cleanup_sandbox_v2(db, &id, &destination, sandbox);
                }
            }
            publication::RecoveryDecision::NeedsAttention => attention(db)?,
        }
    }
    recover_pending_terminal_cleanup(db)?;
    Ok(())
}

/// Cleanup state is independent from publication terminal state.  A startup
/// after the terminal transaction but before directory removal must never
/// revisit publication; it only rehydrates the sealed coordinate and applies
/// the allowlist cleanup routine.
#[cfg(windows)]
fn recover_pending_terminal_cleanup(db: &Connection) -> Result<(), rusqlite::Error> {
    let mut statement = db.prepare("SELECT v.job_id,v.parent_path,v.parent_volume_serial,v.parent_file_id,v.final_name FROM conversion_recovery_v2 v JOIN conversion_journal j ON j.job_id=v.job_id JOIN jobs x ON x.id=v.job_id WHERE v.cleanup_state='pending' AND j.state IN ('published','rolled_back','failed') AND x.state IN ('completed','failed','cancelled')")?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    for (id, parent, volume, file_id, final_name) in rows {
        let attention = || -> Result<(), rusqlite::Error> {
            let transaction = db.unchecked_transaction()?;
            transaction.execute("UPDATE conversion_recovery_v2 SET cleanup_state='attention',updated_at=?1 WHERE job_id=?2 AND cleanup_state='pending'", params![now(), id])?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'error','CLEANUP_NEEDS_ATTENTION','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='CLEANUP_NEEDS_ATTENTION')", params![id, now()])?;
            transaction.commit()
        };
        let Some(stem) = final_name.strip_suffix(".docx") else {
            attention()?;
            continue;
        };
        let Ok(name) = safe_final_name(stem, OutputContractId::Docx) else {
            attention()?;
            continue;
        };
        if name.as_str() != final_name || volume.len() != 8 || file_id.len() != 16 {
            attention()?;
            continue;
        }
        let Ok(destination) =
            SealedDestination::seal(Path::new(&parent), name, OutputContractId::Docx)
        else {
            attention()?;
            continue;
        };
        let (actual_volume, actual_file_id) = destination.identity_bytes();
        if actual_volume.as_slice() != volume.as_slice()
            || actual_file_id.as_slice() != file_id.as_slice()
        {
            attention()?;
            continue;
        }
        let Ok(_permit) = DestinationPermit::acquire(&destination, || false) else {
            attention()?;
            continue;
        };
        let Ok(uuid) = Uuid::parse_str(&id) else {
            attention()?;
            continue;
        };
        match fs::symlink_metadata(destination.staging_directory(uuid)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2", params![now(), id])?;
            }
            Err(_) => attention()?,
            Ok(_) => match SealedSandbox::open(&destination, uuid) {
                Ok(sandbox) => cleanup_sandbox_v2(db, &id, &destination, sandbox),
                Err(_) => attention()?,
            },
        }
    }
    Ok(())
}
fn job_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    let code: Option<String> = row.get(6)?;
    let key: Option<String> = row.get(7)?;
    Ok(Job {
        id: row.get(0)?,
        kind: row.get(1)?,
        state: row.get(2)?,
        progress: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        error: code.map(|value| {
            DomainError::new(
                &value,
                key.as_deref().unwrap_or("error.job"),
                "The job did not complete.",
            )
        }),
        retry_available: row.get::<_, i64>(9).unwrap_or_default() != 0,
        rollback_available: row.get::<_, i64>(8)? != 0,
    })
}
fn get_job_from_db(db: &Connection, id: &str) -> DomainResult<Job> {
    db.query_row("SELECT id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available FROM jobs WHERE id=?1", [id], job_from_row).map_err(|_| DomainError::new("JOB_NOT_FOUND", "error.notFound", "The requested job was not found."))
}
fn allowed_transition(from: JobStatus, to: JobStatus) -> bool {
    matches!(
        (from, to),
        (JobStatus::Queued, JobStatus::Preparing)
            | (JobStatus::Queued, JobStatus::Cancelled)
            | (JobStatus::Preparing, JobStatus::Running)
            | (JobStatus::Preparing, JobStatus::Cancelled)
            | (JobStatus::Running, JobStatus::Paused)
            | (JobStatus::Running, JobStatus::Completed)
            | (JobStatus::Running, JobStatus::Failed)
            | (JobStatus::Running, JobStatus::Cancelled)
            | (JobStatus::Paused, JobStatus::Running)
            | (JobStatus::Paused, JobStatus::Cancelled)
            | (JobStatus::Failed, JobStatus::Queued)
            | (JobStatus::Cancelled, JobStatus::Queued)
            | (JobStatus::Completed, JobStatus::RollingBack)
            | (JobStatus::RollingBack, JobStatus::RolledBack)
            | (JobStatus::RollingBack, JobStatus::Failed)
    )
}
fn transition(db: &Connection, id: &str, target: JobStatus) -> DomainResult<Job> {
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    let current = transaction
        .query_row(
            "SELECT id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available FROM jobs WHERE id=?1",
            [id],
            job_from_row,
        )
        .map_err(|_| DomainError::new("JOB_NOT_FOUND", "error.notFound", "The requested job was not found."))?;
    if target == JobStatus::RollingBack
        && (current.state != JobStatus::Completed || !current.rollback_available)
    {
        return Err(DomainError::new(
            "ROLLBACK_UNAVAILABLE",
            "error.rollbackUnavailable",
            "Rollback is unavailable for this job.",
        ));
    }
    if !allowed_transition(current.state, target) {
        return Err(DomainError::new(
            "JOB_TRANSITION_INVALID",
            "error.jobTransition",
            "That job action is not available in its current state.",
        ));
    }
    let retrying = matches!(
        (current.state, target),
        (JobStatus::Failed | JobStatus::Cancelled, JobStatus::Queued)
    );
    transaction
        .execute(
            "UPDATE jobs SET state = ?1, progress = CASE WHEN ?2 THEN NULL ELSE progress END, \
             error_code = CASE WHEN ?2 THEN NULL ELSE error_code END, \
             error_message_key = CASE WHEN ?2 THEN NULL ELSE error_message_key END, \
             updated_at = ?3 WHERE id = ?4",
            params![target, retrying, now(), id],
        )
        .map_err(|_| db_error())?;
    let event_code = if retrying {
        "JOB_RETRIED"
    } else {
        match target {
            JobStatus::Queued => "JOB_QUEUED",
            JobStatus::Preparing => "JOB_PREPARING",
            JobStatus::Running => "JOB_RUNNING",
            JobStatus::Paused => "JOB_PAUSED",
            JobStatus::Completed => "JOB_COMPLETED",
            JobStatus::Failed => "JOB_FAILED",
            JobStatus::Cancelled => "JOB_CANCELLED",
            JobStatus::RollingBack => "JOB_ROLLING_BACK",
            JobStatus::RolledBack => "JOB_ROLLED_BACK",
        }
    };
    insert_job_event(&transaction, id, "info", event_code).map_err(|_| db_error())?;
    transaction.commit().map_err(|_| db_error())?;
    get_job_from_db(db, id)
}
const PREFIX_BYTES: usize = 8192;
const ZIP_MAX_ENTRIES: usize = 2048;
const ZIP_MAX_NAME_BYTES: usize = 1024;
const ZIP_MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const ZIP_MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const ZIP_MAX_RATIO: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(windows)]
    volume_serial_number: u64,
    #[cfg(windows)]
    file_id: [u8; 16],
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct FileSnapshot {
    size: u64,
    modified: SystemTime,
    identity: Option<FileIdentity>,
}

struct TextProbe {
    valid_utf8: bool,
    pending: Vec<u8>,
    bytes: u64,
    controls: u64,
}

impl TextProbe {
    fn new() -> Self {
        Self {
            valid_utf8: true,
            pending: Vec::new(),
            bytes: 0,
            controls: 0,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        self.bytes += chunk.len() as u64;
        self.controls += chunk
            .iter()
            .filter(|byte| {
                (**byte < 0x20 && !matches!(**byte, b'\t' | b'\n' | b'\r')) || **byte == 0x7f
            })
            .count() as u64;
        if !self.valid_utf8 {
            return;
        }

        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(chunk);
        match std::str::from_utf8(&bytes) {
            Ok(_) => {}
            Err(error) if error.error_len().is_none() => {
                self.pending
                    .extend_from_slice(&bytes[error.valid_up_to()..]);
            }
            Err(_) => self.valid_utf8 = false,
        }
    }

    fn is_text(&self) -> bool {
        self.bytes > 0
            && self.valid_utf8
            && self.pending.is_empty()
            && self.controls <= self.bytes / 100
    }
}

enum Detection {
    Known { mime: String, kind: &'static str },
    Zip,
    Unknown,
}

fn sniff_mime(prefix: &[u8]) -> Detection {
    if prefix.get(60..68) == Some(b"BOOKMOBI") {
        return Detection::Known {
            mime: "application/x-mobipocket-ebook".into(),
            kind: "magic",
        };
    }
    if prefix.starts_with(b"%PDF-") {
        Detection::Known {
            mime: "application/pdf".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"\x89PNG\r\n\x1a\n") {
        Detection::Known {
            mime: "image/png".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WEBP") {
        Detection::Known {
            mime: "image/webp".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WAVE") {
        Detection::Known {
            mime: "audio/wav".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"\xff\xd8\xff") {
        Detection::Known {
            mime: "image/jpeg".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"ID3") {
        Detection::Known {
            mime: "audio/mpeg".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"fLaC") {
        Detection::Known {
            mime: "audio/flac".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"OggS") {
        Detection::Known {
            mime: "audio/ogg".into(),
            kind: "magic",
        }
    } else if prefix.starts_with(b"PK\x03\x04")
        || prefix.starts_with(b"PK\x05\x06")
        || prefix.starts_with(b"PK\x07\x08")
    {
        Detection::Zip
    } else if let Some(kind) = infer::get(prefix) {
        Detection::Known {
            mime: kind.mime_type().into(),
            kind: "magic",
        }
    } else {
        Detection::Unknown
    }
}

fn archive_limit_error() -> DomainError {
    DomainError::new(
        "ARCHIVE_LIMIT_EXCEEDED",
        "error.archiveLimit",
        "The archive exceeds safe inspection limits.",
    )
}

fn inspect_zip(file: &mut fs::File) -> DomainResult<(String, &'static str)> {
    file.seek(SeekFrom::Start(0)).map_err(|_| {
        DomainError::new(
            "FILE_READ_FAILED",
            "error.path",
            "The file cannot be read safely.",
        )
    })?;
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(archive) => archive,
        Err(_) => return Ok(("application/zip".into(), "zip")),
    };
    if archive.len() > ZIP_MAX_ENTRIES {
        return Err(archive_limit_error());
    }

    let mut total = 0_u64;
    let mut content_types = false;
    let mut word_directory = false;
    let mut package_mimetype = None;
    for index in 0..archive.len() {
        let mut entry = match archive.by_index(index) {
            Ok(entry) => entry,
            Err(_) => return Ok(("application/zip".into(), "zip")),
        };
        if entry.name_raw().len() > ZIP_MAX_NAME_BYTES
            || entry.size() > ZIP_MAX_ENTRY_BYTES
            || entry.size() > entry.compressed_size().saturating_mul(ZIP_MAX_RATIO)
                && entry.compressed_size() > 0
        {
            return Err(archive_limit_error());
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(archive_limit_error)?;
        if total > ZIP_MAX_TOTAL_BYTES {
            return Err(archive_limit_error());
        }
        let name = entry.name();
        content_types |= name == "[Content_Types].xml";
        word_directory |= name.starts_with("word/");
        if name == "mimetype" && entry.size() <= 128 {
            let mut value = Vec::with_capacity(entry.size() as usize);
            entry
                .by_ref()
                .take(129)
                .read_to_end(&mut value)
                .map_err(|_| {
                    DomainError::new(
                        "FILE_READ_FAILED",
                        "error.path",
                        "The file cannot be read safely.",
                    )
                })?;
            if value.len() <= 128 {
                package_mimetype = Some(value);
            }
        }
    }
    if content_types && word_directory {
        Ok((
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".into(),
            "zip",
        ))
    } else if package_mimetype.as_deref() == Some(b"application/epub+zip") {
        Ok(("application/epub+zip".into(), "zip"))
    } else if package_mimetype.as_deref() == Some(b"application/vnd.oasis.opendocument.text") {
        Ok(("application/vnd.oasis.opendocument.text".into(), "zip"))
    } else {
        Ok(("application/zip".into(), "zip"))
    }
}

fn raw_path_is_rejected(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let folded = raw.replace('/', "\\").to_ascii_lowercase();
    raw.chars().any(char::is_control)
        || folded.starts_with("\\\\.\\")
        || folded.starts_with("\\\\?\\pipe\\")
        || folded.starts_with("\\\\?\\globalroot\\")
        || folded.starts_with("\\device\\")
}

fn snapshot(metadata: &fs::Metadata) -> DomainResult<FileSnapshot> {
    Ok(FileSnapshot {
        size: metadata.len(),
        modified: metadata.modified().map_err(|_| {
            DomainError::new(
                "FILE_READ_FAILED",
                "error.path",
                "The file cannot be read safely.",
            )
        })?,
        identity: None,
    })
}

#[cfg(windows)]
fn file_identity(file: &fs::File) -> DomainResult<FileIdentity> {
    let mut info: FILE_ID_INFO = unsafe { mem::zeroed() };
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as HANDLE,
            FileIdInfo,
            &mut info as *mut FILE_ID_INFO as *mut c_void,
            mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(conversion_error(
            "FILE_READ_FAILED",
            "The source file cannot be read.",
        ));
    }
    Ok(FileIdentity {
        volume_serial_number: info.VolumeSerialNumber,
        file_id: info.FileId.Identifier,
    })
}

#[cfg(not(windows))]
fn file_identity(file: &fs::File) -> DomainResult<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file
        .metadata()
        .map_err(|_| conversion_error("FILE_READ_FAILED", "File unavailable."))?;
    Ok(FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

fn snapshot_open_file(file: &fs::File) -> DomainResult<FileSnapshot> {
    let mut result =
        snapshot(&file.metadata().map_err(|_| {
            conversion_error("FILE_READ_FAILED", "The source file cannot be read.")
        })?)?;
    result.identity = Some(file_identity(file)?);
    Ok(result)
}

fn snapshots_match(before: FileSnapshot, after: FileSnapshot, bytes_read: u64) -> bool {
    before.size == after.size
        && before.modified == after.modified
        && before.identity == after.identity
        && before.size == bytes_read
}

fn known_extension_mime(extension: &str) -> Option<&'static str> {
    match extension {
        "pdf" => Some("application/pdf"),
        "txt" | "md" | "csv" | "log" => Some("text/plain"),
        "json" => Some("application/json"),
        "xml" => Some("application/xml"),
        "html" | "htm" => Some("text/html"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "flac" => Some("audio/flac"),
        "ogg" => Some("audio/ogg"),
        "zip" => Some("application/zip"),
        "docx" => Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "epub" => Some("application/epub+zip"),
        "odt" => Some("application/vnd.oasis.opendocument.text"),
        _ => None,
    }
}
pub fn analyze_one(path: &Path) -> DomainResult<FileAsset> {
    if raw_path_is_rejected(path) {
        return Err(DomainError::new(
            "PATH_UNAVAILABLE",
            "error.path",
            "The selected path is unavailable.",
        ));
    }
    let canonical = path.canonicalize().map_err(|_| {
        DomainError::new(
            "PATH_UNAVAILABLE",
            "error.path",
            "The selected path is unavailable.",
        )
    })?;
    let metadata = fs::metadata(&canonical).map_err(|_| {
        DomainError::new(
            "PATH_UNAVAILABLE",
            "error.path",
            "The selected path is unavailable.",
        )
    })?;
    if !metadata.is_file() {
        return Err(DomainError::new(
            "PATH_NOT_FILE",
            "error.path",
            "Only regular files can be analyzed.",
        ));
    }
    let mut file = fs::File::open(&canonical).map_err(|_| {
        DomainError::new(
            "FILE_READ_FAILED",
            "error.path",
            "The file cannot be read safely.",
        )
    })?;
    let before = snapshot(&file.metadata().map_err(|_| {
        DomainError::new(
            "FILE_READ_FAILED",
            "error.path",
            "The file cannot be read safely.",
        )
    })?)?;
    let mut prefix = [0_u8; PREFIX_BYTES];
    let read = file.read(&mut prefix).map_err(|_| {
        DomainError::new(
            "FILE_READ_FAILED",
            "error.path",
            "The file cannot be read safely.",
        )
    })?;
    let mut digest = Sha256::new();
    digest.update(&prefix[..read]);
    let mut text = TextProbe::new();
    text.push(&prefix[..read]);
    let mut bytes_read = read as u64;
    let mut buffer = [0_u8; 8192];
    loop {
        let count = file.read(&mut buffer).map_err(|_| {
            DomainError::new(
                "FILE_READ_FAILED",
                "error.path",
                "The file cannot be read safely.",
            )
        })?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        text.push(&buffer[..count]);
        bytes_read += count as u64;
    }
    let after = snapshot(&fs::metadata(&canonical).map_err(|_| {
        DomainError::new(
            "FILE_CHANGED_DURING_ANALYSIS",
            "error.path",
            "The file changed during analysis.",
        )
    })?)?;
    if !snapshots_match(before, after, bytes_read) {
        return Err(DomainError::new(
            "FILE_CHANGED_DURING_ANALYSIS",
            "error.path",
            "The file changed during analysis.",
        ));
    }
    let (detected_mime, detector_kind) = match sniff_mime(&prefix[..read]) {
        Detection::Known { mime, kind } => (mime, kind),
        Detection::Zip => inspect_zip(&mut file)?,
        Detection::Unknown if text.is_text() => ("text/plain".into(), "text"),
        Detection::Unknown => ("application/octet-stream".into(), "unknown"),
    };
    let name = canonical
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("file")
        .to_string();
    Ok(FileAsset {
        id: Uuid::new_v4().to_string(),
        canonical_path: canonical.display().to_string(),
        extension: canonical
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_lowercase(),
        detected_mime: detected_mime.clone(),
        size: before.size,
        created_at: metadata
            .created()
            .ok()
            .map(|time| chrono::DateTime::<Utc>::from(time).to_rfc3339()),
        modified_at: chrono::DateTime::<Utc>::from(before.modified).to_rfc3339(),
        hash: format!("{:x}", digest.finalize()),
        name,
        safe_metadata: serde_json::json!({
            "detectorKind": detector_kind,
            "extensionMismatch": known_extension_mime(
                canonical.extension().and_then(|value| value.to_str()).unwrap_or_default().to_lowercase().as_str()
            ).is_some_and(|expected| expected != detected_mime),
        }),
    })
}

#[tauri::command]
async fn analyze_paths(paths: Vec<String>) -> DomainResult<Vec<FileAsset>> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| analyze_one(Path::new(path)))
            .collect()
    })
    .await
    .map_err(|_| db_error())?
}

/// The only conversion schema enabled by the first Phase 2 slice.  This is a
/// closed serde type so an IPC caller cannot smuggle provider arguments or
/// unreviewed formatting switches into a worker request.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TxtToDocxRequest {
    pub asset: FileAsset,
    pub output_directory: String,
    pub collision: CollisionPolicy,
    pub options: TxtToDocxOptions,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CollisionPolicy {
    Fail,
    ReplaceWithConfirmedBackup,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TxtToDocxOptions {
    pub preserve_blank_lines: bool,
    pub line_break_mode: TxtLineBreakMode,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TxtLineBreakMode {
    Paragraph,
}

#[allow(dead_code)] // consumed by the packaged Windows executor in the next slice
#[derive(Debug, Clone)]
struct SealedTxtToDocxPlan {
    job_id: String,
    input_hash: String,
    source_proof: SourceProof,
    source_path: PathBuf,
    sandbox: PathBuf,
    copied_input: PathBuf,
    staged_output: PathBuf,
    destination: PathBuf,
    collision: CollisionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceProof {
    hash: String,
    snapshot: FileSnapshot,
}

fn conversion_error(code: &str, message: &str) -> DomainError {
    DomainError::new(code, "error.conversion", message)
}

#[allow(dead_code)] // exercised by native acceptance tests; retained for the executor boundary
fn safe_docx_name(name: &str) -> DomainResult<String> {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty() && *value != "." && *value != "..")
        .ok_or_else(|| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    if stem.chars().any(char::is_control) {
        return Err(conversion_error(
            "OUTPUT_NAME_INVALID",
            "The output name is invalid.",
        ));
    }
    Ok(format!("{stem}.docx"))
}

#[cfg(windows)]
fn sealed_destination_for_plan(plan: &SealedTxtToDocxPlan) -> DomainResult<SealedDestination> {
    let parent = plan.destination.parent().ok_or_else(|| {
        conversion_error(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "The output directory is unavailable.",
        )
    })?;
    let name = plan
        .destination
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    let stem = name
        .strip_suffix(".docx")
        .ok_or_else(|| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    let final_name = safe_final_name(stem, OutputContractId::Docx)
        .map_err(|_| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    if final_name.as_str() != name {
        return Err(conversion_error(
            "OUTPUT_NAME_INVALID",
            "The output name is invalid.",
        ));
    }
    SealedDestination::seal(parent, final_name, OutputContractId::Docx).map_err(|_| {
        conversion_error(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "The output directory is unavailable.",
        )
    })
}

fn hash_open_file(file: &mut fs::File) -> DomainResult<(String, u64)> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
    let mut digest = Sha256::new();
    let mut bytes = 0_u64;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        bytes += read as u64;
    }
    Ok((format!("{:x}", digest.finalize()), bytes))
}

#[cfg(windows)]
fn reject_reparse_point(path: &Path) -> DomainResult<()> {
    use std::os::windows::fs::MetadataExt;

    let metadata = fs::symlink_metadata(path)
        .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(conversion_error(
            "SOURCE_REPARSE_REJECTED",
            "The source file cannot be read safely.",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn reject_reparse_point(path: &Path) -> DomainResult<()> {
    if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        Ok(())
    } else {
        Err(conversion_error(
            "PATH_UNAVAILABLE",
            "Expected a regular file.",
        ))
    }
}

fn source_proof_from_path(source_path: &Path) -> DomainResult<SourceProof> {
    reject_reparse_point(source_path)?;
    let mut source = fs::File::open(source_path)
        .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
    let before = snapshot_open_file(&source)?;
    let (hash, bytes) = hash_open_file(&mut source)?;
    let after = snapshot_open_file(&source)?;
    if !snapshots_match(before, after, bytes) {
        return Err(conversion_error(
            "FILE_CHANGED_DURING_CONVERSION",
            "The source file changed during conversion.",
        ));
    }
    Ok(SourceProof {
        hash,
        snapshot: before,
    })
}

fn verify_source_proof(source_path: &Path, expected: &SourceProof) -> DomainResult<()> {
    let actual = source_proof_from_path(source_path)?;
    if actual.hash != expected.hash
        || actual.snapshot.size != expected.snapshot.size
        || actual.snapshot.modified != expected.snapshot.modified
        || actual.snapshot.identity != expected.snapshot.identity
    {
        return Err(conversion_error(
            "SOURCE_REVALIDATION_FAILED",
            "The selected file changed before conversion began.",
        ));
    }
    Ok(())
}

/// Copies through one already-open source handle. The worker receives only
/// `copied_input`, never the user's selected original path or handle.
#[allow(dead_code)] // must remain handle-based at the executor boundary
fn copy_original_to_sandbox(source_path: &Path, copied_input: &Path) -> DomainResult<SourceProof> {
    reject_reparse_point(source_path)?;
    let mut source = fs::File::open(source_path)
        .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
    let before = snapshot_open_file(&source)?;
    let mut destination = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(copied_input)
        .map_err(|_| {
            conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            )
        })?;
    let mut digest = Sha256::new();
    let mut bytes = 0_u64;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = source
            .read(&mut buffer)
            .map_err(|_| conversion_error("FILE_READ_FAILED", "The source file cannot be read."))?;
        if read == 0 {
            break;
        }
        destination.write_all(&buffer[..read]).map_err(|_| {
            conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            )
        })?;
        digest.update(&buffer[..read]);
        bytes += read as u64;
    }
    destination.sync_all().map_err(|_| {
        conversion_error(
            "SANDBOX_UNAVAILABLE",
            "The local conversion sandbox is unavailable.",
        )
    })?;
    let after = snapshot_open_file(&source)?;
    if !snapshots_match(before, after, bytes) {
        return Err(conversion_error(
            "FILE_CHANGED_DURING_CONVERSION",
            "The source file changed during conversion.",
        ));
    }
    Ok(SourceProof {
        hash: format!("{:x}", digest.finalize()),
        snapshot: before,
    })
}

#[allow(dead_code)] // retained until the Windows creation-time Job Object launcher consumes it
#[cfg(windows)]
fn sealed_txt_to_docx_plan(request: &TxtToDocxRequest) -> DomainResult<SealedTxtToDocxPlan> {
    if request.asset.detected_mime != "text/plain"
        || request.asset.extension != "txt"
        || request.options.line_break_mode != TxtLineBreakMode::Paragraph
    {
        return Err(conversion_error(
            "CONVERSION_NOT_ALLOWED",
            "Only UTF-8 TXT to DOCX is available in this release.",
        ));
    }
    let source_path = PathBuf::from(&request.asset.canonical_path);
    let reanalyzed = analyze_one(&source_path)?;
    if reanalyzed.hash != request.asset.hash
        || reanalyzed.size != request.asset.size
        || reanalyzed.detected_mime != "text/plain"
    {
        return Err(conversion_error(
            "SOURCE_REVALIDATION_FAILED",
            "The selected file no longer matches the analyzed asset.",
        ));
    }
    let source_proof = source_proof_from_path(&source_path)?;
    let output_directory = PathBuf::from(&request.output_directory);
    let suggested_stem = Path::new(&request.asset.name)
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    let final_name = safe_final_name(suggested_stem, OutputContractId::Docx)
        .map_err(|_| conversion_error("OUTPUT_NAME_INVALID", "The output name is invalid."))?;
    // Seal the destination before the durable intent is recorded.  This does
    // not create the sandbox; it only obtains the parent identity used by v2.
    let sealed = SealedDestination::seal(&output_directory, final_name, OutputContractId::Docx)
        .map_err(|_| {
            conversion_error(
                "OUTPUT_DIRECTORY_UNAVAILABLE",
                "The output directory is unavailable.",
            )
        })?;
    let job_id = Uuid::new_v4().to_string();
    let sandbox = sealed.staging_directory(Uuid::parse_str(&job_id).expect("uuid generated"));
    let copied_input = sandbox.join("input.txt");
    let final_asset = analyze_one(&source_path)?;
    if source_proof.hash != request.asset.hash
        || source_proof.snapshot.size != request.asset.size
        || final_asset.hash != request.asset.hash
        || final_asset.size != request.asset.size
    {
        return Err(conversion_error(
            "SOURCE_REVALIDATION_FAILED",
            "The selected file changed before conversion began.",
        ));
    }
    let destination = sealed.final_path();
    Ok(SealedTxtToDocxPlan {
        job_id,
        input_hash: source_proof.hash.clone(),
        source_proof,
        source_path,
        copied_input,
        staged_output: sandbox.join("result.docx"),
        sandbox,
        destination,
        collision: request.collision,
    })
}

#[allow(dead_code)] // independent validation is invoked by the publication boundary
fn validate_docx_output(path: &Path) -> DomainResult<String> {
    const MAIN_DOCUMENT_CONTENT_TYPE: &str =
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    const CONTENT_TYPES_NAMESPACE: &str =
        "http://schemas.openxmlformats.org/package/2006/content-types";
    const RELATIONSHIPS_NAMESPACE: &str =
        "http://schemas.openxmlformats.org/package/2006/relationships";
    const WORDPROCESSINGML_NAMESPACE: &str =
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const OFFICE_DOCUMENT_RELATIONSHIP: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
    let invalid = || {
        conversion_error(
            "OUTPUT_INVALID",
            "The generated file is not a valid DOCX document.",
        )
    };
    let mut archive = zip::ZipArchive::new(fs::File::open(path).map_err(|_| {
        conversion_error("OUTPUT_INVALID", "The generated document is unavailable.")
    })?)
    .map_err(|_| invalid())?;
    if archive.len() > ZIP_MAX_ENTRIES {
        return Err(invalid());
    }
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|_| invalid())?;
        let name = std::str::from_utf8(entry.name_raw()).map_err(|_| invalid())?;
        let components = name.split('/').collect::<Vec<_>>();
        if name.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.contains(':')
            || components
                .iter()
                .any(|component| matches!(*component, "." | ".."))
            || entry.is_symlink()
            || entry.size() > ZIP_MAX_ENTRY_BYTES
            || (entry.compressed_size() > 0
                && entry.size() > entry.compressed_size().saturating_mul(ZIP_MAX_RATIO))
        {
            return Err(invalid());
        }
        total = total.checked_add(entry.size()).ok_or_else(invalid)?;
        if total > ZIP_MAX_TOTAL_BYTES || !names.insert(name.to_owned()) {
            return Err(invalid());
        }
    }
    let read_xml = |archive: &mut zip::ZipArchive<fs::File>, name: &str| {
        let mut entry = archive.by_name(name).map_err(|_| invalid())?;
        if entry.size() > ZIP_MAX_ENTRY_BYTES || entry.is_symlink() {
            return Err(invalid());
        }
        let mut contents = Vec::with_capacity(entry.size() as usize);
        entry
            .by_ref()
            .take(ZIP_MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut contents)
            .map_err(|_| invalid())?;
        if contents.len() as u64 > ZIP_MAX_ENTRY_BYTES {
            return Err(invalid());
        }
        Ok::<Vec<u8>, DomainError>(contents)
    };
    for name in ["[Content_Types].xml", "_rels/.rels", "word/document.xml"] {
        if !names.contains(name) {
            return Err(invalid());
        }
    }
    let content_types = read_xml(&mut archive, "[Content_Types].xml")?;
    let relationships = read_xml(&mut archive, "_rels/.rels")?;
    let document = read_xml(&mut archive, "word/document.xml")?;
    let content_types_text = std::str::from_utf8(&content_types).map_err(|_| invalid())?;
    let relationships_text = std::str::from_utf8(&relationships).map_err(|_| invalid())?;
    let document_text = std::str::from_utf8(&document).map_err(|_| invalid())?;
    let content_types = roxmltree::Document::parse(content_types_text).map_err(|_| invalid())?;
    let relationships = roxmltree::Document::parse(relationships_text).map_err(|_| invalid())?;
    let document = roxmltree::Document::parse(document_text).map_err(|_| invalid())?;
    let content_types_root = content_types.root_element();
    let relationships_root = relationships.root_element();
    let has_override = content_types.descendants().any(|node| {
        node.is_element()
            && node.tag_name().name() == "Override"
            && node.tag_name().namespace() == Some(CONTENT_TYPES_NAMESPACE)
            && node.attribute("PartName") == Some("/word/document.xml")
            && node.attribute("ContentType") == Some(MAIN_DOCUMENT_CONTENT_TYPE)
    });
    let has_office_relationship = relationships.descendants().any(|node| {
        node.is_element()
            && node.tag_name().name() == "Relationship"
            && node.tag_name().namespace() == Some(RELATIONSHIPS_NAMESPACE)
            && node.attribute("Type") == Some(OFFICE_DOCUMENT_RELATIONSHIP)
            && node.attribute("Target") == Some("word/document.xml")
            && node.attribute("TargetMode").is_none()
    });
    if content_types_root.tag_name().name() != "Types"
        || content_types_root.tag_name().namespace() != Some(CONTENT_TYPES_NAMESPACE)
        || relationships_root.tag_name().name() != "Relationships"
        || relationships_root.tag_name().namespace() != Some(RELATIONSHIPS_NAMESPACE)
        || !has_override
        || !has_office_relationship
        || document.root_element().tag_name().name() != "document"
        || document.root_element().tag_name().namespace() != Some(WORDPROCESSINGML_NAMESPACE)
    {
        return Err(invalid());
    }
    let mut output = fs::File::open(path).map_err(|_| {
        conversion_error("OUTPUT_INVALID", "The generated document is unavailable.")
    })?;
    Ok(hash_open_file(&mut output)?.0)
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalPdfProviderHandshake {
    pub protocol_version: u32,
    pub provider_id: String,
    pub provider_version: String,
    pub capabilities: Vec<String>,
    pub license_basis: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalPdfProviderSelection {
    pub executable_path: String,
    pub sha256: String,
    pub handshake: ExternalPdfProviderHandshake,
    pub consent: bool,
}

const EXTERNAL_PROVIDER_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const EXTERNAL_PROVIDER_HANDSHAKE_BYTES: usize = 8 * 1024;
const EXTERNAL_PROVIDER_MAX_STRING_CHARS: usize = 128;
const EXTERNAL_PROVIDER_MAX_CAPABILITIES: usize = 8;

fn external_provider_error(code: &str, message: &str) -> DomainError {
    conversion_error(code, message)
}

fn validate_external_provider_handshake(
    handshake: &ExternalPdfProviderHandshake,
) -> DomainResult<()> {
    let valid_string = |value: &str| {
        !value.is_empty()
            && value.chars().count() <= EXTERNAL_PROVIDER_MAX_STRING_CHARS
            && !value.chars().any(char::is_control)
    };
    if handshake.protocol_version != 1
        || !valid_string(&handshake.provider_id)
        || !valid_string(&handshake.provider_version)
        || !valid_string(&handshake.license_basis)
        || handshake.capabilities.is_empty()
        || handshake.capabilities.len() > EXTERNAL_PROVIDER_MAX_CAPABILITIES
        || !handshake.capabilities.iter().all(|capability| {
            valid_string(capability) && matches!(capability.as_str(), "pdf-to-docx" | "pdf-analyze")
        })
        || !handshake
            .capabilities
            .iter()
            .any(|value| value == "pdf-to-docx")
        || handshake.capabilities.iter().collect::<HashSet<_>>().len()
            != handshake.capabilities.len()
    {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_HANDSHAKE_INVALID",
            "The external PDF provider did not return a supported handshake.",
        ));
    }
    Ok(())
}

fn canonical_external_pdf_provider(path: &str) -> DomainResult<PathBuf> {
    let declared = PathBuf::from(path);
    if !declared.is_absolute() || raw_path_is_rejected(&declared) {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The selected external provider is invalid.",
        ));
    }
    let canonical = declared.canonicalize().map_err(|_| {
        external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The selected external provider is unavailable.",
        )
    })?;
    if !canonical.is_file()
        || canonical
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.eq_ignore_ascii_case("exe"))
            != Some(true)
    {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The selected external provider must be a dedicated executable.",
        ));
    }
    let generic = canonical
        .file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "cmd.exe"
                    | "cscript.exe"
                    | "powershell.exe"
                    | "pwsh.exe"
                    | "py.exe"
                    | "python.exe"
                    | "pythonw.exe"
                    | "rundll32.exe"
                    | "wscript.exe"
                    | "mutool.exe"
            )
        });
    if generic {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The selected external provider must be a dedicated executable.",
        ));
    }
    Ok(canonical)
}

fn sha256_path(path: &Path) -> DomainResult<String> {
    let mut file = fs::File::open(path).map_err(|_| {
        conversion_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The selected external provider is unavailable.",
        )
    })?;
    Ok(hash_open_file(&mut file)?.0)
}

#[cfg(windows)]
fn run_external_provider_handshake(
    executable: &Path,
) -> DomainResult<ExternalPdfProviderHandshake> {
    let directory = tempfile::Builder::new()
        .prefix("docupilot-provider-handshake-")
        .tempdir()
        .map_err(|_| {
            external_provider_error(
                "EXTERNAL_PROVIDER_INVALID",
                "The provider could not be isolated.",
            )
        })?;
    let input_path = directory.path().join("stdin");
    fs::write(&input_path, []).map_err(|_| {
        external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The provider could not be isolated.",
        )
    })?;
    let input = fs::File::open(&input_path).map_err(|_| {
        external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The provider could not be isolated.",
        )
    })?;
    let make_pipe = || -> DomainResult<(fs::File, HANDLE)> {
        let mut read = std::ptr::null_mut();
        let mut write = std::ptr::null_mut();
        if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0
            || unsafe { SetHandleInformation(write, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0
        {
            if !read.is_null() {
                unsafe { CloseHandle(read) };
            }
            if !write.is_null() {
                unsafe { CloseHandle(write) };
            }
            return Err(external_provider_error(
                "EXTERNAL_PROVIDER_INVALID",
                "The provider could not be isolated.",
            ));
        }
        Ok((unsafe { fs::File::from_raw_handle(read) }, write))
    };
    let (stdout, stdout_write) = make_pipe()?;
    let (stderr, stderr_write) = match make_pipe() {
        Ok(pipe) => pipe,
        Err(error) => {
            unsafe { CloseHandle(stdout_write) };
            return Err(error);
        }
    };
    if unsafe {
        SetHandleInformation(
            input.as_raw_handle() as HANDLE,
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    } == 0
    {
        unsafe {
            CloseHandle(stdout_write);
            CloseHandle(stderr_write);
        }
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The provider could not be isolated.",
        ));
    }
    let job = KillOnCloseJob::create().ok_or_else(|| {
        external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The provider could not be isolated.",
        )
    })?;
    let mut attributes_size = 0usize;
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut attributes_size) };
    let mut attributes = vec![0usize; attributes_size.div_ceil(mem::size_of::<usize>())];
    let attributes_ptr = attributes.as_mut_ptr().cast::<c_void>();
    let inherited_handles = [input.as_raw_handle() as HANDLE, stdout_write, stderr_write];
    if unsafe { InitializeProcThreadAttributeList(attributes_ptr, 2, 0, &mut attributes_size) } == 0
        || unsafe {
            UpdateProcThreadAttribute(
                attributes_ptr,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                &job.0 as *const HANDLE as *mut c_void,
                mem::size_of::<HANDLE>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        || unsafe {
            UpdateProcThreadAttribute(
                attributes_ptr,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                inherited_handles.as_ptr() as *mut c_void,
                mem::size_of_val(&inherited_handles),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
    {
        unsafe {
            DeleteProcThreadAttributeList(attributes_ptr);
            CloseHandle(stdout_write);
            CloseHandle(stderr_write);
        }
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_INVALID",
            "The provider could not be isolated.",
        ));
    }
    let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
    startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = input.as_raw_handle() as HANDLE;
    startup.StartupInfo.hStdOutput = stdout_write;
    startup.StartupInfo.hStdError = stderr_write;
    startup.lpAttributeList = attributes_ptr;
    let mut application = wide_nul(executable.as_os_str());
    let mut command_line = wide_nul(&std::ffi::OsString::from(format!(
        "\"{}\" \"--docupilot-provider-handshake\"",
        executable.display()
    )));
    let mut current_directory = wide_nul(directory.path().as_os_str());
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let environment = [
        format!("SystemRoot={system_root}"),
        format!("TEMP={}", directory.path().display()),
        format!("TMP={}", directory.path().display()),
    ]
    .join("\0");
    let mut environment = environment.encode_utf16().chain([0, 0]).collect::<Vec<_>>();
    let mut process: PROCESS_INFORMATION = unsafe { mem::zeroed() };
    let started = unsafe {
        CreateProcessW(
            application.as_mut_ptr(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_mut_ptr().cast(),
            current_directory.as_mut_ptr(),
            &startup.StartupInfo,
            &mut process,
        )
    };
    unsafe {
        DeleteProcThreadAttributeList(attributes_ptr);
        CloseHandle(stdout_write);
        CloseHandle(stderr_write);
    }
    if started == 0 {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_START_FAILED",
            "The external PDF provider could not start.",
        ));
    }
    unsafe { CloseHandle(process.hThread) };
    let budget = Arc::new(AtomicUsize::new(EXTERNAL_PROVIDER_HANDSHAKE_BYTES));
    let stdout_thread = {
        let budget = Arc::clone(&budget);
        thread::spawn(move || drain_limited(stdout, budget))
    };
    let stderr_thread = thread::spawn(move || drain_limited(stderr, budget));
    let waited = unsafe {
        WaitForSingleObject(
            process.hProcess,
            EXTERNAL_PROVIDER_HANDSHAKE_TIMEOUT.as_millis() as u32,
        )
    };
    if waited != WAIT_OBJECT_0 {
        unsafe { TerminateJobObject(job.0, 1) };
    }
    let mut exit_code = 1u32;
    unsafe {
        GetExitCodeProcess(process.hProcess, &mut exit_code);
        CloseHandle(process.hProcess);
    }
    let tree_empty = wait_job_tree_empty(job.0, Duration::from_secs(5));
    drop(job);
    let stdout = stdout_thread.join().map_err(|_| {
        external_provider_error(
            "EXTERNAL_PROVIDER_HANDSHAKE_INVALID",
            "The provider response is invalid.",
        )
    })?;
    let _stderr = stderr_thread.join().map_err(|_| {
        external_provider_error(
            "EXTERNAL_PROVIDER_HANDSHAKE_INVALID",
            "The provider response is invalid.",
        )
    })?;
    if !tree_empty || waited != WAIT_OBJECT_0 {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_TIMEOUT",
            "The external PDF provider handshake timed out.",
        ));
    }
    if exit_code != 0 {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_HANDSHAKE_FAILED",
            "The external PDF provider handshake failed.",
        ));
    }
    let handshake: ExternalPdfProviderHandshake =
        serde_json::from_slice(&stdout).map_err(|_| {
            external_provider_error(
                "EXTERNAL_PROVIDER_HANDSHAKE_INVALID",
                "The external PDF provider did not return a valid handshake.",
            )
        })?;
    validate_external_provider_handshake(&handshake)?;
    Ok(handshake)
}

#[cfg(not(windows))]
fn run_external_provider_handshake(_: &Path) -> DomainResult<ExternalPdfProviderHandshake> {
    Err(external_provider_error(
        "EXTERNAL_PROVIDER_UNAVAILABLE",
        "The external PDF provider is available only in the Windows release.",
    ))
}

/// This is intentionally separate from `AdapterSpec`: user-selected PDF
/// providers are never discovered through PATH or treated as bundled tools.
#[tauri::command]
fn inspect_external_pdf_provider(path: String) -> DomainResult<ExternalPdfProviderSelection> {
    let canonical = canonical_external_pdf_provider(&path)?;
    let sha256 = sha256_path(&canonical)?;
    let handshake = run_external_provider_handshake(&canonical)?;
    Ok(ExternalPdfProviderSelection {
        executable_path: canonical.display().to_string(),
        sha256,
        handshake,
        consent: false,
    })
}

fn persist_external_pdf_provider(
    db: &Connection,
    selection: &ExternalPdfProviderSelection,
) -> DomainResult<()> {
    if !selection.consent {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_CONSENT_REQUIRED",
            "The external PDF provider has not been explicitly approved.",
        ));
    }
    let canonical = canonical_external_pdf_provider(&selection.executable_path)?;
    let current = ExternalPdfProviderSelection {
        executable_path: canonical.display().to_string(),
        sha256: sha256_path(&canonical)?,
        handshake: run_external_provider_handshake(&canonical)?,
        consent: true,
    };
    if selection.sha256 != current.sha256 {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_PIN_MISMATCH",
            "The selected external provider no longer matches its approved identity.",
        ));
    }
    if selection.handshake != current.handshake {
        return Err(external_provider_error(
            "EXTERNAL_PROVIDER_HANDSHAKE_MISMATCH",
            "The selected external provider no longer matches its approved handshake.",
        ));
    }
    let persisted = current;
    let encoded = serde_json::to_string(&persisted).map_err(|_| db_error())?;
    db.execute(
        "INSERT OR REPLACE INTO settings (key,value_json,updated_at) VALUES ('external_pdf_provider',?1,?2)",
        params![encoded, now()],
    ).map_err(|_| db_error())?;
    Ok(())
}

#[tauri::command]
fn configure_external_pdf_provider(
    selection: ExternalPdfProviderSelection,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let db = state.db.lock().map_err(|_| db_error())?;
    persist_external_pdf_provider(&db, &selection)
}

#[allow(dead_code)] // publication is called only after the packaged worker completes
fn publish_staged_docx(plan: &SealedTxtToDocxPlan) -> DomainResult<String> {
    let staged_hash = validate_docx_output(&plan.staged_output)?;
    let parent = plan.destination.parent().ok_or_else(|| {
        conversion_error(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "The output directory is unavailable.",
        )
    })?;
    let canonical_parent = parent.canonicalize().map_err(|_| {
        conversion_error(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "The output directory is unavailable.",
        )
    })?;
    let staging_parent = plan
        .sandbox
        .parent()
        .and_then(|value| value.canonicalize().ok())
        .ok_or_else(|| {
            conversion_error(
                "OUTPUT_REPARSE_REJECTED",
                "The output destination changed during conversion.",
            )
        })?;
    if canonical_parent != staging_parent || plan.destination.file_name().is_none() {
        return Err(conversion_error(
            "OUTPUT_REPARSE_REJECTED",
            "The output destination changed during conversion.",
        ));
    }
    if plan.destination.exists() && plan.collision == CollisionPolicy::Fail {
        return Err(conversion_error(
            "OUTPUT_ALREADY_EXISTS",
            "The output file already exists.",
        ));
    }
    sync_publish_file(&plan.staged_output)?;
    #[cfg(windows)]
    flush_commit_directory(&canonical_parent)?;
    if plan.destination.exists() {
        match plan.collision {
            CollisionPolicy::Fail => unreachable!("collision returned before mutation"),
            // The UI must send this distinct value only after an explicit
            // confirmation. ReplaceFileW creates the backup atomically;
            // pre-creating it would violate the Win32 contract.
            CollisionPolicy::ReplaceWithConfirmedBackup => {
                let backup = plan.sandbox.join("previous-output-backup.docx");
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStrExt;
                    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
                    let wide = |path: &Path| {
                        path.as_os_str()
                            .encode_wide()
                            .chain(Some(0))
                            .collect::<Vec<_>>()
                    };
                    let replacement = wide(&plan.destination);
                    let staged = wide(&plan.staged_output);
                    let backup = wide(&backup);
                    if unsafe {
                        ReplaceFileW(
                            replacement.as_ptr(),
                            staged.as_ptr(),
                            backup.as_ptr(),
                            0,
                            std::ptr::null(),
                            std::ptr::null(),
                        )
                    } == 0
                    {
                        return Err(conversion_error(
                            "PUBLISH_FAILED",
                            "The output could not be published safely.",
                        ));
                    }
                }
                #[cfg(not(windows))]
                return Err(conversion_error(
                    "PUBLISH_UNAVAILABLE",
                    "Atomic replacement is available only in the Windows release.",
                ));
            }
        }
    } else {
        fs::rename(&plan.staged_output, &plan.destination).map_err(|_| {
            conversion_error(
                "PUBLISH_FAILED",
                "The output could not be published safely.",
            )
        })?;
    }
    let published_hash = sha256_path(&plan.destination)?;
    if published_hash != staged_hash {
        return Err(conversion_error(
            "PUBLISH_REVALIDATION_FAILED",
            "The published output did not match the validated document.",
        ));
    }
    #[cfg(windows)]
    flush_commit_directory(&canonical_parent)?;
    Ok(published_hash)
}

/// C2 publication is deliberately parameterised only by retained authority
/// objects.  The plan contributes no path authority after intent persistence.
#[cfg(windows)]
fn publication_preimage_v2(
    plan: &SealedTxtToDocxPlan,
    destination: &SealedDestination,
    sandbox: &SealedSandbox,
) -> DomainResult<(PublishMode, Option<SealedPreimage>)> {
    destination
        .revalidate()
        .map_err(|_| conversion_error("DESTINATION_DRIFT", "The output directory changed."))?;
    let job_uuid = Uuid::parse_str(&plan.job_id).map_err(|_| db_error())?;
    sandbox.revalidate(destination, job_uuid).map_err(|_| {
        conversion_error(
            "SANDBOX_UNAVAILABLE",
            "The local conversion sandbox is unavailable.",
        )
    })?;
    let staged = sandbox.staged_path(OutputContractId::Docx);
    let _staged_hash = OutputContractId::Docx.validate_native(&staged)?;
    sync_publish_file(&staged)?;

    let final_path = destination.final_path();
    let preimage = match fs::symlink_metadata(&final_path) {
        Ok(metadata) => {
            #[cfg(windows)]
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(conversion_error(
                    "PUBLISH_PREIMAGE_INVALID",
                    "The existing output is unsafe.",
                ));
            }
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(conversion_error(
                    "PUBLISH_PREIMAGE_INVALID",
                    "The existing output is unsafe.",
                ));
            }
            if plan.collision == CollisionPolicy::Fail {
                return Err(conversion_error(
                    "OUTPUT_ALREADY_EXISTS",
                    "The output file already exists.",
                ));
            }
            Some(SealedPreimage::open(destination)?)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            return Err(conversion_error(
                "PUBLISH_FAILED",
                "The output could not be published safely.",
            ))
        }
    };
    let mode = if preimage.is_some() {
        PublishMode::Replace
    } else {
        PublishMode::Create
    };
    Ok((mode, preimage))
}

#[cfg(windows)]
fn publish_staged_docx_v2(
    plan: &SealedTxtToDocxPlan,
    destination: &SealedDestination,
    sandbox: &SealedSandbox,
    expected_mode: PublishMode,
    expected_preimage: Option<SealedPreimage>,
) -> DomainResult<String> {
    let (mode, preimage) = publication_preimage_v2(plan, destination, sandbox)?;
    if mode != expected_mode
        || preimage.as_ref().map(SealedPreimage::hash)
            != expected_preimage.as_ref().map(SealedPreimage::hash)
    {
        return Err(conversion_error(
            "PUBLISH_PREIMAGE_DRIFT",
            "The output changed before publication.",
        ));
    }
    // The journal proof was retained through its commit.  The newly opened
    // proof is the final current-coordinate recheck; release the older handle
    // before ReplaceFileW, then retain/revalidate this current one until the
    // last delete-access boundary.
    drop(expected_preimage);
    let job_uuid = Uuid::parse_str(&plan.job_id).map_err(|_| db_error())?;
    let final_path = destination.final_path();
    let staged = sandbox.staged_path(OutputContractId::Docx);
    let staged_hash = OutputContractId::Docx.validate_native(&staged)?;
    destination
        .revalidate()
        .map_err(|_| conversion_error("DESTINATION_DRIFT", "The output directory changed."))?;
    sandbox.revalidate(destination, job_uuid).map_err(|_| {
        conversion_error(
            "SANDBOX_UNAVAILABLE",
            "The local conversion sandbox is unavailable.",
        )
    })?;

    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, ReplaceFileW, MOVEFILE_WRITE_THROUGH,
        };
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let final_wide = wide(&final_path);
        let staged_wide = wide(&staged);
        match mode {
            PublishMode::Create => {
                // No REPLACE_EXISTING flag: a collision race is a closed failure.
                if unsafe {
                    MoveFileExW(
                        staged_wide.as_ptr(),
                        final_wide.as_ptr(),
                        MOVEFILE_WRITE_THROUGH,
                    )
                } == 0
                {
                    return Err(conversion_error(
                        "PUBLISH_FAILED",
                        "The output could not be published safely.",
                    ));
                }
            }
            PublishMode::Replace => {
                let preimage = preimage.ok_or_else(|| {
                    conversion_error(
                        "PUBLISH_PREIMAGE_INVALID",
                        "The existing output could not be verified.",
                    )
                })?;
                let expected_hash = preimage.hash().to_owned();
                preimage.revalidate_before_replace(destination)?;
                drop(preimage); // ReplaceFileW requires delete access to this child.
                let backup = sandbox.backup_path(OutputContractId::Docx);
                let backup_wide = wide(&backup);
                if unsafe {
                    ReplaceFileW(
                        final_wide.as_ptr(),
                        staged_wide.as_ptr(),
                        backup_wide.as_ptr(),
                        0,
                        std::ptr::null(),
                        std::ptr::null(),
                    )
                } == 0
                {
                    return Err(conversion_error(
                        "PUBLISH_FAILED",
                        "The output could not be published safely.",
                    ));
                }
                if sha256_path(&backup).ok().as_deref() != Some(expected_hash.as_str()) {
                    return Err(conversion_error(
                        "PUBLISH_REVALIDATION_FAILED",
                        "The previous output backup did not match.",
                    ));
                }
                sync_recovery_backup_file(&backup)?;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (mode, preimage);
        return Err(conversion_error(
            "PUBLISH_UNAVAILABLE",
            "Atomic publication is available only in the Windows release.",
        ));
    }
    #[cfg(test)]
    if TEST_POST_COMMIT_FAILURE_SEAM.load(Ordering::SeqCst) == 2
        && TEST_POST_COMMIT_FAILURE_SOURCE
            .lock()
            .ok()
            .and_then(|source| source.as_ref().cloned())
            == Some(plan.source_path.clone())
    {
        return Err(conversion_error(
            "TEST_POST_COMMIT",
            "Injected post-commit failure.",
        ));
    }
    let published_hash = OutputContractId::Docx.validate_native(&final_path)?;
    if published_hash != staged_hash {
        return Err(conversion_error(
            "PUBLISH_REVALIDATION_FAILED",
            "The published output did not match the validated document.",
        ));
    }
    sync_file_durable(
        &final_path,
        "PUBLISH_DURABILITY_FAILED",
        "The output could not be made durable.",
    )?;
    #[cfg(test)]
    if TEST_POST_COMMIT_FAILURE_SEAM.load(Ordering::SeqCst) == 3
        && TEST_POST_COMMIT_FAILURE_SOURCE
            .lock()
            .ok()
            .and_then(|source| source.as_ref().cloned())
            == Some(plan.source_path.clone())
    {
        return Err(conversion_error(
            "TEST_POST_COMMIT",
            "Injected post-commit failure.",
        ));
    }
    Ok(published_hash)
}

#[cfg(windows)]
fn persist_cleanup_attention(db: &Connection, job_id: &str) {
    if let Ok(transaction) = db.unchecked_transaction() {
        let _ = transaction.execute("UPDATE conversion_recovery_v2 SET cleanup_state='attention',updated_at=?1 WHERE job_id=?2 AND cleanup_state='pending'", params![now(), job_id]);
        let _ = transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'error','CLEANUP_NEEDS_ATTENTION','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='CLEANUP_NEEDS_ATTENTION')", params![job_id, now()]);
        let _ = transaction.commit();
    }
}

/// Performs every filesystem operation before the caller touches SQLite.
/// `true` means the exact sealed sandbox was removed or was verifiably absent.
#[cfg(windows)]
fn cleanup_sandbox_filesystem(
    job_id: &str,
    destination: &SealedDestination,
    sandbox: SealedSandbox,
) -> bool {
    let fail = || false;
    let uuid = match Uuid::parse_str(job_id) {
        Ok(value) => value,
        Err(_) => return fail(),
    };
    if sandbox.revalidate(destination, uuid).is_err() {
        return fail();
    }
    let allowed = ["input.txt", "result.docx", "previous-output-backup.docx"];
    let entries = match fs::read_dir(sandbox.path()) {
        Ok(value) => value,
        Err(_) => return fail(),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { return fail() };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return fail();
        };
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            return fail();
        };
        #[cfg(windows)]
        let reparse = metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        #[cfg(not(windows))]
        let reparse = false;
        if !allowed.contains(&name)
            || reparse
            || metadata.file_type().is_symlink()
            || !metadata.is_file()
        {
            return fail();
        }
        paths.push(entry.path());
    }
    for path in paths {
        if fs::remove_file(&path).is_err() {
            return fail();
        }
    }
    drop(sandbox);
    if destination.revalidate().is_err() {
        return false;
    }
    if fs::remove_dir(destination.staging_directory(uuid)).is_err() {
        return false;
    }
    true
}

#[cfg(windows)]
fn cleanup_sandbox_v2(
    db: &Connection,
    job_id: &str,
    destination: &SealedDestination,
    sandbox: SealedSandbox,
) {
    if cleanup_sandbox_filesystem(job_id, destination, sandbox) {
        let _ = db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2", params![now(), job_id]);
    } else {
        persist_cleanup_attention(db, job_id);
    }
}

#[cfg(windows)]
fn cleanup_sandbox_v2_live(
    db: &Arc<Mutex<Connection>>,
    job_id: &str,
    destination: &SealedDestination,
    sandbox: SealedSandbox,
) {
    let complete = cleanup_sandbox_filesystem(job_id, destination, sandbox);
    if let Ok(db) = db.lock() {
        if complete {
            let _ = db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2", params![now(), job_id]);
        } else {
            persist_cleanup_attention(&db, job_id);
        }
    }
}

#[allow(dead_code)] // startup callers use the same closed logic through the live helper.
#[cfg(windows)]
fn complete_absent_sandbox_cleanup_v2(
    db: &Connection,
    job_id: &str,
    destination: &SealedDestination,
) {
    let attention = || {
        if let Ok(transaction) = db.unchecked_transaction() {
            let _ = transaction.execute("UPDATE conversion_recovery_v2 SET cleanup_state='attention',updated_at=?1 WHERE job_id=?2 AND cleanup_state='pending'", params![now(), job_id]);
            let _ = transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'error','CLEANUP_NEEDS_ATTENTION','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='CLEANUP_NEEDS_ATTENTION')", params![job_id, now()]);
            let _ = transaction.commit();
        }
    };
    let Ok(uuid) = Uuid::parse_str(job_id) else {
        attention();
        return;
    };
    if destination.revalidate().is_err() {
        attention();
        return;
    }
    match fs::symlink_metadata(destination.staging_directory(uuid)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2 AND cleanup_state='pending'", params![now(), job_id]);
        }
        _ => attention(),
    }
}

#[cfg(windows)]
fn complete_absent_sandbox_cleanup_v2_live(
    db: &Arc<Mutex<Connection>>,
    job_id: &str,
    destination: &SealedDestination,
) {
    let complete = Uuid::parse_str(job_id).ok().is_some_and(|uuid| {
        destination.revalidate().is_ok()
            && matches!(fs::symlink_metadata(destination.staging_directory(uuid)), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    });
    if let Ok(db) = db.lock() {
        if complete {
            let _ = db.execute("UPDATE conversion_recovery_v2 SET cleanup_state='complete',updated_at=?1 WHERE job_id=?2 AND cleanup_state='pending'", params![now(), job_id]);
        } else {
            persist_cleanup_attention(&db, job_id);
        }
    }
}

/// Resolves a live error after `begin_commit` without releasing/reacquiring the
/// destination permit.  In particular it never turns a successfully moved
/// artifact into a plain failed terminal row merely because a later check or
/// terminal transaction failed.
#[cfg(windows)]
fn resolve_v2_after_commit_error(
    db: &Arc<Mutex<Connection>>,
    plan: &SealedTxtToDocxPlan,
    destination: &SealedDestination,
    sandbox: SealedSandbox,
) -> DomainResult<Job> {
    let uuid = Uuid::parse_str(&plan.job_id).map_err(|_| db_error())?;
    let attention = |db: &Arc<Mutex<Connection>>| resolver_terminal_v2(db, plan, destination, None);
    if destination.revalidate().is_err() || sandbox.revalidate(destination, uuid).is_err() {
        return attention(db);
    }
    let row: (Option<String>, Option<String>, Option<String>) = {
        let db = db.lock().map_err(|_| db_error())?;
        db.query_row("SELECT j.staged_hash,v.publish_mode,v.expected_previous_hash FROM conversion_journal j JOIN conversion_recovery_v2 v ON v.job_id=j.job_id WHERE j.job_id=?1", [&plan.job_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|_| db_error())?
    };
    #[cfg(test)]
    if let Some(hook) = TEST_RESOLVER_FILESYSTEM_HOOK
        .lock()
        .ok()
        .and_then(|hook| hook.clone())
    {
        let (lock, wake) = &*hook;
        let mut state = lock.lock().expect("resolver hook");
        state.0 = true;
        wake.notify_all();
        while !state.1 {
            state = wake.wait(state).expect("resolver hook");
        }
    }
    let (Some(staged), Some(mode)) = (row.0, row.1) else {
        return attention(db);
    };
    let Ok(staged) = ValidatedSha256::parse(&staged) else {
        return attention(db);
    };
    let Ok(mode) = PublishMode::from_persisted(&mode) else {
        return attention(db);
    };
    let expected = row
        .2
        .as_deref()
        .and_then(|value| ValidatedSha256::parse(value).ok());
    let final_path = destination.final_path();
    let destination_artifact = probe_recovery_artifact(&final_path);
    let destination_hash = match &destination_artifact {
        RecoveryArtifactState::Sealed(value) => ValidatedSha256::parse(value.hash()).ok(),
        _ => None,
    };
    let destination_unsafe = matches!(destination_artifact, RecoveryArtifactState::Unsafe);
    let native_valid = match &destination_artifact {
        RecoveryArtifactState::Sealed(value) => {
            value.revalidate().is_ok()
                && OutputContractId::Docx.validate_native(&final_path).is_ok()
                && value.revalidate().is_ok()
        }
        _ => false,
    };
    let mut backup_artifact = probe_recovery_artifact(&sandbox.backup_path(OutputContractId::Docx));
    let backup = match &backup_artifact {
        RecoveryArtifactState::Sealed(value) => ValidatedSha256::parse(value.hash()).ok(),
        _ => None,
    };
    let decision = publication::decide_recovery(publication::RecoveryEvidence {
        coordinate_verified: !destination_unsafe,
        destination_hash: destination_hash.as_ref(),
        staged_hash: Some(&staged),
        destination_native_valid: native_valid,
        mode: Some(mode),
        expected_previous_hash: expected.as_ref(),
        backup_hash: backup.as_ref(),
        backup_matches_expected: backup == expected && backup.is_some(),
    });
    let terminal = match decision {
        publication::RecoveryDecision::CompletePublished => Some(true),
        publication::RecoveryDecision::AlreadyRolledBack => Some(false),
        publication::RecoveryDecision::RestoreBackup => {
            if let (Some(expected), RecoveryArtifactState::Sealed(backup)) =
                (expected.as_ref(), &mut backup_artifact)
            {
                restore_verified_backup_v2(destination, &sandbox, expected, backup)
                    .ok()
                    .map(|_| false)
            } else {
                None
            }
        }
        publication::RecoveryDecision::NeedsAttention => None,
    };
    let job = resolver_terminal_v2(db, plan, destination, terminal)?;
    // Cleanup needs to remove a possible retained backup; release all recovery
    // artifact handles only after the terminal decision/transaction is sealed.
    drop(destination_artifact);
    drop(backup_artifact);
    if terminal.is_some() {
        cleanup_sandbox_v2_live(db, &plan.job_id, destination, sandbox);
    }
    Ok(job)
}

/// `published` selects the two closed terminal paths; `None` is attention.
/// This is intentionally the only SQL phase of live recovery.
#[cfg(windows)]
fn resolver_terminal_v2(
    db: &Arc<Mutex<Connection>>,
    plan: &SealedTxtToDocxPlan,
    destination: &SealedDestination,
    published: Option<bool>,
) -> DomainResult<Job> {
    let db = db.lock().map_err(|_| db_error())?;
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    match published {
        Some(true) => {
            transaction
                .execute(
                    "UPDATE conversion_journal SET state='published',updated_at=?1 WHERE job_id=?2",
                    params![now(), plan.job_id],
                )
                .map_err(|_| db_error())?;
            transaction
                .execute(
                    "UPDATE jobs SET state='completed',progress=1.0,updated_at=?1 WHERE id=?2",
                    params![now(), plan.job_id],
                )
                .map_err(|_| db_error())?;
            transaction.execute("INSERT INTO job_outputs (job_id,file_name,detected_mime,hash) SELECT ?1,?2,?3,?4 WHERE NOT EXISTS (SELECT 1 FROM job_outputs WHERE job_id=?1)", params![plan.job_id, destination.final_name().as_str(), OutputContractId::Docx.mime(), transaction.query_row("SELECT staged_hash FROM conversion_journal WHERE job_id=?1", [&plan.job_id], |row| row.get::<_, String>(0)).map_err(|_| db_error())?]).map_err(|_| db_error())?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'info','CONVERSION_PUBLISHED','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='CONVERSION_PUBLISHED')", params![plan.job_id, now()]).map_err(|_| db_error())?;
        }
        Some(false) => {
            transaction.execute("UPDATE conversion_journal SET state='rolled_back',updated_at=?1 WHERE job_id=?2", params![now(), plan.job_id]).map_err(|_| db_error())?;
            transaction.execute("UPDATE jobs SET state='failed',error_code='INTERRUPTED_BY_SHUTDOWN',error_message_key='job.interrupted',updated_at=?1 WHERE id=?2", params![now(), plan.job_id]).map_err(|_| db_error())?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'warning','RECOVERY_ROLLED_BACK','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='RECOVERY_ROLLED_BACK')", params![plan.job_id, now()]).map_err(|_| db_error())?;
        }
        None => {
            transaction
                .execute(
                    "UPDATE conversion_journal SET state='failed',updated_at=?1 WHERE job_id=?2",
                    params![now(), plan.job_id],
                )
                .map_err(|_| db_error())?;
            transaction.execute("UPDATE jobs SET state='failed',error_code='RECOVERY_NEEDS_ATTENTION',error_message_key='job.interrupted',updated_at=?1 WHERE id=?2", params![now(), plan.job_id]).map_err(|_| db_error())?;
            transaction.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) SELECT ?1,COALESCE((SELECT MAX(sequence)+1 FROM job_events WHERE job_id=?1),1),?2,'error','RECOVERY_NEEDS_ATTENTION','{}' WHERE NOT EXISTS (SELECT 1 FROM job_events WHERE job_id=?1 AND code='RECOVERY_NEEDS_ATTENTION')", params![plan.job_id, now()]).map_err(|_| db_error())?;
        }
    }
    transaction.commit().map_err(|_| db_error())?;
    get_job_from_db(&db, &plan.job_id)
}

#[cfg(windows)]
fn restore_verified_backup_v2(
    destination: &SealedDestination,
    sandbox: &SealedSandbox,
    expected: &ValidatedSha256,
    backup: &mut SealedArtifact,
) -> DomainResult<()> {
    let contract = OutputContractId::Docx;
    if backup.hash() != expected.canonical_hex() || backup.revalidate().is_err() {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The recovery backup could not be verified.",
        ));
    }
    let staged = sandbox.staged_path(contract);
    backup.copy_into_create_new(&staged)?;
    sync_recovery_backup_file(&staged)?;
    let expected_hash = expected.canonical_hex();
    let staged_proof = match probe_recovery_artifact(&staged) {
        RecoveryArtifactState::Sealed(value) => value,
        RecoveryArtifactState::Missing | RecoveryArtifactState::Unsafe => {
            return Err(conversion_error(
                "RECOVERY_BACKUP_INVALID",
                "The recovery backup could not be verified.",
            ));
        }
    };
    if staged_proof.hash() != expected_hash || staged_proof.revalidate().is_err() {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The recovery backup could not be verified.",
        ));
    }
    drop(staged_proof);
    let final_path = destination.final_path();
    if !matches!(
        probe_recovery_artifact(&final_path),
        RecoveryArtifactState::Missing
    ) {
        return Err(conversion_error(
            "RECOVERY_FAILED",
            "The recovery destination is unavailable.",
        ));
    }
    #[cfg(windows)]
    {
        let from = wide_nul(staged.as_os_str());
        let to = wide_nul(final_path.as_os_str());
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(conversion_error(
                "RECOVERY_FAILED",
                "The recovery backup could not be restored.",
            ));
        }
    }
    #[cfg(not(windows))]
    return Err(conversion_error(
        "RECOVERY_FAILED",
        "The recovery backup could not be restored.",
    ));
    let final_proof = match probe_recovery_artifact(&final_path) {
        RecoveryArtifactState::Sealed(value) => value,
        RecoveryArtifactState::Missing | RecoveryArtifactState::Unsafe => {
            return Err(conversion_error(
                "RECOVERY_BACKUP_INVALID",
                "The recovery backup could not be verified.",
            ));
        }
    };
    if final_proof.hash() != expected_hash || final_proof.revalidate().is_err() {
        return Err(conversion_error(
            "RECOVERY_BACKUP_INVALID",
            "The recovery backup could not be verified.",
        ));
    }
    Ok(())
}

fn sync_publish_file(path: &Path) -> DomainResult<()> {
    #[cfg(test)]
    if TEST_FAIL_STAGED_SYNC_PATH
        .lock()
        .expect("staged sync hook")
        .as_deref()
        == Some(path)
    {
        return Err(conversion_error(
            "PUBLISH_DURABILITY_FAILED",
            "The staged output could not be made durable.",
        ));
    }
    sync_file_durable(
        path,
        "PUBLISH_DURABILITY_FAILED",
        "The staged output could not be made durable.",
    )
}

fn sync_recovery_backup_file(path: &Path) -> DomainResult<()> {
    #[cfg(test)]
    if TEST_FAIL_RECOVERY_SYNC.with(std::cell::Cell::get) {
        return Err(conversion_error(
            "RECOVERY_DURABILITY_FAILED",
            "The recovery backup could not be made durable.",
        ));
    }
    sync_file_durable(
        path,
        "RECOVERY_DURABILITY_FAILED",
        "The recovery backup could not be made durable.",
    )
}

fn sync_file_durable(path: &Path, code: &str, message: &str) -> DomainResult<()> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(|_| conversion_error(code, message))
}

fn worker_nonce() -> String {
    format!(
        "{:032x}{:032x}",
        Uuid::new_v4().as_u128(),
        Uuid::new_v4().as_u128()
    )
}

/// The JSONL request is intentionally constructed in one place so the sidecar
/// protocol remains byte-stable while low-level process infrastructure evolves.
fn worker_descriptor_line(plan: &SealedTxtToDocxPlan, nonce: &str) -> DomainResult<Vec<u8>> {
    let descriptor = serde_json::json!({
        "protocolVersion": 1,
        "jobId": plan.job_id,
        "nonce": nonce,
        "operation": "txt-to-docx",
        "inputArtifact": "input.txt",
        "outputArtifact": "result.docx",
    });
    Ok(format!(
        "{}\n",
        serde_json::to_string(&descriptor).map_err(|_| db_error())?
    )
    .into_bytes())
}

#[cfg(windows)]
fn wide_nul(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn flush_commit_directory(path: &Path) -> DomainResult<()> {
    use std::os::windows::fs::MetadataExt;
    let metadata = fs::metadata(path).map_err(|_| {
        conversion_error(
            "OUTPUT_REPARSE_REJECTED",
            "The output directory is unavailable.",
        )
    })?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(conversion_error(
            "OUTPUT_REPARSE_REJECTED",
            "The output directory changed during conversion.",
        ));
    }
    let wide = wide_nul(path.as_os_str());
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(conversion_error(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "The output directory is unavailable.",
        ));
    }
    let flushed = unsafe { FlushFileBuffers(handle) } != 0;
    unsafe { CloseHandle(handle) };
    // Windows filesystems may reject directory FlushFileBuffers; the staged
    // and destination files are individually synced, so this is best-effort.
    let _ = flushed;
    Ok(())
}

#[cfg(windows)]
fn wait_job_tree_empty(job: HANDLE, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let mut accounting: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { mem::zeroed() };
        let queried = unsafe {
            QueryInformationJobObject(
                job,
                JobObjectBasicAccountingInformation,
                &mut accounting as *mut _ as *mut c_void,
                mem::size_of_val(&accounting) as u32,
                std::ptr::null_mut(),
            )
        };
        if queried != 0 && accounting.ActiveProcesses == 0 {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(windows)]
fn bundled_worker_jsonl(
    plan: &SealedTxtToDocxPlan,
    executable: &Path,
    runtime: Option<&ActiveRuntime>,
) -> DomainResult<()> {
    bundled_worker_jsonl_with_args(plan, executable, runtime, &[])
}

const WORKER_RESPONSE_MAX_BYTES: usize = 64 * 1024;
const WORKER_RESPONSE_MAX_STRING_CHARS: usize = 256;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerCompletedResponse {
    protocol_version: u32,
    #[serde(rename = "type")]
    kind: String,
    job_id: String,
    nonce: String,
    sequence: u32,
    artifacts: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerErrorResponse {
    protocol_version: u32,
    #[serde(rename = "type")]
    kind: String,
    job_id: String,
    nonce: String,
    sequence: u32,
    code: String,
    safe_message: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum WorkerResponse {
    Completed(WorkerCompletedResponse),
    Error(WorkerErrorResponse),
}

fn worker_protocol_error() -> DomainError {
    conversion_error(
        "BUNDLED_WORKER_AUTH_FAILED",
        "The bundled document worker response was not authenticated.",
    )
}

fn worker_response_string_is_safe(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= WORKER_RESPONSE_MAX_STRING_CHARS
        && !value.chars().any(char::is_control)
}

fn parse_worker_response(
    response: &[u8],
    expected_job_id: &str,
    expected_nonce: &str,
) -> DomainResult<WorkerResponse> {
    if response.is_empty()
        || response.len() > WORKER_RESPONSE_MAX_BYTES
        || !response.ends_with(b"\n")
    {
        return Err(worker_protocol_error());
    }
    let mut line = &response[..response.len() - 1];
    // The Windows Python runtime writes a standards-compliant JSON Lines CRLF
    // terminator to the inherited response handle. Only that one terminal CR
    // is accepted; any other line break or trailing record remains invalid.
    if line.ends_with(b"\r") {
        line = &line[..line.len() - 1];
    }
    if line.is_empty() || line.contains(&b'\n') || line.contains(&b'\r') {
        return Err(worker_protocol_error());
    }
    let parsed: WorkerResponse =
        serde_json::from_slice(line).map_err(|_| worker_protocol_error())?;
    let authenticated =
        |protocol_version: u32, kind: &str, job_id: &str, nonce: &str, sequence: u32| {
            protocol_version == 1
                && job_id == expected_job_id
                && nonce == expected_nonce
                && sequence == 1
                && worker_response_string_is_safe(kind)
        };
    match &parsed {
        WorkerResponse::Completed(completed)
            if authenticated(
                completed.protocol_version,
                &completed.kind,
                &completed.job_id,
                &completed.nonce,
                completed.sequence,
            ) && completed.kind == "completed"
                && completed.artifacts == ["result.docx"] =>
        {
            Ok(parsed)
        }
        WorkerResponse::Error(error)
            if authenticated(
                error.protocol_version,
                &error.kind,
                &error.job_id,
                &error.nonce,
                error.sequence,
            ) && error.kind == "error"
                && worker_response_string_is_safe(&error.code)
                && worker_response_string_is_safe(&error.safe_message) =>
        {
            Ok(parsed)
        }
        _ => Err(worker_protocol_error()),
    }
}

fn resolve_worker_output_artifact(plan: &SealedTxtToDocxPlan) -> DomainResult<PathBuf> {
    let sandbox = plan
        .sandbox
        .canonicalize()
        .map_err(|_| worker_protocol_error())?;
    let output = sandbox.join("result.docx");
    let metadata = fs::symlink_metadata(&output).map_err(|_| worker_protocol_error())?;
    #[cfg(windows)]
    {
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(worker_protocol_error());
        }
    }
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(worker_protocol_error());
    }
    let resolved = output.canonicalize().map_err(|_| worker_protocol_error())?;
    if resolved.parent() != Some(sandbox.as_path()) {
        return Err(worker_protocol_error());
    }
    let allowed = [
        "input.txt",
        "request.jsonl",
        "response.jsonl",
        "result.docx",
    ];
    for entry in fs::read_dir(&sandbox).map_err(|_| worker_protocol_error())? {
        let entry = entry.map_err(|_| worker_protocol_error())?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(worker_protocol_error)?;
        let metadata = fs::symlink_metadata(entry.path()).map_err(|_| worker_protocol_error())?;
        #[cfg(windows)]
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(worker_protocol_error());
        }
        if !allowed.contains(&name) || metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(worker_protocol_error());
        }
    }
    Ok(resolved)
}

fn remove_worker_protocol_files(plan: &SealedTxtToDocxPlan) -> DomainResult<()> {
    for name in ["request.jsonl", "response.jsonl"] {
        let path = plan.sandbox.join(name);
        let metadata = fs::symlink_metadata(&path).map_err(|_| {
            conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            )
        })?;
        #[cfg(windows)]
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            ));
        }
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            ));
        }
        fs::remove_file(path).map_err(|_| {
            conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            )
        })?;
    }
    Ok(())
}

fn bundled_worker_jsonl_with_args(
    plan: &SealedTxtToDocxPlan,
    executable: &Path,
    runtime: Option<&ActiveRuntime>,
    fixed_args: &[&str],
) -> DomainResult<()> {
    let worker = executable.canonicalize().map_err(|_| {
        conversion_error(
            "BUNDLED_WORKER_UNAVAILABLE",
            "The bundled document worker is unavailable.",
        )
    })?;
    if worker
        .file_name()
        .and_then(|value| value.to_str())
        .is_none_or(|value| !value.eq_ignore_ascii_case("docupilot-worker.exe"))
    {
        return Err(conversion_error(
            "BUNDLED_WORKER_UNAVAILABLE",
            "The bundled document worker is unavailable.",
        ));
    }
    let nonce = worker_nonce();
    let input_path = plan.sandbox.join("request.jsonl");
    let output_path = plan.sandbox.join("response.jsonl");
    fs::write(&input_path, worker_descriptor_line(plan, &nonce)?).map_err(|_| {
        conversion_error(
            "SANDBOX_UNAVAILABLE",
            "The local conversion sandbox is unavailable.",
        )
    })?;
    let arguments = fixed_args
        .iter()
        .map(|value| secure_process::ClosedArg::new(*value))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            conversion_error(
                "BUNDLED_WORKER_UNAVAILABLE",
                "The bundled document worker could not be isolated.",
            )
        })?;
    let private_directory =
        secure_process::PrivateDirectory::validate(&plan.sandbox).map_err(|_| {
            conversion_error(
                "SANDBOX_UNAVAILABLE",
                "The local conversion sandbox is unavailable.",
            )
        })?;
    let result = secure_process::run(
        secure_process::SecureProcessRequest {
            application: worker,
            arguments,
            private_directory,
            timeout: Duration::from_secs(30),
            pipes: secure_process::PipePolicy::txt_jsonl(input_path, output_path.clone()),
            process_memory_limit_bytes: 1024 * 1024 * 1024,
            active_process_limit: TXT_ACTIVE_PROCESS_LIMIT,
        },
        || runtime.is_some_and(ActiveRuntime::is_cancelled),
    );
    match result {
        Err(secure_process::SecureProcessError::Cancelled)
        | Err(secure_process::SecureProcessError::TimedOut)
            if runtime.is_some_and(ActiveRuntime::is_cancelled) =>
        {
            return Err(conversion_error(
                "CANCELLED",
                "The conversion was cancelled.",
            ))
        }
        Err(secure_process::SecureProcessError::TreeDidNotExit) => {
            return Err(conversion_error(
                "CANCEL_TIMEOUT",
                "The conversion tree did not stop safely.",
            ))
        }
        Err(secure_process::SecureProcessError::StartFailed) => {
            return Err(conversion_error(
                "BUNDLED_WORKER_START_FAILED",
                "The bundled document worker could not start.",
            ))
        }
        Err(secure_process::SecureProcessError::ReaderFailed) => {
            return Err(conversion_error(
                "BUNDLED_WORKER_OUTPUT_FAILED",
                "The bundled document worker did not return a valid response.",
            ))
        }
        Err(_) => {
            return Err(conversion_error(
                "BUNDLED_WORKER_FAILED",
                "The bundled document worker did not complete.",
            ))
        }
        Ok(output) if output.exit_code != 0 => {
            return Err(conversion_error(
                "BUNDLED_WORKER_FAILED",
                "The bundled document worker did not complete.",
            ))
        }
        Ok(_) => {}
    }
    let response = fs::read(&output_path).map_err(|_| {
        conversion_error(
            "BUNDLED_WORKER_FAILED",
            "The bundled document worker did not return a valid response.",
        )
    })?;
    match parse_worker_response(&response, &plan.job_id, &nonce)? {
        WorkerResponse::Completed(_) => {
            let resolved = resolve_worker_output_artifact(plan)?;
            if resolved
                != plan
                    .staged_output
                    .canonicalize()
                    .map_err(|_| worker_protocol_error())?
            {
                return Err(worker_protocol_error());
            }
        }
        WorkerResponse::Error(_) => {
            return Err(conversion_error(
                "BUNDLED_WORKER_FAILED",
                "The bundled document worker reported a conversion failure.",
            ))
        }
    }
    Ok(())
}

#[cfg(windows)]
fn record_conversion_start_v2(
    db: &Connection,
    plan: &SealedTxtToDocxPlan,
    destination: &SealedDestination,
) -> DomainResult<()> {
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    let timestamp = now();
    transaction.execute(
        "INSERT INTO jobs (id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available) VALUES (?1,'txt-to-docx','queued',0.0,?2,?2,NULL,NULL,0)",
        params![plan.job_id, timestamp],
    ).map_err(|_| db_error())?;
    transaction.execute(
        "INSERT INTO job_inputs (job_id,file_name,detected_mime,hash) VALUES (?1,?2,'text/plain',?3)",
        params![plan.job_id, plan.source_path.file_name().and_then(|value| value.to_str()).unwrap_or("input.txt"), plan.input_hash],
    ).map_err(|_| db_error())?;
    transaction.execute(
        "INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'staged',?2,NULL,?3,?4,?4)",
        params![plan.job_id, plan.input_hash, plan.destination.file_name().and_then(|value| value.to_str()).unwrap_or("output.docx"), timestamp],
    ).map_err(|_| db_error())?;
    let (volume, file_id) = destination.identity_bytes();
    transaction.execute(
        "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES (?1,2,?2,?3,?4,?5,'docx',NULL,NULL,'pending',?6)",
        params![plan.job_id, destination.canonical_parent().display().to_string(), volume.to_vec(), file_id.to_vec(), destination.final_name().as_str(), timestamp],
    ).map_err(|_| db_error())?;
    insert_job_event(&transaction, &plan.job_id, "info", "CONVERSION_STAGED")
        .map_err(|_| db_error())?;
    transaction.commit().map_err(|_| db_error())
}

#[cfg(test)]
#[cfg(windows)]
fn record_conversion_start(db: &Connection, plan: &SealedTxtToDocxPlan) -> DomainResult<()> {
    let destination = sealed_destination_for_plan(plan)?;
    record_conversion_start_v2(db, plan, &destination)
}

fn record_conversion_terminal(
    db: &Connection,
    plan: &SealedTxtToDocxPlan,
    result: DomainResult<String>,
) -> DomainResult<Job> {
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    match result {
        Ok(hash) => {
            transaction
                .execute(
                    "UPDATE jobs SET state='completed',progress=1.0,updated_at=?1 WHERE id=?2",
                    params![now(), plan.job_id],
                )
                .map_err(|_| db_error())?;
            transaction.execute("INSERT INTO job_outputs (job_id,file_name,detected_mime,hash) VALUES (?1,?2,'application/vnd.openxmlformats-officedocument.wordprocessingml.document',?3)", params![plan.job_id, plan.destination.file_name().and_then(|value| value.to_str()).unwrap_or("output.docx"), hash]).map_err(|_| db_error())?;
            transaction.execute("UPDATE conversion_journal SET state='published',staged_hash=?1,updated_at=?2 WHERE job_id=?3", params![hash, now(), plan.job_id]).map_err(|_| db_error())?;
            insert_job_event(&transaction, &plan.job_id, "info", "CONVERSION_PUBLISHED")
                .map_err(|_| db_error())?;
        }
        Err(error) => {
            transaction.execute("UPDATE jobs SET state='failed',error_code=?1,error_message_key=?2,updated_at=?3 WHERE id=?4", params![error.code, error.message_key, now(), plan.job_id]).map_err(|_| db_error())?;
            transaction
                .execute(
                    "UPDATE conversion_journal SET state='failed',updated_at=?1 WHERE job_id=?2",
                    params![now(), plan.job_id],
                )
                .map_err(|_| db_error())?;
            insert_job_event(&transaction, &plan.job_id, "error", "CONVERSION_FAILED")
                .map_err(|_| db_error())?;
        }
    }
    transaction.commit().map_err(|_| db_error())?;
    get_job_from_db(db, &plan.job_id)
}

fn record_conversion_cancelled(db: &Connection, plan: &SealedTxtToDocxPlan) -> DomainResult<Job> {
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    transaction.execute("UPDATE jobs SET state='cancelled',updated_at=?1 WHERE id=?2 AND state IN ('queued','preparing','running','paused')", params![now(), plan.job_id]).map_err(|_| db_error())?;
    transaction
        .execute(
            "UPDATE conversion_journal SET state='rolled_back',updated_at=?1 WHERE job_id=?2",
            params![now(), plan.job_id],
        )
        .map_err(|_| db_error())?;
    insert_job_event(
        &transaction,
        &plan.job_id,
        "warning",
        "CONVERSION_CANCELLED_TREE_EMPTY",
    )
    .map_err(|_| db_error())?;
    transaction.commit().map_err(|_| db_error())?;
    get_job_from_db(db, &plan.job_id)
}

fn record_conversion_validated(
    db: &Connection,
    plan: &SealedTxtToDocxPlan,
    hash: &str,
) -> DomainResult<()> {
    db.execute("UPDATE conversion_journal SET state='validated',staged_hash=?1,updated_at=?2 WHERE job_id=?3 AND state='staged'", params![hash, now(), plan.job_id]).map_err(|_| db_error())?;
    Ok(())
}
#[cfg(windows)]
fn record_conversion_publishing(
    db: &Connection,
    plan: &SealedTxtToDocxPlan,
    mode: PublishMode,
    expected_previous_hash: Option<&str>,
) -> DomainResult<()> {
    let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
    transaction.execute("UPDATE conversion_journal SET state='publishing',updated_at=?1 WHERE job_id=?2 AND state='validated'", params![now(), plan.job_id]).map_err(|_| db_error())?;
    transaction.execute(
        "UPDATE conversion_recovery_v2 SET publish_mode=?1,expected_previous_hash=?2,updated_at=?3 WHERE job_id=?4",
        params![match mode { PublishMode::Create => "create", PublishMode::Replace => "replace" }, expected_previous_hash, now(), plan.job_id],
    ).map_err(|_| db_error())?;
    transaction.commit().map_err(|_| db_error())
}

fn resolve_bundled_worker(resource_dir: &Path, current_executable: &Path) -> DomainResult<PathBuf> {
    let candidates = [
        current_executable
            .parent()
            .map(|directory| directory.join("docupilot-worker.exe")),
        Some(resource_dir.join("docupilot-worker.exe")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(|candidate| {
            let canonical = candidate.canonicalize().ok()?;
            (canonical.is_file()
                && canonical
                    .file_name()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.eq_ignore_ascii_case("docupilot-worker.exe")))
            .then_some(canonical)
        })
        .ok_or_else(|| {
            conversion_error(
                "BUNDLED_WORKER_UNAVAILABLE",
                "The bundled document worker is unavailable.",
            )
        })
}

#[cfg(windows)]
fn enqueue_txt_to_docx(
    request: TxtToDocxRequest,
    worker: PathBuf,
    state: &AppState,
) -> DomainResult<Job> {
    let plan = sealed_txt_to_docx_plan(&request)?;
    let destination = sealed_destination_for_plan(&plan)?;
    {
        let db = state.db.lock().map_err(|_| db_error())?;
        // This durable intent is intentionally committed before the sandbox is
        // created, so an interruption at that boundary has no file authority.
        record_conversion_start_v2(&db, &plan, &destination)?;
    }
    let runtime = Arc::new(ActiveRuntime::new());
    state
        .runtimes
        .lock()
        .map_err(|_| db_error())?
        .insert(plan.job_id.clone(), Arc::clone(&runtime));
    let db = Arc::clone(&state.db);
    let runtimes = Arc::clone(&state.runtimes);
    let job_id = plan.job_id.clone();
    let return_id = plan.job_id.clone();
    thread::spawn(move || {
        let mut sandbox = None;
        // Keep the permit in this outer scope through terminal persistence and
        // strict cleanup, not merely through the worker/publication closure.
        let mut permit = None;
        let mut commit_started = false;
        let result = if runtime.is_cancelled() {
            Err(conversion_error(
                "CANCELLED",
                "The conversion was cancelled.",
            ))
        } else {
            // Never wait for the named permit while holding the SQLite mutex.
            DestinationPermit::acquire(&destination, || runtime.is_cancelled())
                .map_err(|error| conversion_error(&error.code, &error.safe_message))
                .and_then(|held_permit| {
                    permit = Some(held_permit);
                    let uuid = Uuid::parse_str(&plan.job_id).map_err(|_| db_error())?;
                    let created = SealedSandbox::create(&destination, uuid).map_err(|_| {
                        conversion_error(
                            "SANDBOX_UNAVAILABLE",
                            "The local conversion sandbox is unavailable.",
                        )
                    })?;
                    // From this point every failure owns a sealed sandbox and
                    // will route through the terminal cleanup below.
                    sandbox = Some(created);
                    let copied = sandbox.as_ref().expect("sandbox retained").input_path();
                    let copied_proof = copy_original_to_sandbox(&plan.source_path, &copied)?;
                    if copied_proof.hash != plan.source_proof.hash
                        || copied_proof.snapshot.size != plan.source_proof.snapshot.size
                        || copied_proof.snapshot.modified != plan.source_proof.snapshot.modified
                        || copied_proof.snapshot.identity != plan.source_proof.snapshot.identity
                    {
                        return Err(conversion_error(
                            "SOURCE_REVALIDATION_FAILED",
                            "The selected file changed before conversion began.",
                        ));
                    }
                    db.lock()
                        .map_err(|_| db_error())
                        .and_then(|db| transition(&db, &plan.job_id, JobStatus::Preparing))?;
                    db.lock()
                        .map_err(|_| db_error())
                        .and_then(|db| transition(&db, &plan.job_id, JobStatus::Running))?;
                    #[cfg(windows)]
                    {
                        bundled_worker_jsonl(&plan, &worker, Some(&runtime))
                            .and_then(|_| {
                                verify_source_proof(&plan.source_path, &plan.source_proof)
                            })
                            .and_then(|_| remove_worker_protocol_files(&plan))
                            .and_then(|_| {
                                // Native ZIP/DOCX validation is filesystem work;
                                // complete it before taking the database mutex.
                                #[cfg(test)]
                                if let Some(hook) = TEST_STAGED_VALIDATION_HOOK
                                    .lock()
                                    .ok()
                                    .and_then(|hook| hook.clone())
                                {
                                    let (lock, wake) = &*hook;
                                    let mut state = lock.lock().expect("staged validation hook");
                                    state.0 = true;
                                    wake.notify_all();
                                    while !state.1 {
                                        state = wake.wait(state).expect("staged validation hook");
                                    }
                                }
                                let hash = validate_docx_output(&plan.staged_output)?;
                                db.lock()
                                    .map_err(|_| db_error())
                                    .and_then(|db| record_conversion_validated(&db, &plan, &hash))
                            })
                            .and_then(|_| {
                                if !runtime.begin_commit() {
                                    Err(conversion_error(
                                        "CANCELLED",
                                        "The conversion was cancelled.",
                                    ))
                                } else {
                                    commit_started = true;
                                    let sandbox_ref = sandbox.as_ref().expect("sandbox retained");
                                    let (mode, preimage) =
                                        publication_preimage_v2(&plan, &destination, sandbox_ref)?;
                                    db.lock().map_err(|_| db_error()).and_then(|db| {
                                        record_conversion_publishing(
                                            &db,
                                            &plan,
                                            mode,
                                            preimage.as_ref().map(SealedPreimage::hash),
                                        )
                                    })?;
                                    #[cfg(test)]
                                    if TEST_POST_COMMIT_FAILURE_SEAM.load(Ordering::SeqCst) == 1
                                        && TEST_POST_COMMIT_FAILURE_SOURCE
                                            .lock()
                                            .ok()
                                            .and_then(|source| source.as_ref().cloned())
                                            == Some(plan.source_path.clone())
                                    {
                                        return Err(conversion_error(
                                            "TEST_POST_COMMIT",
                                            "Injected post-commit failure.",
                                        ));
                                    }
                                    publish_staged_docx_v2(
                                        &plan,
                                        &destination,
                                        sandbox_ref,
                                        mode,
                                        preimage,
                                    )
                                }
                            })
                    }
                    #[cfg(not(windows))]
                    {
                        Err(conversion_error(
                            "BUNDLED_WORKER_UNAVAILABLE",
                            "The bundled document worker is available only in the Windows release.",
                        ))
                    }
                })
        };
        if commit_started && result.is_err() {
            if let Some(sandbox) = sandbox.take() {
                // The permit remains owned while this function performs all
                // filesystem probes; it takes the database mutex only for
                // short evidence/terminal transactions.
                let _ = resolve_v2_after_commit_error(&db, &plan, &destination, sandbox);
            }
        } else {
            if let Ok(db_guard) = db.lock() {
                let _ = if runtime.is_cancelled()
                    || result
                        .as_ref()
                        .is_err_and(|error| error.code == "CANCELLED")
                {
                    record_conversion_cancelled(&db_guard, &plan)
                } else {
                    record_conversion_terminal(&db_guard, &plan, result)
                };
            }
            if let Some(sandbox) = sandbox.take() {
                cleanup_sandbox_v2_live(&db, &plan.job_id, &destination, sandbox);
            } else {
                complete_absent_sandbox_cleanup_v2_live(&db, &plan.job_id, &destination);
            }
        }
        drop(permit);
        runtime.finish();
        if let Ok(mut active) = runtimes.lock() {
            active.remove(&job_id);
        }
    });
    let db = state.db.lock().map_err(|_| db_error())?;
    get_job_from_db(&db, &return_id)
}

#[cfg(windows)]
#[tauri::command]
fn create_conversion_job(
    request: TxtToDocxRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> DomainResult<Job> {
    let resource_dir = app.path().resource_dir().map_err(|_| {
        conversion_error(
            "BUNDLED_WORKER_UNAVAILABLE",
            "The bundled document worker is unavailable.",
        )
    })?;
    let current = std::env::current_exe().map_err(|_| {
        conversion_error(
            "BUNDLED_WORKER_UNAVAILABLE",
            "The bundled document worker is unavailable.",
        )
    })?;
    let worker = resolve_bundled_worker(&resource_dir, &current)?;
    enqueue_txt_to_docx(request, worker, &state)
}
#[tauri::command]
fn list_capabilities() -> DomainResult<Vec<Capability>> {
    capabilities()
}
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_CAPTURE_BYTES: usize = 8 * 1024;
const PROBE_VERSION_CHARS: usize = 256;

#[derive(Clone, Copy)]
struct ExecutableSpec {
    name: &'static str,
    probe_args: &'static [&'static str],
}

#[derive(Clone, Copy)]
struct AdapterSpec {
    id: &'static str,
    executables: &'static [ExecutableSpec],
}

const ADAPTER_SPECS: &[AdapterSpec] = &[
    AdapterSpec {
        id: "libreoffice",
        executables: &[ExecutableSpec {
            name: "soffice.exe",
            probe_args: &["--version"],
        }],
    },
    AdapterSpec {
        id: "pandoc",
        executables: &[ExecutableSpec {
            name: "pandoc.exe",
            probe_args: &["--version"],
        }],
    },
    AdapterSpec {
        id: "calibre",
        executables: &[ExecutableSpec {
            name: "ebook-convert.exe",
            probe_args: &["--version"],
        }],
    },
    AdapterSpec {
        id: "chromium",
        executables: &[
            ExecutableSpec {
                name: "chrome.exe",
                probe_args: &["--version"],
            },
            ExecutableSpec {
                name: "chromium.exe",
                probe_args: &["--version"],
            },
        ],
    },
    AdapterSpec {
        id: "imagemagick",
        executables: &[ExecutableSpec {
            name: "magick.exe",
            probe_args: &["-version"],
        }],
    },
    AdapterSpec {
        id: "libheif",
        executables: &[ExecutableSpec {
            name: "heif-dec.exe",
            probe_args: &["-v"],
        }],
    },
    AdapterSpec {
        id: "ffmpeg",
        executables: &[ExecutableSpec {
            name: "ffmpeg.exe",
            probe_args: &["-version"],
        }],
    },
    AdapterSpec {
        id: "darktable",
        executables: &[ExecutableSpec {
            name: "darktable-cli.exe",
            probe_args: &["--version"],
        }],
    },
    AdapterSpec {
        id: "whisper-cpp",
        executables: &[ExecutableSpec {
            name: "whisper-cli.exe",
            probe_args: &["--version"],
        }],
    },
    AdapterSpec {
        id: "piper",
        executables: &[ExecutableSpec {
            name: "piper.exe",
            probe_args: &["--version"],
        }],
    },
];

fn tool_specs() -> &'static [AdapterSpec] {
    ADAPTER_SPECS
}

#[derive(Debug)]
struct AdapterResolution {
    path: Option<PathBuf>,
    version: Option<String>,
    candidate_seen: bool,
}

fn validated_executable(path: &Path, spec: AdapterSpec) -> Option<(PathBuf, ExecutableSpec)> {
    let candidate = path.canonicalize().ok()?;
    let name = candidate.file_name()?.to_str()?;
    let executable = spec
        .executables
        .iter()
        .copied()
        .find(|allowed| name.eq_ignore_ascii_case(allowed.name))?;
    (candidate.is_file()
        && candidate
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")))
    .then_some((candidate, executable))
}

fn path_candidates(spec: AdapterSpec) -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .flat_map(|directory| {
                    spec.executables
                        .iter()
                        .map(move |executable| directory.join(executable.name))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn known_windows_candidates(spec: AdapterSpec) -> Vec<PathBuf> {
    let program_roots = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
        .collect::<Vec<_>>();
    let folders: &[&str] = match spec.id {
        "libreoffice" => &["LibreOffice/program"],
        "pandoc" => &["Pandoc"],
        "calibre" => &["Calibre2"],
        "chromium" => &["Google/Chrome/Application", "Chromium/Application"],
        "imagemagick" => &["ImageMagick-7.1.1-Q16-HDRI", "ImageMagick"],
        "libheif" => &["libheif/bin", "libheif"],
        "ffmpeg" => &["ffmpeg/bin", "ffmpeg"],
        "darktable" => &["darktable/bin", "darktable"],
        "whisper-cpp" => &["whisper.cpp"],
        "piper" => &["piper"],
        _ => &[],
    };
    let mut candidates = program_roots
        .iter()
        .flat_map(|root| {
            folders.iter().flat_map(move |folder| {
                spec.executables
                    .iter()
                    .map(move |executable| root.join(folder).join(executable.name))
            })
        })
        .collect::<Vec<_>>();
    if spec.id == "chromium" {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            let local_folders: &[&str] = &["Google/Chrome/Application", "Chromium/Application"];
            candidates.extend(local_folders.iter().flat_map(|folder| {
                let local = local.clone();
                spec.executables
                    .iter()
                    .map(move |executable| local.join(folder).join(executable.name))
            }));
        }
    }
    candidates
}

fn resolve_adapter<F>(
    spec: AdapterSpec,
    configured: Option<&str>,
    known: impl IntoIterator<Item = PathBuf>,
    path: impl IntoIterator<Item = PathBuf>,
    mut probe: F,
) -> AdapterResolution
where
    F: FnMut(&Path, &[&str]) -> Option<String>,
{
    let candidates = configured
        .map(PathBuf::from)
        .into_iter()
        .chain(known)
        .chain(path);
    let mut seen = HashSet::new();
    let mut candidate_seen = false;
    for candidate in candidates {
        let Some((candidate, executable)) = validated_executable(&candidate, spec) else {
            continue;
        };
        if !seen.insert(candidate.clone()) {
            continue;
        }
        candidate_seen = true;
        if let Some(version) = probe(&candidate, executable.probe_args) {
            return AdapterResolution {
                path: Some(candidate),
                version: Some(version),
                candidate_seen,
            };
        }
    }
    AdapterResolution {
        path: None,
        version: None,
        candidate_seen,
    }
}

fn take_capture_budget(budget: &AtomicUsize, requested: usize) -> usize {
    let mut remaining = budget.load(Ordering::Relaxed);
    loop {
        if remaining == 0 {
            return 0;
        }
        let accepted = requested.min(remaining);
        match budget.compare_exchange_weak(
            remaining,
            remaining - accepted,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return accepted,
            Err(current) => remaining = current,
        }
    }
}

fn drain_limited<R: Read>(mut stream: R, budget: Arc<AtomicUsize>) -> Vec<u8> {
    let mut captured = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let Ok(read) = stream.read(&mut buffer) else {
            break;
        };
        if read == 0 {
            break;
        }
        let accepted = take_capture_budget(&budget, read);
        captured.extend_from_slice(&buffer[..accepted]);
    }
    captured
}

fn safe_version_line(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    stdout
        .iter()
        .copied()
        .chain(stderr.iter().copied())
        .collect::<Vec<_>>()
        .split(|byte| matches!(byte, b'\r' | b'\n'))
        .map(|line| String::from_utf8_lossy(line).trim().to_owned())
        .find(|line| {
            !line.is_empty()
                && line.chars().count() <= PROBE_VERSION_CHARS
                && line.chars().any(|character| character.is_ascii_digit())
                && line.chars().all(|character| {
                    character.is_ascii_alphanumeric()
                        || matches!(
                            character,
                            ' ' | '.' | ',' | '_' | '+' | '-' | '(' | ')' | '[' | ']'
                        )
                })
        })
}

fn completed_probe_version(success: bool, stdout: &[u8], stderr: &[u8]) -> Option<String> {
    success.then(|| safe_version_line(stdout, stderr)).flatten()
}

fn apply_probe_environment(
    command: &mut Command,
    working_directory: &Path,
    extra_environment: &[(&str, &std::ffi::OsStr)],
) {
    command
        .env_clear()
        .env("TEMP", working_directory)
        .env("TMP", working_directory);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        let root = PathBuf::from(&system_root);
        command
            .env("SystemRoot", &system_root)
            .env("WINDIR", &system_root)
            .env(
                "PATH",
                std::env::join_paths([root.join("System32"), root]).unwrap_or_default(),
            );
    }
    #[cfg(not(windows))]
    command.env("PATH", "/usr/bin:/bin");
    for (name, value) in extra_environment {
        command.env(name, value);
    }
}

#[cfg(windows)]
struct KillOnCloseJob(HANDLE);

#[cfg(windows)]
impl KillOnCloseJob {
    fn create() -> Option<Self> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                mem::size_of_val(&limits) as u32,
            ) == 0
            {
                CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }

    fn assign(child: &std::process::Child) -> Option<Self> {
        unsafe {
            let job = Self::create()?;
            if AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) == 0 {
                drop(job);
                return None;
            }
            Some(job)
        }
    }
}

#[cfg(windows)]
impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn probe_adapter(
    path: &Path,
    args: &[&str],
    timeout: Duration,
    extra_environment: &[(&str, &std::ffi::OsStr)],
) -> Option<String> {
    let directory = tempfile::Builder::new()
        .prefix("docupilot-probe-")
        .tempdir()
        .ok()?;
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(directory.path());
    apply_probe_environment(&mut command, directory.path(), extra_environment);
    let mut child = command.spawn().ok()?;
    #[cfg(windows)]
    let job = match KillOnCloseJob::assign(&child) {
        Some(job) => job,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let budget = Arc::new(AtomicUsize::new(PROBE_CAPTURE_BYTES));
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let stdout_thread = {
        let budget = Arc::clone(&budget);
        thread::spawn(move || drain_limited(stdout, budget))
    };
    let stderr_thread = {
        let budget = Arc::clone(&budget);
        thread::spawn(move || drain_limited(stderr, budget))
    };
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    #[cfg(windows)]
    drop(job);
    let stdout = stdout_thread.join().ok()?;
    let stderr = stderr_thread.join().ok()?;
    status.and_then(|status| completed_probe_version(status.success(), &stdout, &stderr))
}

fn safe_probe(path: &Path, args: &[&str]) -> Option<String> {
    probe_adapter(path, args, PROBE_TIMEOUT, &[])
}
#[cfg(windows)]
#[tauri::command]
fn detect_adapters(state: State<'_, AppState>) -> DomainResult<Vec<Adapter>> {
    let db = state.db.lock().map_err(|_| db_error())?;
    let checked = now();
    let mut settings = get_settings_from_db(&db)?;
    let registry = capabilities()?;
    // Media discovery is intentionally separate from generic adapter probing:
    // it resolves an approved paired executable and then future execution is
    // prohibited from consulting PATH.
    let configured_media = settings
        .adapter_paths
        .get("ffmpeg")
        .and_then(serde_json::Value::as_str);
    let media_resolution = media_tools::detect_pair(configured_media).and_then(|pair| {
        let version = pair.proof().ffmpeg.version_token.clone();
        let path = pair.approved_ffmpeg_path().display().to_string();
        let verified = media_tools::verify_for_use(&pair)?;
        media_tools::detect_capabilities(&verified)?;
        Ok((pair, version, path))
    });
    if let Ok((_, _, path)) = &media_resolution {
        if settings
            .adapter_paths
            .get("ffmpeg")
            .and_then(serde_json::Value::as_str)
            != Some(path)
        {
            settings.adapter_paths["ffmpeg"] = serde_json::Value::String(path.clone());
            let encoded = serde_json::to_string(&settings).map_err(|_| db_error())?;
            db.execute(
                "INSERT OR REPLACE INTO settings (key,value_json,updated_at) VALUES ('application',?1,?2)",
                params![encoded, checked],
            )
            .map_err(|_| db_error())?;
        }
    }
    let adapters = tool_specs()
        .iter()
        .copied()
        .map(|spec| {
            if spec.id == "ffmpeg" {
                let (version, path, status) = match &media_resolution {
                    Ok((_, version, path)) => (Some(version.clone()), Some(path.clone()), "available"),
                    Err(error) if *error == media_tools::MediaToolError::Unavailable => {
                        (None, None, "requires-installation")
                    }
                    Err(error) => {
                        // Keep the closed backend code available for the media
                        // job event layer introduced in checkpoint B; UI state
                        // remains intentionally path/output-free here.
                        let _closed_error_code = error.code();
                        (None, None, "error")
                    }
                };
                let mut capability_ids = registry
                    .iter()
                    .filter(|capability| capability.adapter_id == spec.id)
                    .map(|capability| capability.id.clone())
                    .collect::<Vec<_>>();
                capability_ids.sort();
                let adapter = Adapter {
                    id: spec.id.into(), version, path, status: status.into(),
                    capabilities: capability_ids, safe_command: "approved paired media probe only".into(), checked_at: checked.clone(),
                };
                db.execute(
                    "INSERT OR REPLACE INTO adapter_status (id,version,path,status,checked_at) VALUES (?1,?2,?3,?4,?5)",
                    params![&adapter.id, &adapter.version, &adapter.path, &adapter.status, &adapter.checked_at],
                ).map_err(|_| db_error())?;
                return Ok(adapter);
            }
            let configured = settings
                .adapter_paths
                .get(spec.id)
                .and_then(serde_json::Value::as_str);
            let resolution = resolve_adapter(
                spec,
                configured,
                known_windows_candidates(spec),
                path_candidates(spec),
                safe_probe,
            );
            let status = if resolution.path.is_some() {
                "available"
            } else if resolution.candidate_seen {
                "error"
            } else {
                "requires-installation"
            };
            let mut capability_ids = registry
                .iter()
                .filter(|capability| capability.adapter_id == spec.id)
                .map(|capability| capability.id.clone())
                .collect::<Vec<_>>();
            capability_ids.sort();
            let adapter = Adapter {
                id: spec.id.into(),
                version: resolution.version,
                path: resolution.path.map(|path| path.display().to_string()),
                status: status.into(),
                capabilities: capability_ids,
                safe_command: "version probe only".into(),
                checked_at: checked.clone(),
            };
            db.execute(
                "INSERT OR REPLACE INTO adapter_status (id,version,path,status,checked_at) VALUES (?1,?2,?3,?4,?5)",
                params![&adapter.id, &adapter.version, &adapter.path, &adapter.status, &adapter.checked_at],
            )
            .map_err(|_| db_error())?;
            Ok(adapter)
        })
        .collect::<DomainResult<Vec<_>>>()?;
    Ok(adapters)
}
#[tauri::command]
fn list_jobs(state: State<'_, AppState>) -> DomainResult<Vec<Job>> {
    let db = state.db.lock().map_err(|_| db_error())?;
    let mut statement=db.prepare("SELECT id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available,EXISTS(SELECT 1 FROM repeat_conversions WHERE job_id=jobs.id) FROM jobs ORDER BY created_at DESC, id ASC").map_err(|_|db_error())?;
    let jobs = statement
        .query_map([], job_from_row)
        .map_err(|_| db_error())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| db_error());
    jobs
}
#[tauri::command]
fn get_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    let db = state.db.lock().map_err(|_| db_error())?;
    get_job_from_db(&db, &id)
}
#[tauri::command]
fn pause_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    let db = state.db.lock().map_err(|_| db_error())?;
    transition(&db, &id, JobStatus::Paused)
}
#[tauri::command]
fn resume_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    let db = state.db.lock().map_err(|_| db_error())?;
    transition(&db, &id, JobStatus::Running)
}
#[tauri::command]
fn cancel_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    let runtime = state
        .runtimes
        .lock()
        .map_err(|_| db_error())?
        .get(&id)
        .cloned();
    let Some(runtime) = runtime else {
        let db = state.db.lock().map_err(|_| db_error())?;
        return cancel_without_runtime(&db, &id);
    };
    {
        let db = state.db.lock().map_err(|_| db_error())?;
        let transaction = db.unchecked_transaction().map_err(|_| db_error())?;
        let current = get_job_from_db(&transaction, &id)?;
        if matches!(
            current.state,
            JobStatus::Completed | JobStatus::Cancelled | JobStatus::Failed
        ) {
            return Ok(current);
        }
        insert_job_event(&transaction, &id, "warning", "CANCEL_REQUESTED")
            .map_err(|_| db_error())?;
        transaction.commit().map_err(|_| db_error())?;
    }
    runtime.request_cancel();
    #[cfg(unix)]
    {
        let db = state.db.lock().map_err(|_| db_error())?;
        get_job_from_db(&db, &id)
    }
    #[cfg(windows)]
    {
        if !runtime.wait_done(Duration::from_secs(35)) {
            return Err(conversion_error(
                "CANCEL_TIMEOUT",
                "The conversion tree did not stop safely.",
            ));
        }
        let db = state.db.lock().map_err(|_| db_error())?;
        get_job_from_db(&db, &id)
    }
}

fn cancel_without_runtime(db: &Connection, id: &str) -> DomainResult<Job> {
    let current = get_job_from_db(db, id)?;
    if matches!(current.state, JobStatus::Completed | JobStatus::Cancelled) {
        Ok(current)
    } else {
        transition(db, id, JobStatus::Cancelled)
    }
}
#[tauri::command]
async fn retry_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    workspace::repeat(id, &state).await
}
#[tauri::command]
fn rollback_job(id: String, state: State<'_, AppState>) -> DomainResult<Job> {
    let db = state.db.lock().map_err(|_| db_error())?;
    transition(&db, &id, JobStatus::RollingBack)
}
fn validate_settings(settings: &Settings) -> DomainResult<()> {
    let invalid = |field: &str| DomainError {
        code: "SETTINGS_INVALID".into(),
        message_key: "settings.invalid".into(),
        safe_message: "A setting is invalid; restore the safe value.".into(),
        details: Some(serde_json::json!({"field":field,"restoreSafeValue":Settings::default()})),
    };
    let bounded = |value: &str| value.len() <= 32_767;
    if !matches!(settings.language.as_str(), "es" | "en") {
        return Err(invalid("language"));
    }
    if !matches!(settings.theme.as_str(), "dark" | "light" | "system") {
        return Err(invalid("theme"));
    }
    if !matches!(settings.naming_policy.as_str(), "number" | "ask" | "skip") {
        return Err(invalid("namingPolicy"));
    }
    if !(1..=4).contains(&settings.concurrency) {
        return Err(invalid("concurrency"));
    }
    if !(16..=1_048_576).contains(&settings.recovery_limit_mb) {
        return Err(invalid("recoveryLimitMb"));
    }
    if !(1..=3_650).contains(&settings.history_retention_days) {
        return Err(invalid("historyRetentionDays"));
    }
    if !(1..=365).contains(&settings.temporary_retention_days) {
        return Err(invalid("temporaryRetentionDays"));
    }
    if ![
        &settings.output_directory,
        &settings.recovery_directory,
        &settings.whisper_model,
        &settings.voice,
    ]
    .into_iter()
    .all(|value| bounded(value))
    {
        return Err(invalid("path"));
    }
    if !settings.adapter_paths.is_object() {
        return Err(invalid("adapterPaths"));
    }
    let directory = |value: &str| {
        value.is_empty()
            || Path::new(value)
                .canonicalize()
                .is_ok_and(|path| path.is_dir())
    };
    let file = |value: &str| {
        value.is_empty()
            || Path::new(value)
                .canonicalize()
                .is_ok_and(|path| path.is_file())
    };
    if !directory(&settings.output_directory) {
        return Err(invalid("outputDirectory"));
    }
    if !directory(&settings.recovery_directory) {
        return Err(invalid("recoveryDirectory"));
    }
    if !file(&settings.whisper_model) {
        return Err(invalid("whisperModel"));
    }
    if !file(&settings.voice) {
        return Err(invalid("voice"));
    }
    let known: HashSet<_> = tool_specs().iter().map(|spec| spec.id).collect();
    for (id, value) in settings.adapter_paths.as_object().expect("object") {
        let Some(path) = value.as_str() else {
            return Err(invalid("adapterPaths"));
        };
        if !known.contains(id.as_str()) {
            return Err(invalid("adapterPaths"));
        }
        if !path.is_empty()
            && !Path::new(path).canonicalize().is_ok_and(|canonical| {
                canonical.is_file()
                    && canonical
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            })
        {
            return Err(invalid("adapterPaths"));
        }
    }
    if settings.ocr_packages.is_empty()
        || settings.ocr_packages.len() > 32
        || settings.ocr_packages.iter().collect::<HashSet<_>>().len() != settings.ocr_packages.len()
        || settings.ocr_packages.iter().any(|value| {
            value.len() < 2
                || value.len() > 16
                || value.contains("..")
                || !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
    {
        return Err(invalid("ocrPackages"));
    }
    Ok(())
}
#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> DomainResult<Settings> {
    let db = state.db.lock().map_err(|_| db_error())?;
    get_settings_from_db(&db)
}
fn get_settings_from_db(db: &Connection) -> DomainResult<Settings> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value_json FROM settings WHERE key='application'",
            [],
            |row| row.get(0),
        )
        .ok();
    match raw {
        Some(value) => serde_json::from_str(&value).map_err(|_| {
            DomainError::new(
                "SETTINGS_CORRUPT",
                "settings.invalid",
                "Stored settings are invalid.",
            )
        }),
        None => Ok(Settings::default()),
    }
}
#[tauri::command]
fn save_settings(settings: Settings, state: State<'_, AppState>) -> DomainResult<Settings> {
    validate_settings(&settings)?;
    let db = state.db.lock().map_err(|_| db_error())?;
    let value = serde_json::to_string(&settings).map_err(|_| db_error())?;
    db.execute(
        "INSERT OR REPLACE INTO settings (key,value_json,updated_at) VALUES ('application',?1,?2)",
        params![value, now()],
    )
    .map_err(|_| db_error())?;
    Ok(settings)
}
#[tauri::command]
fn open_output_directory(app: AppHandle, state: State<'_, AppState>) -> DomainResult<()> {
    let settings = get_settings(state)?;
    let path = PathBuf::from(settings.output_directory);
    if path.as_os_str().is_empty() || !path.is_dir() {
        return Err(DomainError::new(
            "OUTPUT_DIRECTORY_UNAVAILABLE",
            "home.outputUnavailable",
            "Configure an existing output directory before opening it.",
        ));
    }
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| {
            DomainError::new(
                "OUTPUT_DIRECTORY_OPEN_FAILED",
                "error.ipc",
                "Could not open the output directory.",
            )
        })
}

enum JobOutputEvidence {
    V2 {
        parent: String,
        volume: Vec<u8>,
        file_id: Vec<u8>,
        persisted_name: String,
        contract_id: String,
        output: (String, String, String),
        journal_hash: String,
    },
    Legacy {
        destination: String,
        output: (String, String),
        journal_hash: String,
        journal_name: String,
    },
}

fn load_job_output_evidence(db: &Connection, job_id: &str) -> DomainResult<JobOutputEvidence> {
    let job = get_job_from_db(db, job_id)?;
    if job.state != JobStatus::Completed {
        return Err(DomainError::new(
            "JOB_OUTPUT_NOT_COMPLETED",
            "error.jobTransition",
            "Output is available only after the job completes.",
        ));
    }
    let unavailable = || {
        DomainError::new(
            "JOB_OUTPUT_UNAVAILABLE",
            "home.outputUnavailable",
            "The job output directory is unavailable.",
        )
    };
    let v2 = db.query_row(
        "SELECT parent_path,parent_volume_serial,parent_file_id,final_name,contract_id FROM conversion_recovery_v2 WHERE job_id=?1",
        [job_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?, row.get::<_, Vec<u8>>(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?))
    );
    if let Ok((parent, volume, file_id, persisted_name, contract_id)) = v2 {
        let output: (String, String, String) = db
            .query_row(
                "SELECT file_name,detected_mime,hash FROM job_outputs WHERE job_id=?1",
                [job_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|_| unavailable())?;
        let journal_hash: String = db
            .query_row(
                "SELECT staged_hash FROM conversion_journal WHERE job_id=?1",
                [job_id],
                |row| row.get(0),
            )
            .map_err(|_| unavailable())?;
        return Ok(JobOutputEvidence::V2 {
            parent,
            volume,
            file_id,
            persisted_name,
            contract_id,
            output,
            journal_hash,
        });
    }
    let destination: String = db
        .query_row(
            "SELECT destination_path FROM conversion_recovery WHERE job_id=?1",
            [job_id],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())?;
    let output: (String, String) = db
        .query_row(
            "SELECT file_name,hash FROM job_outputs WHERE job_id=?1",
            [job_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| unavailable())?;
    let journal_hash: String = db
        .query_row(
            "SELECT staged_hash FROM conversion_journal WHERE job_id=?1",
            [job_id],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())?;
    let journal_name: String = db
        .query_row(
            "SELECT output_name FROM conversion_journal WHERE job_id=?1",
            [job_id],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())?;
    Ok(JobOutputEvidence::Legacy {
        destination,
        output,
        journal_hash,
        journal_name,
    })
}

#[cfg(windows)]
fn resolve_job_output_evidence(evidence: JobOutputEvidence) -> DomainResult<PathBuf> {
    let unavailable = || {
        DomainError::new(
            "JOB_OUTPUT_UNAVAILABLE",
            "home.outputUnavailable",
            "The job output directory is unavailable.",
        )
    };
    #[cfg(test)]
    if let Some(hook) = TEST_OUTPUT_RESOLUTION_HOOK
        .lock()
        .ok()
        .and_then(|hook| hook.clone())
    {
        let (lock, wake) = &*hook;
        let mut state = lock.lock().expect("output resolution hook");
        state.0 = true;
        wake.notify_all();
        while !state.1 {
            state = wake.wait(state).expect("output resolution hook");
        }
    }
    match evidence {
        JobOutputEvidence::V2 {
            parent,
            volume,
            file_id,
            persisted_name,
            contract_id,
            output,
            journal_hash,
        } => {
            let contract =
                OutputContractId::from_persisted(&contract_id).map_err(|_| unavailable())?;
            let stem = persisted_name
                .strip_suffix(".docx")
                .ok_or_else(unavailable)?;
            let name = safe_final_name(stem, contract).map_err(|_| unavailable())?;
            if name.as_str() != persisted_name || volume.len() != 8 || file_id.len() != 16 {
                return Err(unavailable());
            }
            let destination = SealedDestination::seal(Path::new(&parent), name, contract)
                .map_err(|_| unavailable())?;
            let (actual_volume, actual_file_id) = destination.identity_bytes();
            if actual_volume.as_slice() != volume.as_slice()
                || actual_file_id.as_slice() != file_id.as_slice()
            {
                return Err(unavailable());
            }
            let final_path = destination.final_path();
            let metadata = fs::symlink_metadata(&final_path).map_err(|_| unavailable())?;
            #[cfg(windows)]
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(unavailable());
            }
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(unavailable());
            }
            if output.0 != persisted_name
                || output.1 != contract.mime()
                || output.2 != journal_hash
                || sha256_path(&final_path).map_err(|_| unavailable())? != output.2
                || contract.validate_native(&final_path).is_err()
            {
                return Err(unavailable());
            }
            return Ok(destination.canonical_parent().to_path_buf());
        }
        // Legacy completed rows retain a deliberately read-only compatibility
        // path.  It never grants publication or recovery authority.
        JobOutputEvidence::Legacy {
            destination,
            output,
            journal_hash,
            journal_name,
        } => {
            let legacy_path = Path::new(&destination);
            let folded = destination.replace('/', "\\").to_ascii_lowercase();
            if raw_path_is_rejected(legacy_path)
                || !legacy_path.is_absolute()
                || folded.starts_with("\\\\")
                || (folded.contains(':') && folded.get(1..2).is_none_or(|value| value != ":"))
            {
                return Err(unavailable());
            }
            let Some(directory) = PathBuf::from(&destination).parent().map(Path::to_path_buf)
            else {
                return Err(unavailable());
            };
            if !directory.is_dir() {
                return Err(unavailable());
            }
            let name = Path::new(&destination)
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or_else(unavailable)?;
            if !name.to_ascii_lowercase().ends_with(".docx") {
                return Err(unavailable());
            }
            let stem = name.strip_suffix(".docx").ok_or_else(unavailable)?;
            let sealed_name =
                safe_final_name(stem, OutputContractId::Docx).map_err(|_| unavailable())?;
            if sealed_name.as_str() != name {
                return Err(unavailable());
            }
            let sealed = SealedDestination::seal(&directory, sealed_name, OutputContractId::Docx)
                .map_err(|_| unavailable())?;
            if sealed.final_path() != legacy_path {
                return Err(unavailable());
            }
            let metadata = fs::symlink_metadata(&destination).map_err(|_| unavailable())?;
            #[cfg(windows)]
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(unavailable());
            }
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(unavailable());
            }
            if output.0 != name
                || journal_name != name
                || output.1 != journal_hash
                || sha256_path(Path::new(&destination)).map_err(|_| unavailable())? != output.1
                || validate_docx_output(Path::new(&destination)).is_err()
            {
                return Err(unavailable());
            }
            Ok(directory)
        }
    }
}

#[cfg(windows)]
fn resolve_job_output_directory(db: &Connection, job_id: &str) -> DomainResult<PathBuf> {
    resolve_job_output_evidence(load_job_output_evidence(db, job_id)?)
}

#[cfg(windows)]
#[tauri::command]
fn open_job_output_directory(
    job_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let evidence = {
        let db = state.db.lock().map_err(|_| db_error())?;
        load_job_output_evidence(&db, &job_id)?
    };
    let directory = resolve_job_output_evidence(evidence)?;
    app.opener()
        .open_path(directory.to_string_lossy(), None::<&str>)
        .map_err(|_| {
            DomainError::new(
                "JOB_OUTPUT_OPEN_FAILED",
                "error.ipc",
                "Could not open the job output directory.",
            )
        })
}
pub fn run() {
    let path = directories::ProjectDirs::from("com", "DocuPilot", "DocuPilot")
        .expect("private data directory")
        .data_local_dir()
        .join("docupilot.db");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create data directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .expect("protect data directory");
        }
    }
    let state = AppState::new(&path).expect("local database initialization");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .manage(cleaner::Plans::default())
        .manage(organize::Pending::default())
        .invoke_handler(tauri::generate_handler![
            workspace::run_tool,
            workspace::tool_status,
            workspace::forget_job,
            workspace::show_output,
            workspace::classify_drop,
            organize::preview_names,
            organize::apply_names,
            organize::name_batches,
            organize::undo_names,
            cleaner::scan_folder,
            cleaner::recoveries,
            cleaner::move_duplicate,
            cleaner::restore_file,
            analyze_paths,
            list_capabilities,
            workspace::detect_adapters,
            workspace::install_engines,
            create_conversion_job,
            list_jobs,
            get_job,
            pause_job,
            resume_job,
            cancel_job,
            retry_job,
            rollback_job,
            get_settings,
            save_settings,
            inspect_external_pdf_provider,
            configure_external_pdf_provider,
            open_output_directory,
            open_job_output_directory
        ])
        .run(tauri::generate_context!())
        .expect("Tauri application error");
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn state() -> AppState {
        let dir = tempdir().expect("temp");
        let path = dir.path().join("test.db");
        let state = AppState::new(&path).expect("db");
        std::mem::forget(dir);
        state
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).expect("zip file");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, contents) in entries {
            writer.start_file(*name, options).expect("zip entry");
            writer.write_all(contents).expect("zip contents");
        }
        writer.finish().expect("finish zip");
    }

    fn write_minimal_docx(path: &Path) {
        write_zip(
            path,
            &[
                (
                    "[Content_Types].xml",
                    br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
                ),
                (
                    "word/document.xml",
                    br#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
                ),
            ],
        );
    }

    struct PostCommitSeamGuard;
    impl PostCommitSeamGuard {
        fn set(value: usize, source: &Path) -> Self {
            TEST_POST_COMMIT_FAILURE_SEAM.store(value, Ordering::SeqCst);
            *TEST_POST_COMMIT_FAILURE_SOURCE.lock().expect("seam source") = Some(
                source
                    .canonicalize()
                    .unwrap_or_else(|_| source.to_path_buf()),
            );
            Self
        }
    }
    impl Drop for PostCommitSeamGuard {
        fn drop(&mut self) {
            TEST_POST_COMMIT_FAILURE_SEAM.store(0, Ordering::SeqCst);
            *TEST_POST_COMMIT_FAILURE_SOURCE.lock().expect("seam source") = None;
        }
    }

    #[cfg(windows)]
    #[test]
    fn post_commit_seam_one_create_resolves_rolled_back_without_sandbox_leak() {
        let _serial = TEST_POST_COMMIT_FAILURE_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let source = directory.path().join("seam.txt");
        fs::write(&source, "seam").expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        let state = state();
        let db = state.db.lock().expect("db");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        copy_original_to_sandbox(&source, &sandbox.input_path()).expect("copy");
        write_minimal_docx(&sandbox.staged_path(OutputContractId::Docx));
        record_conversion_validated(
            &db,
            &plan,
            &validate_docx_output(&plan.staged_output).expect("hash"),
        )
        .expect("validated");
        let (mode, proof) =
            publication_preimage_v2(&plan, &destination, &sandbox).expect("preimage");
        record_conversion_publishing(&db, &plan, mode, proof.as_ref().map(SealedPreimage::hash))
            .expect("publishing");
        drop(db);
        let _guard = PostCommitSeamGuard::set(1, &source);
        let permit = DestinationPermit::acquire(&destination, || false).expect("permit");
        assert_eq!(TEST_POST_COMMIT_FAILURE_SEAM.load(Ordering::SeqCst), 1);
        let terminal = resolve_v2_after_commit_error(&state.db, &plan, &destination, sandbox)
            .expect("resolver");
        drop(permit);
        let db = state.db.lock().expect("db");
        assert_eq!(terminal.state, JobStatus::Failed);
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("journal"),
            "rolled_back"
        );
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "complete"
        );
        assert!(!output
            .join(format!(".docupilot-staging-{}", plan.job_id))
            .exists());
    }

    #[cfg(windows)]
    #[test]
    fn post_commit_seams_two_and_three_complete_published_idempotently() {
        let _serial = TEST_POST_COMMIT_FAILURE_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for seam in [2_usize, 3] {
            let directory = tempdir().expect("temp");
            let output = directory.path().join("out");
            fs::create_dir(&output).expect("out");
            let source = directory.path().join("seam.txt");
            fs::write(&source, format!("seam-{seam}")).expect("source");
            let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
                asset: analyze_one(&source).expect("asset"),
                output_directory: output.display().to_string(),
                collision: CollisionPolicy::Fail,
                options: TxtToDocxOptions {
                    preserve_blank_lines: true,
                    line_break_mode: TxtLineBreakMode::Paragraph,
                },
            })
            .expect("plan");
            let destination = sealed_destination_for_plan(&plan).expect("destination");
            let state = state();
            let db = state.db.lock().expect("db");
            record_conversion_start_v2(&db, &plan, &destination).expect("intent");
            let sandbox =
                SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                    .expect("sandbox");
            copy_original_to_sandbox(&source, &sandbox.input_path()).expect("copy");
            write_minimal_docx(&sandbox.staged_path(OutputContractId::Docx));
            record_conversion_validated(
                &db,
                &plan,
                &validate_docx_output(&plan.staged_output).expect("hash"),
            )
            .expect("validated");
            let (mode, proof) =
                publication_preimage_v2(&plan, &destination, &sandbox).expect("preimage");
            record_conversion_publishing(
                &db,
                &plan,
                mode,
                proof.as_ref().map(SealedPreimage::hash),
            )
            .expect("publishing");
            drop(db);
            let _guard = PostCommitSeamGuard::set(seam, &source);
            let permit = DestinationPermit::acquire(&destination, || false).expect("permit");
            let error = publish_staged_docx_v2(&plan, &destination, &sandbox, mode, proof)
                .expect_err("injected failure");
            assert_eq!(error.code, "TEST_POST_COMMIT");
            let terminal = resolve_v2_after_commit_error(&state.db, &plan, &destination, sandbox)
                .expect("resolver");
            drop(permit);
            let db = state.db.lock().expect("db");
            assert_eq!(terminal.state, JobStatus::Completed, "seam {seam}");
            let final_path = destination.final_path();
            validate_docx_output(&final_path).expect("native output");
            let hash = sha256_path(&final_path).expect("hash");
            assert_eq!(
                db.query_row(
                    "SELECT state FROM conversion_journal WHERE job_id=?1",
                    [&plan.job_id],
                    |row| row.get::<_, String>(0)
                )
                .expect("journal"),
                "published"
            );
            assert_eq!(
                db.query_row(
                    "SELECT COUNT(*) FROM job_outputs WHERE job_id=?1",
                    [&plan.job_id],
                    |row| row.get::<_, i64>(0)
                )
                .expect("outputs"),
                1
            );
            assert_eq!(db.query_row("SELECT COUNT(*) FROM job_events WHERE job_id=?1 AND code='CONVERSION_PUBLISHED'", [&plan.job_id], |row| row.get::<_, i64>(0)).expect("published event"), 1);
            assert_eq!(
                db.query_row(
                    "SELECT hash FROM job_outputs WHERE job_id=?1",
                    [&plan.job_id],
                    |row| row.get::<_, String>(0)
                )
                .expect("output hash"),
                hash
            );
            assert_eq!(
                db.query_row(
                    "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                    [&plan.job_id],
                    |row| row.get::<_, String>(0)
                )
                .expect("cleanup"),
                "complete"
            );
            assert!(!output
                .join(format!(".docupilot-staging-{}", plan.job_id))
                .exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn live_resolver_releases_db_mutex_before_filesystem_recovery() {
        struct HookReset;
        impl Drop for HookReset {
            fn drop(&mut self) {
                *TEST_RESOLVER_FILESYSTEM_HOOK.lock().expect("hook") = None;
            }
        }
        let _serial = TEST_POST_COMMIT_FAILURE_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _reset = HookReset;
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let source = directory.path().join("resolver-lock.txt");
        fs::write(&source, "resolver lock").expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        let state = state();
        {
            let db = state.db.lock().expect("db");
            record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        }
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        copy_original_to_sandbox(&source, &sandbox.input_path()).expect("copy");
        write_minimal_docx(&sandbox.staged_path(OutputContractId::Docx));
        {
            let db = state.db.lock().expect("db");
            record_conversion_validated(
                &db,
                &plan,
                &validate_docx_output(&plan.staged_output).expect("hash"),
            )
            .expect("validated");
            let (mode, proof) =
                publication_preimage_v2(&plan, &destination, &sandbox).expect("preimage");
            record_conversion_publishing(
                &db,
                &plan,
                mode,
                proof.as_ref().map(SealedPreimage::hash),
            )
            .expect("publishing");
        }
        let hook = Arc::new((Mutex::new((false, false)), Condvar::new()));
        *TEST_RESOLVER_FILESYSTEM_HOOK.lock().expect("hook") = Some(Arc::clone(&hook));
        let db = Arc::clone(&state.db);
        let worker =
            thread::spawn(move || resolve_v2_after_commit_error(&db, &plan, &destination, sandbox));
        let (lock, wake) = &*hook;
        let mut hook_state = lock.lock().expect("hook state");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !hook_state.0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "resolver did not reach filesystem hook"
            );
            let (next, _) = wake.wait_timeout(hook_state, remaining).expect("hook wait");
            hook_state = next;
        }
        drop(hook_state);
        let acquired = thread::spawn({
            let db = Arc::clone(&state.db);
            move || db.try_lock().is_ok()
        })
        .join()
        .expect("db probe");
        assert!(
            acquired,
            "filesystem recovery must not retain the database mutex"
        );
        let mut hook_state = lock.lock().expect("hook state");
        hook_state.1 = true;
        wake.notify_all();
        drop(hook_state);
        assert_eq!(
            worker.join().expect("resolver").expect("terminal").state,
            JobStatus::Failed
        );
    }

    #[test]
    #[cfg(windows)]
    fn recovery_hash_gate_rejects_directory_leaf_without_opening_it() {
        let directory = tempdir().expect("temp");
        let leaf = directory.path().join("destination.docx");
        fs::create_dir(&leaf).expect("directory leaf");
        assert!(matches!(
            probe_recovery_artifact(&leaf),
            RecoveryArtifactState::Unsafe
        ));
        assert!(leaf.is_dir(), "recovery must preserve non-regular leaves");
    }

    #[test]
    #[cfg(windows)]
    fn v2_output_opening_rejects_output_name_or_mime_mismatch() {
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let source = directory.path().join("open.txt");
        fs::write(&source, "open").expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        write_minimal_docx(&plan.destination);
        let hash = sha256_path(&plan.destination).expect("hash");
        let state = state();
        let db = state.db.lock().expect("db");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        db.execute(
            "UPDATE jobs SET state='completed',progress=1.0 WHERE id=?1",
            [&plan.job_id],
        )
        .expect("complete");
        db.execute(
            "UPDATE conversion_journal SET state='published',staged_hash=?1 WHERE job_id=?2",
            params![hash, plan.job_id],
        )
        .expect("journal");
        db.execute(
            "INSERT INTO job_outputs (job_id,file_name,detected_mime,hash) VALUES (?1,?2,?3,?4)",
            params![
                plan.job_id,
                "wrong.docx",
                OutputContractId::Docx.mime(),
                hash
            ],
        )
        .expect("output");
        assert_eq!(
            resolve_job_output_directory(&db, &plan.job_id)
                .expect_err("name mismatch")
                .code,
            "JOB_OUTPUT_UNAVAILABLE"
        );
        db.execute(
            "UPDATE job_outputs SET file_name=?1,detected_mime='text/plain' WHERE job_id=?2",
            params!["open.docx", plan.job_id],
        )
        .expect("mime");
        assert_eq!(
            resolve_job_output_directory(&db, &plan.job_id)
                .expect_err("mime mismatch")
                .code,
            "JOB_OUTPUT_UNAVAILABLE"
        );
    }

    #[test]
    #[cfg(windows)]
    fn legacy_output_opening_rejects_reserved_and_ads_names() {
        for name in ["CON.docx", "safe.docx:ads"] {
            let state = state();
            let db = state.db.lock().expect("db");
            let directory = tempdir().expect("temp");
            let path = directory.path().join(name);
            insert_job(
                &db,
                "legacy-unsafe",
                JobStatus::Completed,
                false,
                Some(1.0),
                None,
            );
            db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES ('legacy-unsafe','published','in','hash',?1,?2,?2)", params![name, now()]).expect("journal");
            db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES ('legacy-unsafe','stage',?1,NULL,NULL,?2)", params![path.display().to_string(), now()]).expect("legacy");
            assert_eq!(
                resolve_job_output_directory(&db, "legacy-unsafe")
                    .expect_err("unsafe")
                    .code,
                "JOB_OUTPUT_UNAVAILABLE"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn pre_sandbox_terminal_absence_marks_cleanup_complete() {
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let source = directory.path().join("absent.txt");
        fs::write(&source, "absent").expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        let state = state();
        let db = state.db.lock().expect("db");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        record_conversion_cancelled(&db, &plan).expect("terminal");
        complete_absent_sandbox_cleanup_v2(&db, &plan.job_id, &destination);
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "complete"
        );
        assert!(!plan.sandbox.exists());
    }

    #[test]
    #[cfg(windows)]
    fn pre_sandbox_existing_coordinate_marks_attention_and_preserves_sentinel() {
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let source = directory.path().join("unsafe.txt");
        fs::write(&source, "unsafe").expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        fs::create_dir(&plan.sandbox).expect("foreign sandbox");
        let sentinel = plan.sandbox.join("sentinel");
        fs::write(&sentinel, "preserve").expect("sentinel");
        let state = state();
        let db = state.db.lock().expect("db");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        record_conversion_cancelled(&db, &plan).expect("terminal");
        complete_absent_sandbox_cleanup_v2(&db, &plan.job_id, &destination);
        complete_absent_sandbox_cleanup_v2(&db, &plan.job_id, &destination);
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "attention"
        );
        assert_eq!(fs::read(&sentinel).expect("preserved"), b"preserve");
        assert_eq!(db.query_row("SELECT COUNT(*) FROM job_events WHERE job_id=?1 AND code='CLEANUP_NEEDS_ATTENTION'", [&plan.job_id], |row| row.get::<_, i64>(0)).expect("attention event"), 1);
    }

    fn write_declared_zip(
        path: &Path,
        entries: usize,
        name_len: usize,
        compressed: u32,
        size: u32,
    ) {
        fn le16(target: &mut Vec<u8>, value: u16) {
            target.extend_from_slice(&value.to_le_bytes());
        }
        fn le32(target: &mut Vec<u8>, value: u32) {
            target.extend_from_slice(&value.to_le_bytes());
        }

        let mut local = Vec::new();
        let mut central = Vec::new();
        for index in 0..entries {
            let name = format!("e{index:04}{}", "x".repeat(name_len.saturating_sub(5)));
            let name_bytes = name.as_bytes();
            let offset = local.len() as u32;
            le32(&mut local, 0x0403_4b50);
            le16(&mut local, 20);
            le16(&mut local, 0);
            le16(&mut local, 0);
            le16(&mut local, 0);
            le16(&mut local, 0);
            le32(&mut local, 0);
            le32(&mut local, compressed);
            le32(&mut local, size);
            le16(&mut local, name_bytes.len() as u16);
            le16(&mut local, 0);
            local.extend_from_slice(name_bytes);

            le32(&mut central, 0x0201_4b50);
            le16(&mut central, 20);
            le16(&mut central, 20);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, compressed);
            le32(&mut central, size);
            le16(&mut central, name_bytes.len() as u16);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, offset);
            central.extend_from_slice(name_bytes);
        }
        let central_offset = local.len() as u32;
        let central_size = central.len() as u32;
        local.extend_from_slice(&central);
        le32(&mut local, 0x0605_4b50);
        le16(&mut local, 0);
        le16(&mut local, 0);
        le16(&mut local, entries as u16);
        le16(&mut local, entries as u16);
        le32(&mut local, central_size);
        le32(&mut local, central_offset);
        le16(&mut local, 0);
        fs::write(path, local).expect("declared zip");
    }

    fn insert_job(
        db: &Connection,
        id: &str,
        status: JobStatus,
        rollback_available: bool,
        progress: Option<f64>,
        error: Option<(&str, &str)>,
    ) {
        let timestamp = now();
        db.execute(
            "INSERT INTO jobs (id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available) \
             VALUES (?1,'conversion',?2,?3,?4,?4,?5,?6,?7)",
            params![
                id,
                status,
                progress,
                timestamp,
                error.map(|value| value.0),
                error.map(|value| value.1),
                rollback_available,
            ],
        )
        .expect("insert job");
    }

    fn event_rows(db: &Connection, job_id: &str) -> Vec<(i64, String, String, String)> {
        let mut statement = db
            .prepare("SELECT sequence,level,code,payload_json FROM job_events WHERE job_id=?1 ORDER BY sequence")
            .expect("events query");
        statement
            .query_map([job_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .expect("events rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("events")
    }
    #[test]
    fn registry_has_fifty_unique_entries() {
        let entries = capabilities().expect("registry");
        assert_eq!(entries.len(), 50);
        assert_eq!(
            entries.iter().map(|c| &c.id).collect::<HashSet<_>>().len(),
            50
        )
    }

    #[test]
    fn media_registry_requires_the_pinned_probe_pair_for_exactly_fifteen_routes() {
        let entries = capabilities().expect("registry");
        let expected = [
            "gif-to-mp4",
            "gif-to-webp",
            "mp3-to-wav",
            "wav-to-mp3",
            "flac-to-mp3",
            "mp3-to-aac",
            "wav-to-flac",
            "m4a-to-mp3",
            "ogg-to-mp3",
            "aiff-to-mp3",
            "mp4-to-avi",
            "avi-to-mp4",
            "mov-to-mp4",
            "mkv-to-mp4",
            "webm-to-mp4",
        ];
        let paired = entries
            .iter()
            .filter(|entry| entry.required_tools == ["ffmpeg", "ffprobe"])
            .map(|entry| entry.id.as_str())
            .collect::<HashSet<_>>();
        assert_eq!(paired.len(), expected.len());
        assert_eq!(paired, expected.into_iter().collect());
    }
    #[test]
    fn migration_has_contract_tables_constraints_foreign_keys_and_indexes() {
        let state = state();
        let db = state.db.lock().expect("lock");
        let tables: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN \
                 ('jobs','job_inputs','job_outputs','job_events','capabilities','adapter_status','profiles','cleanup_plans','cleanup_actions','recovery_entries','settings','audit_events','media_tool_use','media_job_details')",
                [],
                |row| row.get(0),
            )
            .expect("tables");
        assert_eq!(tables, 14);
        assert_eq!(
            db.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
                .expect("foreign keys"),
            1
        );
        assert!(db
            .execute("INSERT INTO jobs (id,kind,state,created_at,updated_at,rollback_available) VALUES ('invalid','conversion','unknown',?1,?1,0)", [now()])
            .is_err());
        assert!(db
            .execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) VALUES ('missing',1,?1,'info','EVENT','{}')", [now()])
            .is_err());
        insert_job(&db, "sequence", JobStatus::Queued, false, None, None);
        db.execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) VALUES ('sequence',1,?1,'info','EVENT','{}')", [now()]).expect("event");
        assert!(db
            .execute("INSERT INTO job_events (job_id,sequence,timestamp,level,code,payload_json) VALUES ('sequence',1,?1,'info','EVENT','{}')", [now()])
            .is_err());
        let encrypted_type: String = db
            .query_row(
                "SELECT type FROM pragma_table_info('profiles') WHERE name='encrypted_values'",
                [],
                |row| row.get(0),
            )
            .expect("profile blob");
        assert_eq!(encrypted_type, "BLOB");
        let indexes: i64 = db
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN ('idx_jobs_state_updated_at','idx_job_events_job_sequence','idx_job_inputs_job_id','idx_job_outputs_job_id','idx_cleanup_actions_plan_id','idx_recovery_entries_job_id')", [], |row| row.get(0))
            .expect("indexes");
        assert_eq!(indexes, 6);
    }

    #[test]
    fn media_migration_is_idempotent_and_enforces_the_frozen_contract() {
        let db = Connection::open_in_memory().expect("memory db");
        for _ in 0..2 {
            for migration in MIGRATIONS {
                db.execute_batch(migration).expect("idempotent migration");
            }
        }
        let table_count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('media_tool_use','media_job_details')",
                [],
                |row| row.get(0),
            )
            .expect("media tables");
        assert_eq!(table_count, 2);
        assert_eq!(
            db.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
                .expect("foreign keys"),
            1
        );
        insert_job(&db, "media-job", JobStatus::Queued, false, None, None);
        let valid_tool = "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffmpeg','direct','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre','version','configuration','now')";
        db.execute(valid_tool, []).expect("valid tool use");
        assert!(db.execute(valid_tool, []).is_err());
        db.execute("INSERT INTO media_job_details (job_id,route_id,output_extension,output_mime,options_json,validation_json) VALUES ('media-job','gif-to-mp4','mp4','video/mp4','{}','{}')", []).expect("valid details");
        for statement in [
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','nope','direct','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','nope','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'00',x'00000000000000000000000000000000','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'0000000000000000',x'00','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,'12345678',x'00000000000000000000000000000000','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'0000000000000000','1234567890123456','pre','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,post_file_id,post_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre','1234567890123456','post','version','configuration','now')",
            "INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,post_file_id,post_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre',x'00','post','version','configuration','now')",
        ] {
            assert!(db.execute(statement, []).is_err(), "must reject {statement}");
        }
        db.execute("INSERT INTO media_tool_use (job_id,tool,resolver_kind,requested_path,requested_sha256,canonical_path,canonical_size,volume_serial,pre_file_id,pre_sha256,post_file_id,post_sha256,version_line,configuration_sha256,checked_at) VALUES ('media-job','ffprobe','direct','requested','hash','canonical',0,x'0000000000000000',x'00000000000000000000000000000000','pre',x'00000000000000000000000000000000','post','version','configuration','now')", []).expect("valid post blob");
        let routes = [
            "gif-to-mp4",
            "gif-to-webp",
            "mp3-to-wav",
            "wav-to-mp3",
            "flac-to-mp3",
            "mp3-to-aac",
            "wav-to-flac",
            "m4a-to-mp3",
            "ogg-to-mp3",
            "aiff-to-mp3",
            "mp4-to-avi",
            "avi-to-mp4",
            "mov-to-mp4",
            "mkv-to-mp4",
            "webm-to-mp4",
        ];
        for (index, route) in routes.iter().enumerate() {
            let job_id = format!("media-route-{index}");
            insert_job(&db, &job_id, JobStatus::Queued, false, None, None);
            db.execute(
                "INSERT INTO media_job_details (job_id,route_id,output_extension,output_mime,options_json,validation_json) VALUES (?1,?2,'mp4','video/mp4','{}','{}')",
                params![job_id, *route],
            ).expect("accepted route");
        }
        assert!(db.execute("INSERT INTO media_job_details (job_id,route_id,output_extension,output_mime,options_json,validation_json) VALUES ('media-job','not-a-route','mp4','video/mp4','{}','{}')", []).is_err());
        db.execute("DELETE FROM jobs WHERE id='media-job'", [])
            .expect("delete job");
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM media_tool_use WHERE job_id='media-job'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .expect("tool cascade"),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM media_job_details WHERE job_id='media-job'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .expect("details cascade"),
            0
        );
        let foreign_keys: i64 = db.query_row("SELECT COUNT(*) FROM pragma_foreign_key_list('media_tool_use') WHERE \"table\"='jobs' AND on_delete='CASCADE'", [], |row| row.get(0)).expect("tool fk");
        assert_eq!(foreign_keys, 1);
        let detail_foreign_keys: i64 = db.query_row("SELECT COUNT(*) FROM pragma_foreign_key_list('media_job_details') WHERE \"table\"='jobs' AND on_delete='CASCADE'", [], |row| row.get(0)).expect("details fk");
        assert_eq!(detail_foreign_keys, 1);
    }

    #[test]
    fn conversion_recovery_v2_migration_is_replay_idempotent_and_sealed() {
        let fresh = Connection::open_in_memory().expect("fresh db");
        for _ in 0..2 {
            for migration in MIGRATIONS {
                fresh.execute_batch(migration).expect("replay migration");
            }
        }
        let prior = Connection::open_in_memory().expect("prior db");
        for migration in &MIGRATIONS[..4] {
            prior.execute_batch(migration).expect("pre-v2 migration");
        }
        insert_job(&prior, "prior-v2", JobStatus::Queued, false, None, None);
        prior.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES ('prior-v2','staged','input',NULL,'old.docx','now','now')", []).expect("prior journal");
        prior.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES ('prior-v2','stage','destination',NULL,NULL,'now')", []).expect("prior v1");
        for _ in 0..2 {
            prior.execute_batch(MIGRATIONS[4]).expect("v2 replay");
        }
        assert_eq!(
            prior
                .query_row(
                    "SELECT COUNT(*) FROM conversion_recovery WHERE job_id='prior-v2'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .expect("v1 preserved"),
            1
        );
        assert_eq!(
            prior
                .query_row("SELECT COUNT(*) FROM conversion_recovery_v2", [], |row| row
                    .get::<_, i64>(0))
                .expect("v2 empty"),
            0
        );

        insert_job(&fresh, "v2-valid", JobStatus::Queued, false, None, None);
        fresh.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES ('v2-valid','staged','input',NULL,'result.docx','now','now')", []).expect("journal");
        let valid = "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-valid',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx','replace','old','pending','now')";
        fresh.execute(valid, []).expect("valid v2 row");
        for (index, statement) in [
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('missing',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-1',1,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-2',2,'C:\\\\out',x'00',x'00000000000000000000000000000000','result.docx','docx',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-3',2,'C:\\\\out','12345678',x'00000000000000000000000000000000','result.docx','docx',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-4',2,'C:\\\\out',x'0000000000000000',x'00','result.docx','docx',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-5',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','mp4',NULL,NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-6',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx','create','old','pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-7',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx','replace',NULL,'pending','now')",
            "INSERT INTO conversion_recovery_v2 (job_id,coordinate_version,parent_path,parent_volume_serial,parent_file_id,final_name,contract_id,publish_mode,expected_previous_hash,cleanup_state,updated_at) VALUES ('v2-invalid-8',2,'C:\\\\out',x'0000000000000000',x'00000000000000000000000000000000','result.docx','docx',NULL,'old','pending','now')",
        ].iter().enumerate() {
            let job = format!("v2-invalid-{index}");
            insert_job(&fresh, &job, JobStatus::Queued, false, None, None);
            fresh.execute(&format!("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES ('{job}','staged','input',NULL,'result.docx','now','now')"), []).expect("invalid journal");
            assert!(fresh.execute(statement, []).is_err(), "must reject {statement}");
        }
        fresh
            .execute("DELETE FROM conversion_journal WHERE job_id='v2-valid'", [])
            .expect("delete journal");
        assert_eq!(
            fresh
                .query_row(
                    "SELECT COUNT(*) FROM conversion_recovery_v2 WHERE job_id='v2-valid'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .expect("cascade"),
            0
        );
    }

    #[test]
    fn job_status_serialization_and_full_transition_graph_are_stable() {
        let statuses = [
            JobStatus::Queued,
            JobStatus::Preparing,
            JobStatus::Running,
            JobStatus::Paused,
            JobStatus::Completed,
            JobStatus::Failed,
            JobStatus::Cancelled,
            JobStatus::RollingBack,
            JobStatus::RolledBack,
        ];
        let allowed = [
            (JobStatus::Queued, JobStatus::Preparing),
            (JobStatus::Queued, JobStatus::Cancelled),
            (JobStatus::Preparing, JobStatus::Running),
            (JobStatus::Preparing, JobStatus::Cancelled),
            (JobStatus::Running, JobStatus::Paused),
            (JobStatus::Running, JobStatus::Completed),
            (JobStatus::Running, JobStatus::Failed),
            (JobStatus::Running, JobStatus::Cancelled),
            (JobStatus::Paused, JobStatus::Running),
            (JobStatus::Paused, JobStatus::Cancelled),
            (JobStatus::Failed, JobStatus::Queued),
            (JobStatus::Cancelled, JobStatus::Queued),
            (JobStatus::Completed, JobStatus::RollingBack),
            (JobStatus::RollingBack, JobStatus::RolledBack),
            (JobStatus::RollingBack, JobStatus::Failed),
        ];
        for from in statuses {
            for to in statuses {
                assert_eq!(allowed_transition(from, to), allowed.contains(&(from, to)));
            }
        }
        assert_eq!(
            serde_json::to_string(&JobStatus::RollingBack).expect("serialize"),
            "\"rolling_back\""
        );
        assert_eq!(
            serde_json::from_str::<JobStatus>("\"queued\"").expect("deserialize"),
            JobStatus::Queued
        );
        let serialized = serde_json::to_value(Job {
            id: "job".into(),
            kind: "conversion".into(),
            state: JobStatus::Queued,
            progress: None,
            created_at: "now".into(),
            updated_at: "now".into(),
            error: None,
            rollback_available: false,
            retry_available: false,
        })
        .expect("job json");
        assert_eq!(serialized["state"], "queued");
        assert_eq!(serialized["rollbackAvailable"], false);
    }

    #[test]
    fn transitions_are_atomic_and_events_are_monotonic_and_redacted() {
        let state = state();
        let db = state.db.lock().expect("lock");
        insert_job(&db, "transition", JobStatus::Queued, false, None, None);
        for target in [
            JobStatus::Preparing,
            JobStatus::Running,
            JobStatus::Paused,
            JobStatus::Running,
        ] {
            transition(&db, "transition", target).expect("allowed transition");
        }
        let events = event_rows(&db, "transition");
        assert_eq!(
            events.iter().map(|event| event.0).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        assert!(events
            .iter()
            .all(|event| event.1 == "info" && event.3 == "{}"));
        let sentinel = "path-SENTINEL";
        insert_job(&db, sentinel, JobStatus::Completed, false, None, None);
        let error = transition(&db, sentinel, JobStatus::RollingBack).expect_err("unavailable");
        let encoded = serde_json::to_string(&error).expect("error json");
        assert_eq!(error.code, "ROLLBACK_UNAVAILABLE");
        assert!(!encoded.contains(sentinel));

        insert_job(&db, "atomic", JobStatus::Queued, false, None, None);
        db.execute_batch("CREATE TRIGGER reject_job_event BEFORE INSERT ON job_events BEGIN SELECT RAISE(ABORT, 'test'); END;")
            .expect("trigger");
        assert_eq!(
            transition(&db, "atomic", JobStatus::Preparing)
                .expect_err("atomic failure")
                .code,
            "STORAGE_UNAVAILABLE"
        );
        assert_eq!(
            get_job_from_db(&db, "atomic").expect("job").state,
            JobStatus::Queued
        );
        assert!(event_rows(&db, "atomic").is_empty());
    }

    #[test]
    fn rollback_gating_and_retry_reset_are_enforced() {
        let state = state();
        let db = state.db.lock().expect("lock");
        insert_job(&db, "rollback-off", JobStatus::Completed, false, None, None);
        assert_eq!(
            transition(&db, "rollback-off", JobStatus::RollingBack)
                .expect_err("rollback blocked")
                .code,
            "ROLLBACK_UNAVAILABLE"
        );
        insert_job(&db, "rollback-on", JobStatus::Completed, true, None, None);
        assert_eq!(
            transition(&db, "rollback-on", JobStatus::RollingBack)
                .expect("rollback")
                .state,
            JobStatus::RollingBack
        );
        insert_job(
            &db,
            "retry",
            JobStatus::Failed,
            false,
            Some(0.75),
            Some(("SOURCE_FAILURE", "job.failed")),
        );
        let retried = transition(&db, "retry", JobStatus::Queued).expect("retry");
        assert_eq!(retried.state, JobStatus::Queued);
        assert_eq!(retried.progress, None);
        assert_eq!(retried.error, None);
        assert_eq!(event_rows(&db, "retry")[0].2, "JOB_RETRIED");
    }

    #[test]
    fn startup_recovery_is_transactional_warns_once_and_is_idempotent() {
        let state = state();
        let db = state.db.lock().expect("lock");
        for (id, status) in [
            ("queued", JobStatus::Queued),
            ("preparing", JobStatus::Preparing),
            ("running", JobStatus::Running),
            ("paused", JobStatus::Paused),
        ] {
            insert_job(&db, id, status, false, None, None);
        }
        for (id, status) in [
            ("completed", JobStatus::Completed),
            ("failed", JobStatus::Failed),
            ("cancelled", JobStatus::Cancelled),
            ("rolling", JobStatus::RollingBack),
            ("rolled", JobStatus::RolledBack),
        ] {
            insert_job(&db, id, status, false, None, None);
        }
        recover_interrupted(&db).expect("recovery");
        for id in ["queued", "preparing", "running", "paused"] {
            let job = get_job_from_db(&db, id).expect("recovered job");
            assert_eq!(job.state, JobStatus::Failed);
            assert_eq!(job.error.expect("error").code, "INTERRUPTED_BY_SHUTDOWN");
            assert_eq!(
                event_rows(&db, id),
                vec![(
                    1,
                    "warning".into(),
                    "INTERRUPTED_BY_SHUTDOWN".into(),
                    "{}".into()
                )]
            );
        }
        for (id, status) in [
            ("completed", JobStatus::Completed),
            ("failed", JobStatus::Failed),
            ("cancelled", JobStatus::Cancelled),
            ("rolling", JobStatus::RollingBack),
            ("rolled", JobStatus::RolledBack),
        ] {
            assert_eq!(
                get_job_from_db(&db, id).expect("terminal job").state,
                status
            );
            assert!(event_rows(&db, id).is_empty());
        }
        recover_interrupted(&db).expect("second recovery");
        assert_eq!(event_rows(&db, "queued").len(), 1);
    }
    #[test]
    fn analyzes_without_mutating() {
        let dir = tempdir().expect("temp");
        let file = dir.path().join("report.txt");
        fs::write(&file, "hola").expect("write");
        let before = fs::read(&file).expect("read");
        let before_metadata = fs::metadata(&file).expect("metadata");
        let before_hash = format!("{:x}", Sha256::digest(&before));
        let asset = analyze_one(&file).expect("analyze");
        assert_eq!(asset.detected_mime, "text/plain");
        assert_eq!(before, fs::read(file).expect("read"));
        assert_eq!(asset.hash, before_hash);
        assert_eq!(asset.size, before_metadata.len());
        assert_eq!(
            fs::metadata(dir.path().join("report.txt"))
                .expect("metadata")
                .modified()
                .expect("mtime"),
            before_metadata.modified().expect("mtime")
        );
    }

    #[test]
    fn detects_common_magic_from_content() {
        let dir = tempdir().expect("temp");
        let cases: &[(&str, &[u8], &str)] = &[
            ("document.bin", b"%PDF-1.7", "application/pdf"),
            ("image.bin", b"\x89PNG\r\n\x1a\nrest", "image/png"),
            ("photo.bin", b"\xff\xd8\xff\xe0", "image/jpeg"),
            ("image2.bin", b"RIFF\0\0\0\0WEBP", "image/webp"),
            ("sound.bin", b"ID3\x04\0\0", "audio/mpeg"),
            ("wave.bin", b"RIFF\0\0\0\0WAVE", "audio/wav"),
        ];
        for (name, contents, expected) in cases {
            let file = dir.path().join(name);
            fs::write(&file, contents).expect("write");
            assert_eq!(
                analyze_one(&file).expect("analyze").detected_mime,
                *expected
            );
        }
    }

    #[test]
    fn text_requires_complete_utf8_and_conservative_controls() {
        let dir = tempdir().expect("temp");
        let unicode = dir.path().join("texto-unicode.txt");
        fs::write(&unicode, "hola, mundo \u{00f1}\u{1f30d}").expect("write");
        assert_eq!(
            analyze_one(&unicode).expect("analyze").detected_mime,
            "text/plain"
        );
        for (name, contents) in [
            ("empty", &b""[..]),
            ("corrupt", &b"hello\xff"[..]),
            ("controls", &b"safe\0but-not-text"[..]),
        ] {
            let file = dir.path().join(name);
            fs::write(&file, contents).expect("write");
            assert_eq!(
                analyze_one(&file).expect("analyze").detected_mime,
                "application/octet-stream"
            );
        }
    }

    #[test]
    fn reports_extension_mismatch_without_extension_fallback() {
        let dir = tempdir().expect("temp");
        let file = dir.path().join("looks-like-text.txt");
        fs::write(&file, b"%PDF-1.7").expect("write");
        let asset = analyze_one(&file).expect("analyze");
        assert_eq!(asset.detected_mime, "application/pdf");
        assert_eq!(asset.safe_metadata["extensionMismatch"], true);
        assert_eq!(asset.safe_metadata["detectorKind"], "magic");
    }

    #[test]
    fn identifies_safe_zip_containers_from_contents() {
        let dir = tempdir().expect("temp");
        let benign = dir.path().join("archive.data");
        write_zip(&benign, &[("notes.txt", b"hello")]);
        assert_eq!(
            analyze_one(&benign).expect("analyze").detected_mime,
            "application/zip"
        );

        let docx = dir.path().join("not-a-docx.bin");
        write_zip(
            &docx,
            &[("[Content_Types].xml", b"x"), ("word/document.xml", b"x")],
        );
        assert_eq!(
            analyze_one(&docx).expect("analyze").detected_mime,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );

        for (name, mime) in [
            ("book.bin", b"application/epub+zip".as_slice()),
            (
                "text.bin",
                b"application/vnd.oasis.opendocument.text".as_slice(),
            ),
        ] {
            let file = dir.path().join(name);
            write_zip(&file, &[("mimetype", mime)]);
            assert_eq!(
                analyze_one(&file).expect("analyze").detected_mime,
                std::str::from_utf8(mime).expect("mime")
            );
        }
    }

    #[test]
    fn malformed_and_suspicious_zip_inputs_are_safe() {
        let dir = tempdir().expect("temp");
        let malformed = dir.path().join("malformed");
        fs::write(&malformed, b"PK\x03\x04not-a-zip").expect("write");
        assert_eq!(
            analyze_one(&malformed).expect("analyze").detected_mime,
            "application/zip"
        );

        for (name, entries, name_len, compressed, size) in [
            ("many", ZIP_MAX_ENTRIES + 1, 8, 0, 0),
            ("long-name", 1, ZIP_MAX_NAME_BYTES + 1, 0, 0),
            ("large", 1, 8, 0, (ZIP_MAX_ENTRY_BYTES + 1) as u32),
            ("ratio", 1, 8, 1, (ZIP_MAX_RATIO + 1) as u32),
        ] {
            let file = dir.path().join(name);
            write_declared_zip(&file, entries, name_len, compressed, size);
            let error = analyze_one(&file).expect_err("limit error");
            assert_eq!(error.code, "ARCHIVE_LIMIT_EXCEEDED");
            assert_eq!(error.message_key, "error.archiveLimit");
        }
    }

    #[test]
    fn path_checks_and_snapshot_comparison_are_stable() {
        let dir = tempdir().expect("temp");
        let long_name = format!("spaces unicode \u{00f1} {}.txt", "x".repeat(180));
        let file = dir.path().join(long_name);
        fs::write(&file, "safe").expect("write");
        assert_eq!(
            analyze_one(&file).expect("analyze").detected_mime,
            "text/plain"
        );
        assert_eq!(
            analyze_one(&dir.path().join("missing"))
                .expect_err("missing")
                .code,
            "PATH_UNAVAILABLE"
        );
        assert_eq!(
            analyze_one(dir.path()).expect_err("directory").code,
            "PATH_NOT_FILE"
        );
        assert_eq!(
            analyze_one(Path::new(r"\\.\PhysicalDrive0"))
                .expect_err("device")
                .code,
            "PATH_UNAVAILABLE"
        );
        let timestamp = SystemTime::now();
        assert!(snapshots_match(
            FileSnapshot {
                size: 3,
                modified: timestamp,
                identity: None,
            },
            FileSnapshot {
                size: 3,
                modified: timestamp,
                identity: None,
            },
            3
        ));
        assert!(!snapshots_match(
            FileSnapshot {
                size: 3,
                modified: timestamp,
                identity: None,
            },
            FileSnapshot {
                size: 4,
                modified: timestamp,
                identity: None,
            },
            3
        ));
    }
    #[test]
    fn settings_reject_bad_concurrency() {
        let settings = Settings {
            concurrency: 5,
            ..Settings::default()
        };
        assert_eq!(
            validate_settings(&settings).expect_err("invalid").code,
            "SETTINGS_INVALID"
        )
    }
    #[test]
    fn settings_reject_invalid_adapter_paths() {
        let settings = Settings {
            adapter_paths: serde_json::json!(["not-an-object"]),
            ..Settings::default()
        };
        assert_eq!(
            validate_settings(&settings).expect_err("invalid").code,
            "SETTINGS_INVALID"
        );
    }
    #[test]
    fn locale_mapping_is_stable() {
        assert_eq!(locale_language(Some("es-EC")), "es");
        assert_eq!(locale_language(Some("en-US")), "en");
        assert_eq!(locale_language(Some("fr-FR")), "en");
        assert_eq!(locale_language(None), "en");
    }
    #[test]
    fn settings_scalar_and_ocr_validation_is_redacted() {
        let valid = Settings::default();
        assert!(validate_settings(&valid).is_ok());
        let cases: Vec<Settings> = vec![
            Settings {
                language: "xx-SENTINEL".into(),
                ..valid.clone()
            },
            Settings {
                theme: "xx-SENTINEL".into(),
                ..valid.clone()
            },
            Settings {
                naming_policy: "xx-SENTINEL".into(),
                ..valid.clone()
            },
            Settings {
                concurrency: 0,
                ..valid.clone()
            },
            Settings {
                recovery_limit_mb: 15,
                ..valid.clone()
            },
            Settings {
                history_retention_days: 0,
                ..valid.clone()
            },
            Settings {
                temporary_retention_days: 0,
                ..valid.clone()
            },
            Settings {
                output_directory: "x".repeat(32_768),
                ..valid.clone()
            },
            Settings {
                adapter_paths: serde_json::json!([]),
                ..valid.clone()
            },
            Settings {
                ocr_packages: vec![],
                ..valid.clone()
            },
            Settings {
                ocr_packages: vec!["eng".into(), "eng".into()],
                ..valid.clone()
            },
            Settings {
                ocr_packages: vec!["a/".into()],
                ..valid.clone()
            },
            Settings {
                ocr_packages: vec!["a".repeat(17)],
                ..valid
            },
        ];
        for settings in cases {
            let error = validate_settings(&settings).expect_err("invalid");
            let encoded = serde_json::to_string(&error).expect("serialize");
            assert!(encoded.contains("field") && encoded.contains("restoreSafeValue"));
            assert!(!encoded.contains("SENTINEL"));
        }
    }
    #[test]
    fn settings_paths_validate_and_redact_temp_roots() {
        let dir = tempdir().expect("temp");
        let root = dir.path();
        let output = root.join("salida ñ");
        fs::create_dir(&output).expect("dir");
        let model = root.join("model.bin");
        fs::write(&model, "model").expect("file");
        let executable = root.join("Herramienta ñ.exe");
        fs::copy(std::env::current_exe().expect("exe"), &executable).expect("copy");
        let valid = Settings {
            output_directory: output.display().to_string(),
            recovery_directory: output.display().to_string(),
            whisper_model: model.display().to_string(),
            voice: model.display().to_string(),
            adapter_paths: serde_json::json!({"ffmpeg":executable}),
            ..Settings::default()
        };
        assert!(validate_settings(&valid).is_ok());
        let cases = vec![
            Settings {
                output_directory: root.join("missing").display().to_string(),
                ..valid.clone()
            },
            Settings {
                whisper_model: output.display().to_string(),
                ..valid.clone()
            },
            Settings {
                output_directory: model.display().to_string(),
                ..valid.clone()
            },
            Settings {
                adapter_paths: serde_json::json!({"unknown": executable}),
                ..valid.clone()
            },
            Settings {
                adapter_paths: serde_json::json!({"ffmpeg": 5}),
                ..valid.clone()
            },
            Settings {
                adapter_paths: serde_json::json!({"ffmpeg": model}),
                ..valid
            },
        ];
        for settings in cases {
            let error = validate_settings(&settings).expect_err("invalid");
            assert_eq!(error.code, "SETTINGS_INVALID");
            let serialized = serde_json::to_string(&error).expect("json");
            assert!(serialized.contains("field") && serialized.contains("restoreSafeValue"));
            assert!(!serialized.contains(&root.display().to_string()));
        }
    }

    fn adapter_fixture(root: &Path, folder: &str, executable: &str) -> PathBuf {
        let directory = root.join(folder);
        fs::create_dir_all(&directory).expect("adapter directory");
        let path = directory.join(executable);
        fs::write(&path, b"fixture").expect("adapter fixture");
        path
    }

    #[test]
    fn adapter_registry_matches_capability_authority() {
        let registry = capabilities().expect("capabilities");
        let ids = tool_specs().iter().map(|spec| spec.id).collect::<Vec<_>>();
        assert_eq!(
            ids,
            vec![
                "libreoffice",
                "pandoc",
                "calibre",
                "chromium",
                "imagemagick",
                "libheif",
                "ffmpeg",
                "darktable",
                "whisper-cpp",
                "piper",
            ]
        );
        for spec in tool_specs() {
            let mut capability_ids = registry
                .iter()
                .filter(|capability| capability.adapter_id == spec.id)
                .map(|capability| capability.id.as_str())
                .collect::<Vec<_>>();
            capability_ids.sort_unstable();
            assert!(!capability_ids.is_empty());
        }
    }

    #[test]
    fn adapter_resolution_prioritizes_configured_known_then_path_and_uses_fixed_args() {
        let directory = tempdir().expect("temp");
        let spec = tool_specs()
            .iter()
            .copied()
            .find(|spec| spec.id == "ffmpeg")
            .expect("ffmpeg spec");
        let configured = adapter_fixture(directory.path(), "configured", "ffmpeg.exe");
        let known = adapter_fixture(directory.path(), "known", "ffmpeg.exe");
        let path = adapter_fixture(directory.path(), "path", "ffmpeg.exe");
        let configured_canonical = configured.canonicalize().expect("canonical");
        let known_canonical = known.canonicalize().expect("canonical");
        let path_canonical = path.canonicalize().expect("canonical");
        let mut calls = Vec::new();
        let resolution = resolve_adapter(
            spec,
            configured.to_str(),
            vec![known.clone()],
            vec![path.clone()],
            |candidate, args| {
                calls.push((
                    candidate.to_path_buf(),
                    args.iter().map(ToString::to_string).collect::<Vec<_>>(),
                ));
                (candidate == known_canonical).then(|| "ffmpeg version 7.0".into())
            },
        );
        assert!(resolution
            .path
            .as_ref()
            .is_some_and(|resolved| resolved.as_path() == known_canonical.as_path()));
        assert_eq!(resolution.version.as_deref(), Some("ffmpeg version 7.0"));
        assert_eq!(calls.len(), 2);
        assert!(calls[0].0 == configured_canonical && calls[0].1 == ["-version"]);
        assert!(
            calls[1].0 == known.canonicalize().expect("canonical") && calls[1].1 == ["-version"]
        );
        assert!(!calls
            .iter()
            .any(|(candidate, _)| candidate == &path_canonical));

        let mut path_calls = Vec::new();
        let path_resolution = resolve_adapter(
            spec,
            None,
            vec![known.clone()],
            vec![path.clone()],
            |candidate, _| {
                path_calls.push(candidate.to_path_buf());
                (candidate == path_canonical).then(|| "ffmpeg version 7.0".into())
            },
        );
        assert!(path_resolution
            .path
            .as_ref()
            .is_some_and(|resolved| resolved.as_path() == path_canonical.as_path()));
        assert_eq!(path_calls.len(), 2);
    }

    #[test]
    fn adapter_resolution_handles_missing_nonzero_timeout_and_unicode_paths_without_leaks() {
        let directory = tempdir().expect("temp");
        let spec = tool_specs()
            .iter()
            .copied()
            .find(|spec| spec.id == "ffmpeg")
            .expect("ffmpeg spec");
        let missing = resolve_adapter(spec, None, Vec::new(), Vec::new(), |_, _| {
            Some("unused".into())
        });
        assert!(!missing.candidate_seen && missing.path.is_none());

        let unicode = adapter_fixture(directory.path(), "espacios \u{00f1}", "ffmpeg.exe");
        let mut attempts = 0;
        let failed = resolve_adapter(spec, unicode.to_str(), Vec::new(), Vec::new(), |_, _| {
            attempts += 1;
            None
        });
        assert_eq!(
            attempts, 1,
            "nonzero and timeout outcomes are both probe failures"
        );
        assert!(failed.candidate_seen && failed.path.is_none());
        let sensitive = unicode.display().to_string();
        let diagnostic = format!("{:?}", failed);
        assert!(!diagnostic.contains(&sensitive));
        for outcome in ["nonzero", "timeout"] {
            let resolution =
                resolve_adapter(spec, unicode.to_str(), Vec::new(), Vec::new(), |_, _| {
                    let _ = outcome;
                    None
                });
            assert!(resolution.candidate_seen && resolution.path.is_none());
        }
    }

    #[test]
    fn probe_output_capture_is_bounded_drained_and_redacted() {
        let budget = Arc::new(AtomicUsize::new(1024));
        let stdout = vec![b'a'; 32 * 1024];
        let stderr = vec![b'b'; 32 * 1024];
        let stdout_thread = {
            let budget = Arc::clone(&budget);
            thread::spawn(move || drain_limited(std::io::Cursor::new(stdout), budget))
        };
        let stderr_thread = {
            let budget = Arc::clone(&budget);
            thread::spawn(move || drain_limited(std::io::Cursor::new(stderr), budget))
        };
        let captured = stdout_thread.join().expect("stdout").len()
            + stderr_thread.join().expect("stderr").len();
        assert!(captured <= 1024);
        assert_eq!(budget.load(Ordering::Relaxed), 0);
        let version =
            safe_version_line(b"C:\\Users\\SENTINEL\\tool.exe\n", b"ffmpeg version 7.0\n")
                .expect("safe version");
        assert_eq!(version, "ffmpeg version 7.0");
        assert!(!version.contains("SENTINEL"));
        assert!(safe_version_line(b"x".repeat(PROBE_VERSION_CHARS + 1).as_slice(), b"").is_none());
        assert!(safe_version_line(b"no version information\n", b"").is_none());
    }

    #[test]
    fn every_adapter_uses_its_fixed_probe_vector() {
        let vectors = tool_specs()
            .iter()
            .flat_map(|spec| {
                spec.executables
                    .iter()
                    .map(move |executable| (spec.id, executable.name, executable.probe_args))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            vectors,
            vec![
                ("libreoffice", "soffice.exe", &["--version"][..]),
                ("pandoc", "pandoc.exe", &["--version"][..]),
                ("calibre", "ebook-convert.exe", &["--version"][..]),
                ("chromium", "chrome.exe", &["--version"][..]),
                ("chromium", "chromium.exe", &["--version"][..]),
                ("imagemagick", "magick.exe", &["-version"][..]),
                ("libheif", "heif-dec.exe", &["-v"][..]),
                ("ffmpeg", "ffmpeg.exe", &["-version"][..]),
                ("darktable", "darktable-cli.exe", &["--version"][..]),
                ("whisper-cpp", "whisper-cli.exe", &["--version"][..]),
                ("piper", "piper.exe", &["--version"][..]),
            ]
        );
    }

    #[test]
    fn zero_exit_without_a_safe_version_is_not_available() {
        let directory = tempdir().expect("temp");
        let spec = tool_specs()
            .iter()
            .copied()
            .find(|spec| spec.id == "ffmpeg")
            .expect("ffmpeg spec");
        let candidate = adapter_fixture(directory.path(), "probe", "ffmpeg.exe");
        let result = resolve_adapter(spec, candidate.to_str(), Vec::new(), Vec::new(), |_, _| {
            None
        });
        assert!(result.candidate_seen && result.path.is_none() && result.version.is_none());
        assert!(completed_probe_version(true, b"non-version output\n", b"").is_none());
    }

    #[cfg(windows)]
    #[test]
    #[allow(clippy::zombie_processes)] // The parent fixture must leave this child for Job Object cleanup.
    fn windows_probe_kills_lingering_pipe_descendants_before_drain_join() {
        const FIXTURE: &str = "DOCUPILOT_ADAPTER_PROBE_FIXTURE";
        const READY: &str = "DOCUPILOT_ADAPTER_PROBE_READY";
        match std::env::var(FIXTURE).as_deref() {
            Ok("descendant") => {
                thread::sleep(Duration::from_secs(10));
            }
            Ok("parent") => {
                let executable = std::env::current_exe().expect("fixture executable");
                let ready = std::env::var_os(READY).expect("fixture readiness");
                let _descendant = Command::new(executable)
                    .args([
                        "--exact",
                        "tests::windows_probe_kills_lingering_pipe_descendants_before_drain_join",
                        "--nocapture",
                    ])
                    .env(FIXTURE, "descendant")
                    .spawn()
                    .expect("fixture descendant");
                fs::write(PathBuf::from(ready), b"ready").expect("fixture ready");
                thread::sleep(Duration::from_secs(10));
            }
            Ok("success-parent") => {
                let executable = std::env::current_exe().expect("fixture executable");
                let ready = std::env::var_os(READY).expect("fixture readiness");
                let _descendant = Command::new(executable)
                    .args([
                        "--exact",
                        "tests::windows_probe_kills_lingering_pipe_descendants_before_drain_join",
                        "--nocapture",
                    ])
                    .env(FIXTURE, "descendant")
                    .spawn()
                    .expect("fixture descendant");
                fs::write(PathBuf::from(ready), b"ready").expect("fixture ready");
            }
            _ => {
                let directory = tempdir().expect("fixture directory");
                let ready = directory.path().join("ready");
                let fixture = std::ffi::OsStr::new("parent");
                let started = Instant::now();
                let result = probe_adapter(
                    &std::env::current_exe().expect("fixture executable"),
                    &[
                        "--exact",
                        "tests::windows_probe_kills_lingering_pipe_descendants_before_drain_join",
                        "--nocapture",
                    ],
                    Duration::from_secs(2),
                    &[(FIXTURE, fixture), (READY, ready.as_os_str())],
                );
                assert!(ready.is_file());
                assert!(result.is_none());
                assert!(started.elapsed() < Duration::from_secs(5));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_probe_closes_job_before_drain_after_successful_parent() {
        const FIXTURE: &str = "DOCUPILOT_ADAPTER_PROBE_FIXTURE";
        const READY: &str = "DOCUPILOT_ADAPTER_PROBE_READY";
        let directory = tempdir().expect("fixture directory");
        let ready = directory.path().join("ready");
        let fixture = std::ffi::OsStr::new("success-parent");
        let started = Instant::now();
        let result = probe_adapter(
            &std::env::current_exe().expect("fixture executable"),
            &[
                "--exact",
                "tests::windows_probe_kills_lingering_pipe_descendants_before_drain_join",
                "--nocapture",
            ],
            Duration::from_secs(2),
            &[(FIXTURE, fixture), (READY, ready.as_os_str())],
        );
        assert!(ready.is_file());
        assert!(result.is_some());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    #[cfg(windows)]
    fn txt_to_docx_intent_precedes_sandbox_and_copy_by_handle() {
        let directory = tempdir().expect("temp");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("output");
        let original = directory.path().join("texto ñ con espacios.txt");
        fs::write(&original, "hola ñ\nline two").expect("source");
        let asset = analyze_one(&original).expect("analyze");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: asset.clone(),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        assert_eq!(plan.input_hash, asset.hash);
        assert!(plan
            .sandbox
            .starts_with(output.canonicalize().expect("canonical output")));
        assert!(!plan.copied_input.starts_with(&plan.source_path));
        assert!(
            !plan.sandbox.exists(),
            "intent must precede sandbox creation"
        );
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        let copied = copy_original_to_sandbox(&original, &sandbox.input_path()).expect("copy");
        assert_eq!(copied.hash, asset.hash);
        assert_eq!(
            fs::read(&original).expect("original"),
            fs::read(sandbox.input_path()).expect("copy")
        );
        assert_eq!(
            plan.destination.file_name().and_then(|v| v.to_str()),
            Some("texto ñ con espacios.docx")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_source_proof_rejects_same_content_path_swap_by_file_id() {
        let directory = tempdir().expect("temp");
        let original = directory.path().join("original.txt");
        let replacement = directory.path().join("replacement.txt");
        fs::write(&original, b"same").expect("original");
        let expected = source_proof_from_path(&original).expect("proof");
        fs::write(&replacement, b"same").expect("replacement");
        fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .expect("replacement handle")
            .set_times(fs::FileTimes::new().set_modified(expected.snapshot.modified))
            .expect("preserve replacement mtime");
        fs::remove_file(&original).expect("remove original");
        fs::rename(&replacement, &original).expect("swap path");

        let actual = source_proof_from_path(&original).expect("swapped proof");
        assert_eq!(actual.hash, expected.hash);
        assert_eq!(actual.snapshot.size, expected.snapshot.size);
        assert_eq!(actual.snapshot.modified, expected.snapshot.modified);
        assert_ne!(actual.snapshot.identity, expected.snapshot.identity);
        assert_eq!(
            verify_source_proof(&original, &expected)
                .expect_err("swapped path must be rejected")
                .code,
            "SOURCE_REVALIDATION_FAILED"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_source_proof_rejects_mutated_original() {
        let directory = tempdir().expect("temp");
        let original = directory.path().join("original.txt");
        fs::write(&original, b"before").expect("original");
        let expected = source_proof_from_path(&original).expect("proof");
        fs::write(&original, b"after!").expect("mutate");

        assert_eq!(
            verify_source_proof(&original, &expected)
                .expect_err("mutation must be rejected")
                .code,
            "SOURCE_REVALIDATION_FAILED"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_source_proof_accepts_unchanged_original_and_copy_is_intact() {
        let directory = tempdir().expect("temp");
        let original = directory.path().join("original.txt");
        let copied = directory.path().join("copied.txt");
        let contents = b"unchanged\nsource";
        fs::write(&original, contents).expect("original");

        let expected = copy_original_to_sandbox(&original, &copied).expect("copy by handle");
        verify_source_proof(&original, &expected).expect("unchanged source accepted");
        assert_eq!(fs::read(&original).expect("original read"), contents);
        assert_eq!(fs::read(&copied).expect("copied read"), contents);
    }

    #[test]
    fn docx_validator_and_publisher_refuse_collisions_without_touching_original() {
        let directory = tempdir().expect("temp");
        let staging = directory.path().join(".docupilot-staging-test");
        fs::create_dir(&staging).expect("staging");
        let staged = staging.join("result.docx");
        write_minimal_docx(&staged);
        let destination = directory.path().join("out.docx");
        fs::write(&destination, b"existing").expect("existing");
        let plan = SealedTxtToDocxPlan {
            job_id: "test".into(),
            input_hash: "a".repeat(64),
            source_proof: SourceProof {
                hash: "a".repeat(64),
                snapshot: FileSnapshot {
                    size: 0,
                    modified: SystemTime::UNIX_EPOCH,
                    identity: None,
                },
            },
            source_path: directory.path().join("never-read.txt"),
            sandbox: staging,
            copied_input: directory.path().join("never-read-copy.txt"),
            staged_output: staged,
            destination: destination.clone(),
            collision: CollisionPolicy::Fail,
        };
        assert_eq!(
            publish_staged_docx(&plan).expect_err("collision").code,
            "OUTPUT_ALREADY_EXISTS"
        );
        assert_eq!(
            fs::read(&destination).expect("original destination"),
            b"existing"
        );
    }

    #[test]
    fn publisher_requires_staged_file_sync_before_any_move() {
        let directory = tempdir().expect("temp");
        let staging = directory.path().join("staging");
        fs::create_dir(&staging).expect("staging");
        let staged = staging.join("result.docx");
        write_minimal_docx(&staged);
        let destination = directory.path().join("out.docx");
        let plan = SealedTxtToDocxPlan {
            job_id: "sync-failure".into(),
            input_hash: "a".repeat(64),
            source_proof: SourceProof {
                hash: "a".repeat(64),
                snapshot: FileSnapshot {
                    size: 0,
                    modified: SystemTime::UNIX_EPOCH,
                    identity: None,
                },
            },
            source_path: directory.path().join("source.txt"),
            sandbox: staging,
            copied_input: directory.path().join("input.txt"),
            staged_output: staged,
            destination: destination.clone(),
            collision: CollisionPolicy::Fail,
        };
        *TEST_FAIL_STAGED_SYNC_PATH.lock().expect("sync hook") = Some(plan.staged_output.clone());
        let result = publish_staged_docx(&plan).expect_err("sync failure");
        *TEST_FAIL_STAGED_SYNC_PATH.lock().expect("sync hook") = None;
        assert_eq!(result.code, "PUBLISH_DURABILITY_FAILED");
        assert!(!destination.exists());
        assert!(plan.staged_output.exists());
    }

    #[test]
    fn docx_validator_requires_safe_ooxml_parts_and_well_formed_relationships() {
        let directory = tempdir().expect("temp");
        let valid = directory.path().join("valid.docx");
        write_minimal_docx(&valid);
        validate_docx_output(&valid).expect("minimal DOCX");

        let empty = directory.path().join("empty.docx");
        fs::write(&empty, []).expect("empty");
        assert_eq!(
            validate_docx_output(&empty).expect_err("empty").code,
            "OUTPUT_INVALID"
        );
        let corrupt = directory.path().join("corrupt.docx");
        fs::write(&corrupt, b"not a zip").expect("corrupt");
        assert_eq!(
            validate_docx_output(&corrupt).expect_err("corrupt").code,
            "OUTPUT_INVALID"
        );
        for (name, entries) in [
            (
                "missing-content-types.docx",
                vec![
                    ("_rels/.rels", b"<Relationships/>".as_slice()),
                    ("word/document.xml", b"<document/>".as_slice()),
                ],
            ),
            (
                "malformed-xml.docx",
                vec![
                    ("[Content_Types].xml", b"<Types>".as_slice()),
                    ("_rels/.rels", b"<Relationships/>".as_slice()),
                    ("word/document.xml", b"<document/>".as_slice()),
                ],
            ),
            (
                "bad-content-types.docx",
                vec![
                    ("[Content_Types].xml", b"<Types><Override PartName=\"/word/document.xml\" ContentType=\"text/plain\"/></Types>".as_slice()),
                    ("_rels/.rels", b"<Relationships><Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>".as_slice()),
                    ("word/document.xml", b"<document/>".as_slice()),
                ],
            ),
            (
                "bad-rels.docx",
                vec![
                    ("[Content_Types].xml", b"<Types><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>".as_slice()),
                    ("_rels/.rels", b"<Relationships><Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"../word/document.xml\"/></Relationships>".as_slice()),
                    ("word/document.xml", b"<document/>".as_slice()),
                ],
            ),
            (
                "traversal.docx",
                vec![
                    ("[Content_Types].xml", b"<Types/>".as_slice()),
                    ("_rels/.rels", b"<Relationships/>".as_slice()),
                    ("word/document.xml", b"<document/>".as_slice()),
                    ("../escape.xml", b"escape".as_slice()),
                ],
            ),
        ] {
            let path = directory.path().join(name);
            write_zip(&path, &entries);
            assert_eq!(
                validate_docx_output(&path).expect_err("invalid DOCX").code,
                "OUTPUT_INVALID"
            );
        }
        let symlink = directory.path().join("symlink.docx");
        let file = fs::File::create(&symlink).expect("zip file");
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file(
                "word/link.xml",
                zip::write::SimpleFileOptions::default().unix_permissions(0o120777),
            )
            .expect("symlink entry");
        writer.write_all(b"target").expect("symlink target");
        writer.finish().expect("finish");
        assert_eq!(
            validate_docx_output(&symlink)
                .expect_err("zip symlink rejected")
                .code,
            "OUTPUT_INVALID"
        );
        let wrong_namespaces = directory.path().join("wrong-namespaces.docx");
        write_zip(&wrong_namespaces, &[
            ("[Content_Types].xml", b"<Types><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>"),
            ("_rels/.rels", b"<Relationships><Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>"),
            ("word/document.xml", b"<w:document xmlns:w=\"urn:not-wordprocessingml\"><w:body/></w:document>"),
        ]);
        assert_eq!(
            validate_docx_output(&wrong_namespaces)
                .expect_err("wrong OOXML namespaces")
                .code,
            "OUTPUT_INVALID"
        );
        let wrong_roots = directory.path().join("wrong-ooxml-roots.docx");
        write_zip(&wrong_roots, &[
            ("[Content_Types].xml", b"<NotTypes xmlns:ct=\"http://schemas.openxmlformats.org/package/2006/content-types\"><ct:Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></NotTypes>"),
            ("_rels/.rels", b"<NotRelationships xmlns:r=\"http://schemas.openxmlformats.org/package/2006/relationships\"><r:Relationship Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></NotRelationships>"),
            ("word/document.xml", b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>"),
        ]);
        assert_eq!(
            validate_docx_output(&wrong_roots)
                .expect_err("noncanonical OOXML roots")
                .code,
            "OUTPUT_INVALID"
        );
    }

    #[test]
    fn worker_response_is_single_line_closed_authenticated_and_confined() {
        let job_id = Uuid::new_v4().to_string();
        let nonce = "a".repeat(64);
        let completed = serde_json::json!({
            "protocolVersion": 1,
            "type": "completed",
            "jobId": job_id,
            "nonce": nonce,
            "sequence": 1,
            "artifacts": ["result.docx"],
        });
        let line = format!("{}\n", serde_json::to_string(&completed).expect("json"));
        assert!(matches!(
            parse_worker_response(line.as_bytes(), &job_id, &nonce).expect("completed"),
            WorkerResponse::Completed(_)
        ));
        let authenticated_error = serde_json::json!({
            "protocolVersion": 1,
            "type": "error",
            "jobId": job_id,
            "nonce": nonce,
            "sequence": 1,
            "code": "TXT_ENCODING_INVALID",
            "safeMessage": "The copied text file is not UTF-8.",
        });
        let error_line = format!(
            "{}\n",
            serde_json::to_string(&authenticated_error).expect("json")
        );
        assert!(matches!(
            parse_worker_response(error_line.as_bytes(), &job_id, &nonce).expect("error"),
            WorkerResponse::Error(_)
        ));
        let cases = [
            format!(
                "{}\n",
                serde_json::json!({
                    "protocolVersion": 1, "type": "completed", "jobId": job_id, "nonce": nonce,
                    "sequence": 1, "artifacts": ["result.docx"], "extra": true,
                })
            ),
            format!("{line}{line}"),
            format!("{line}\n"),
            format!(
                "{}\n",
                serde_json::json!({
                    "protocolVersion": 1, "type": "completed", "jobId": job_id, "nonce": nonce,
                    "sequence": 2, "artifacts": ["result.docx"],
                })
            ),
            format!(
                "{}\n",
                serde_json::json!({
                    "protocolVersion": 1, "type": "completed", "jobId": job_id, "nonce": nonce,
                    "sequence": 1, "artifacts": ["other.docx"],
                })
            ),
        ];
        for case in cases {
            assert_eq!(
                parse_worker_response(case.as_bytes(), &job_id, &nonce)
                    .expect_err("closed protocol rejects invalid response")
                    .code,
                "BUNDLED_WORKER_AUTH_FAILED"
            );
        }
        let mut oversized = vec![b'x'; WORKER_RESPONSE_MAX_BYTES];
        oversized.push(b'\n');
        assert_eq!(
            parse_worker_response(&oversized, &job_id, &nonce)
                .expect_err("oversized response")
                .code,
            "BUNDLED_WORKER_AUTH_FAILED"
        );

        let directory = tempdir().expect("temp");
        let sandbox = directory.path().join("sandbox");
        fs::create_dir(&sandbox).expect("sandbox");
        fs::write(sandbox.join("input.txt"), "input").expect("input");
        fs::write(sandbox.join("request.jsonl"), "request").expect("request");
        fs::write(sandbox.join("response.jsonl"), "response").expect("response");
        write_minimal_docx(&sandbox.join("result.docx"));
        let plan = SealedTxtToDocxPlan {
            job_id,
            input_hash: "a".repeat(64),
            source_proof: SourceProof {
                hash: "a".repeat(64),
                snapshot: FileSnapshot {
                    size: 0,
                    modified: SystemTime::UNIX_EPOCH,
                    identity: None,
                },
            },
            source_path: directory.path().join("original.txt"),
            copied_input: sandbox.join("input.txt"),
            staged_output: sandbox.join("result.docx"),
            sandbox: sandbox.clone(),
            destination: directory.path().join("out.docx"),
            collision: CollisionPolicy::Fail,
        };
        resolve_worker_output_artifact(&plan).expect("sealed output");
        fs::write(sandbox.join("unexpected-output.bin"), "extra").expect("extra output");
        assert_eq!(
            resolve_worker_output_artifact(&plan)
                .expect_err("extra worker output")
                .code,
            "BUNDLED_WORKER_AUTH_FAILED"
        );
        fs::remove_file(sandbox.join("unexpected-output.bin")).expect("remove test extra");
        #[cfg(windows)]
        {
            let outside = directory.path().join("outside.docx");
            write_minimal_docx(&outside);
            fs::remove_file(sandbox.join("result.docx")).expect("remove sealed output");
            if std::os::windows::fs::symlink_file(&outside, sandbox.join("result.docx")).is_ok() {
                assert_eq!(
                    resolve_worker_output_artifact(&plan)
                        .expect_err("reparse output")
                        .code,
                    "BUNDLED_WORKER_AUTH_FAILED"
                );
            }
        }
    }

    #[test]
    fn txt_worker_descriptor_serialization_is_byte_stable() {
        let plan = SealedTxtToDocxPlan {
            job_id: "00000000-0000-0000-0000-000000000000".into(),
            input_hash: "0".repeat(64),
            source_proof: SourceProof {
                hash: "0".repeat(64),
                snapshot: FileSnapshot {
                    size: 0,
                    modified: SystemTime::UNIX_EPOCH,
                    identity: None,
                },
            },
            source_path: PathBuf::from("C:\\safe\\source.txt"),
            sandbox: PathBuf::from("C:\\safe\\sandbox"),
            copied_input: PathBuf::from("C:\\safe\\sandbox\\input.txt"),
            staged_output: PathBuf::from("C:\\safe\\sandbox\\result.docx"),
            destination: PathBuf::from("C:\\safe\\output.docx"),
            collision: CollisionPolicy::Fail,
        };
        let line = worker_descriptor_line(&plan, &"a".repeat(64)).expect("descriptor");
        assert_eq!(
            line,
            b"{\"inputArtifact\":\"input.txt\",\"jobId\":\"00000000-0000-0000-0000-000000000000\",\"nonce\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"operation\":\"txt-to-docx\",\"outputArtifact\":\"result.docx\",\"protocolVersion\":1}\n"
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&line)),
            "0371b2b5aafd29185b5a8929f0e3ceb1c5826d8f1868fd98d0304d37b35e6cd1"
        );
    }

    #[cfg(windows)]
    fn external_provider_fixture(directory: &Path, name: &str) -> PathBuf {
        let template = directory.join("provider-fixture-template.exe");
        if !template.is_file() {
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/docupilot_provider_fixture.rs");
            let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let status = Command::new(rustc)
                .arg(&source)
                .arg("--edition=2021")
                .arg("-o")
                .arg(&template)
                .status()
                .expect("compile external provider fixture");
            assert!(status.success(), "external provider fixture compilation");
        }
        let executable = directory.join(format!("{name}.exe"));
        fs::copy(&template, &executable).expect("fixture copy");
        executable
    }

    #[cfg(windows)]
    #[test]
    fn windows_external_provider_inspect_is_real_closed_and_bounded() {
        let directory = tempdir().expect("temp");
        let valid = external_provider_fixture(directory.path(), "provider-valid");
        let draft = inspect_external_pdf_provider(valid.display().to_string()).expect("inspect");
        assert!(!draft.consent);
        assert_eq!(
            draft.executable_path,
            valid
                .canonicalize()
                .expect("canonical")
                .display()
                .to_string()
        );
        assert_eq!(draft.handshake.provider_id, "fixture");
        assert_eq!(draft.handshake.capabilities, ["pdf-to-docx"]);

        let generic = external_provider_fixture(directory.path(), "python");
        assert_eq!(
            inspect_external_pdf_provider(generic.display().to_string())
                .expect_err("generic executable rejected")
                .code,
            "EXTERNAL_PROVIDER_INVALID"
        );
        for name in [
            "provider-extra",
            "provider-malformed",
            "provider-oversize",
            "provider-unsupported",
            "provider-empty-license",
        ] {
            let fixture = external_provider_fixture(directory.path(), name);
            assert_eq!(
                inspect_external_pdf_provider(fixture.display().to_string())
                    .expect_err("invalid handshake rejected")
                    .code,
                "EXTERNAL_PROVIDER_HANDSHAKE_INVALID"
            );
        }
        let nonzero = external_provider_fixture(directory.path(), "provider-nonzero");
        assert_eq!(
            inspect_external_pdf_provider(nonzero.display().to_string())
                .expect_err("nonzero rejected")
                .code,
            "EXTERNAL_PROVIDER_HANDSHAKE_FAILED"
        );
        let timeout = external_provider_fixture(directory.path(), "provider-timeout");
        assert_eq!(
            inspect_external_pdf_provider(timeout.display().to_string())
                .expect_err("timeout rejected")
                .code,
            "EXTERNAL_PROVIDER_TIMEOUT"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_external_provider_configuration_rechecks_pin_and_handshake() {
        let directory = tempdir().expect("temp");
        let executable = external_provider_fixture(directory.path(), "provider-valid");
        let mut selection =
            inspect_external_pdf_provider(executable.display().to_string()).expect("inspect draft");
        let state = state();
        let db = state.db.lock().expect("db");
        assert_eq!(
            persist_external_pdf_provider(&db, &selection)
                .expect_err("consent is mandatory")
                .code,
            "EXTERNAL_PROVIDER_CONSENT_REQUIRED"
        );
        selection.consent = true;
        persist_external_pdf_provider(&db, &selection).expect("persist real draft");
        let stored: String = db
            .query_row(
                "SELECT value_json FROM settings WHERE key='external_pdf_provider'",
                [],
                |row| row.get(0),
            )
            .expect("stored");
        assert!(stored.contains("fixture") && !stored.contains("PyMuPDF"));

        let pin_changed = external_provider_fixture(directory.path(), "provider-pin-change");
        let mut pin_draft =
            inspect_external_pdf_provider(pin_changed.display().to_string()).expect("pin draft");
        pin_draft.consent = true;
        fs::OpenOptions::new()
            .append(true)
            .open(&pin_changed)
            .expect("open provider")
            .write_all(b"pinned mutation")
            .expect("mutate provider");
        assert_eq!(
            persist_external_pdf_provider(&db, &pin_draft)
                .expect_err("binary pin mutation rejected")
                .code,
            "EXTERNAL_PROVIDER_PIN_MISMATCH"
        );

        let mutable = external_provider_fixture(directory.path(), "provider-mutable");
        fs::write(directory.path().join("fixture-mode"), "1.0.0").expect("fixture version");
        let mut mutable_draft =
            inspect_external_pdf_provider(mutable.display().to_string()).expect("mutable draft");
        mutable_draft.consent = true;
        fs::write(directory.path().join("fixture-mode"), "2.0.0").expect("mutate handshake");
        assert_eq!(
            persist_external_pdf_provider(&db, &mutable_draft)
                .expect_err("handshake mutation rejected")
                .code,
            "EXTERNAL_PROVIDER_HANDSHAKE_MISMATCH"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_bundled_sidecar_e2e_uses_creation_time_job_and_publishes_docx() {
        let built_sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries/docupilot-worker-x86_64-pc-windows-msvc.exe");
        assert!(
            built_sidecar.is_file(),
            "build the pinned sidecar before native E2E"
        );
        let directory = tempdir().expect("temp");
        let installed_sidecar = directory.path().join("docupilot-worker.exe");
        fs::copy(&built_sidecar, &installed_sidecar).expect("installed sidecar fixture");
        let output = directory.path().join("salida");
        fs::create_dir(&output).expect("output");
        let original = directory.path().join("entrada ñ con espacios.txt");
        let original_bytes = "línea uno\n世界".as_bytes().to_vec();
        fs::write(&original, &original_bytes).expect("source");
        let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
            asset: analyze_one(&original).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        })
        .expect("plan");
        let destination = sealed_destination_for_plan(&plan).expect("destination");
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        copy_original_to_sandbox(&original, &sandbox.input_path()).expect("copy");
        bundled_worker_jsonl(&plan, &installed_sidecar, None).expect("sidecar execution");
        let hash = publish_staged_docx(&plan).expect("publish");
        assert_eq!(hash, sha256_path(&plan.destination).expect("output hash"));
        assert_eq!(fs::read(&original).expect("original"), original_bytes);
        validate_docx_output(&plan.destination).expect("independent DOCX validation");
        drop(sandbox);
    }

    #[cfg(windows)]
    #[test]
    fn enqueue_txt_to_docx_runs_public_background_lifecycle() {
        let directory = tempdir().expect("temp");
        let built = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries/docupilot-worker-x86_64-pc-windows-msvc.exe");
        let worker = directory.path().join("docupilot-worker.exe");
        fs::copy(built, &worker).expect("installed worker");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let input = directory.path().join("queued.txt");
        fs::write(&input, "queued ñ").expect("input");
        let source_bytes = fs::read(&input).expect("source bytes");
        let request = TxtToDocxRequest {
            asset: analyze_one(&input).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        };
        let state = state();
        let queued = enqueue_txt_to_docx(request, worker, &state).expect("enqueue");
        assert!(matches!(
            queued.state,
            JobStatus::Queued | JobStatus::Preparing | JobStatus::Running
        ));
        let deadline = Instant::now() + Duration::from_secs(40);
        let terminal = loop {
            let db = state.db.lock().expect("db");
            let current = get_job_from_db(&db, &queued.id).expect("job");
            drop(db);
            if matches!(
                current.state,
                JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
            ) {
                break current;
            }
            assert!(Instant::now() < deadline, "background job timed out");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(terminal.state, JobStatus::Completed);
        while {
            let db = state.db.lock().expect("db");
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&queued.id],
                |row| row.get::<_, String>(0),
            )
            .expect("cleanup")
                == "pending"
        } {
            assert!(Instant::now() < deadline, "cleanup timed out");
            thread::sleep(Duration::from_millis(20));
        }
        let db = state.db.lock().expect("db");
        let events: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM job_events WHERE job_id=?1",
                [&queued.id],
                |row| row.get(0),
            )
            .expect("events");
        let journal: String = db
            .query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [&queued.id],
                |row| row.get(0),
            )
            .expect("journal");
        assert!(events >= 4);
        assert_eq!(journal, "published");
        let output_row: (String, String) = db
            .query_row(
                "SELECT file_name,hash FROM job_outputs WHERE job_id=?1",
                [&queued.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("single output");
        assert_eq!(output_row.0, "queued.docx");
        let published = output.join(&output_row.0);
        assert_eq!(
            sha256_path(&published).expect("published hash"),
            output_row.1
        );
        validate_docx_output(&published).expect("published native docx");
        assert_eq!(fs::read(&input).expect("source unchanged"), source_bytes);
        #[cfg(any())]
        assert_eq!(
            fs::read(&input).expect("source unchanged"),
            "queued Ã±".as_bytes()
        );
        let cleanup: String = db
            .query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&queued.id],
                |row| row.get(0),
            )
            .expect("v2 cleanup");
        assert_eq!(cleanup, "complete");
        assert!(!output
            .join(format!(".docupilot-staging-{}", queued.id))
            .exists());
    }

    #[cfg(windows)]
    #[test]
    fn enqueue_post_commit_seam_one_uses_live_resolver_and_rolls_back() {
        let _serial = TEST_POST_COMMIT_FAILURE_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let directory = tempdir().expect("temp");
        let worker = directory.path().join("docupilot-worker.exe");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("binaries/docupilot-worker-x86_64-pc-windows-msvc.exe"),
            &worker,
        )
        .expect("worker");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let input = directory.path().join("seam-live.txt");
        fs::write(&input, "seam live").expect("input");
        let original = fs::read(&input).expect("original");
        let state = state();
        let _seam = PostCommitSeamGuard::set(1, &input);
        let queued = enqueue_txt_to_docx(
            TxtToDocxRequest {
                asset: analyze_one(&input).expect("asset"),
                output_directory: output.display().to_string(),
                collision: CollisionPolicy::Fail,
                options: TxtToDocxOptions {
                    preserve_blank_lines: true,
                    line_break_mode: TxtLineBreakMode::Paragraph,
                },
            },
            worker,
            &state,
        )
        .expect("enqueue");
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let db = state.db.lock().expect("db");
            let current = get_job_from_db(&db, &queued.id).expect("job");
            drop(db);
            if matches!(
                current.state,
                JobStatus::Failed | JobStatus::Completed | JobStatus::Cancelled
            ) {
                assert_eq!(current.state, JobStatus::Failed);
                break;
            }
            assert!(Instant::now() < deadline, "background seam timed out");
            thread::sleep(Duration::from_millis(20));
        }
        while {
            let db = state.db.lock().expect("db");
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&queued.id],
                |row| row.get::<_, String>(0),
            )
            .expect("cleanup")
                == "pending"
        } {
            assert!(Instant::now() < deadline, "cleanup timed out");
            thread::sleep(Duration::from_millis(20));
        }
        let db = state.db.lock().expect("db");
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [&queued.id],
                |row| row.get::<_, String>(0)
            )
            .expect("journal"),
            "rolled_back"
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM job_outputs WHERE job_id=?1",
                [&queued.id],
                |row| row.get::<_, i64>(0)
            )
            .expect("outputs"),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM job_events WHERE job_id=?1 AND code='CONVERSION_PUBLISHED'",
                [&queued.id],
                |row| row.get::<_, i64>(0)
            )
            .expect("events"),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&queued.id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "complete"
        );
        assert!(!output
            .join(format!(".docupilot-staging-{}", queued.id))
            .exists());
        assert_eq!(fs::read(&input).expect("source"), original);
    }

    #[cfg(windows)]
    #[test]
    fn windows_txt_v2_replace_e2e_publishes_backup_and_cleans_exact_sandbox() {
        let directory = tempdir().expect("temp");
        let built = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries/docupilot-worker-x86_64-pc-windows-msvc.exe");
        let worker = directory.path().join("docupilot-worker.exe");
        fs::copy(built, &worker).expect("worker");
        let output = directory.path().join("out");
        fs::create_dir(&output).expect("out");
        let state = state();
        // Both source stems are deliberately `replace` so they target replace.docx.
        let first_source = directory.path().join("replace.txt");
        fs::write(&first_source, "first").expect("first");
        let first_request = TxtToDocxRequest {
            asset: analyze_one(&first_source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::Fail,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        };
        let first =
            enqueue_txt_to_docx(first_request, worker.clone(), &state).expect("first enqueue");
        let wait = |id: &str| {
            let deadline = Instant::now() + Duration::from_secs(40);
            loop {
                let db = state.db.lock().expect("db");
                let current = get_job_from_db(&db, id).expect("job");
                drop(db);
                if matches!(
                    current.state,
                    JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                ) {
                    assert_eq!(current.state, JobStatus::Completed);
                    break;
                }
                assert!(Instant::now() < deadline, "timeout");
                thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&first.id);
        let published = output.join("replace.docx");
        let before = fs::read(&published).expect("first output");
        let before_hash = sha256_path(&published).expect("first hash");
        let second_source = directory.path().join("replace.txt");
        fs::write(&second_source, "second different").expect("second");
        let second_bytes = fs::read(&second_source).expect("second bytes");
        let second_request = TxtToDocxRequest {
            asset: analyze_one(&second_source).expect("asset"),
            output_directory: output.display().to_string(),
            collision: CollisionPolicy::ReplaceWithConfirmedBackup,
            options: TxtToDocxOptions {
                preserve_blank_lines: true,
                line_break_mode: TxtLineBreakMode::Paragraph,
            },
        };
        let second = enqueue_txt_to_docx(second_request, worker, &state).expect("second enqueue");
        wait(&second.id);
        assert_eq!(
            fs::read(&second_source).expect("source unchanged"),
            second_bytes
        );
        let after_hash = sha256_path(&published).expect("after hash");
        assert_ne!(after_hash, before_hash);
        assert_ne!(fs::read(&published).expect("after bytes"), before);
        validate_docx_output(&published).expect("native output");
        let db = state.db.lock().expect("db");
        for id in [&first.id, &second.id] {
            assert_eq!(
                db.query_row(
                    "SELECT COUNT(*) FROM job_outputs WHERE job_id=?1",
                    [id],
                    |row| row.get::<_, i64>(0)
                )
                .expect("output count"),
                1
            );
            assert_eq!(
                db.query_row(
                    "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                    [id],
                    |row| row.get::<_, String>(0)
                )
                .expect("cleanup"),
                "complete"
            );
            assert!(!output.join(format!(".docupilot-staging-{id}")).exists());
        }
    }

    #[cfg(windows)]
    #[test]
    #[allow(clippy::zombie_processes)]
    fn windows_cancelled_worker_waits_for_job_tree_before_persisting_cancelled() {
        const MODE: &str = "DOCUPILOT_TEST_SLOW_WORKER_MODE";
        match std::env::var(MODE).as_deref() {
            Ok("descendant") => thread::sleep(Duration::from_secs(15)),
            Ok("parent") => {
                let executable = std::env::current_exe().expect("fixture executable");
                let descendant = Command::new(executable)
                    .args([
                        "--exact",
                        "tests::windows_cancelled_worker_waits_for_job_tree_before_persisting_cancelled",
                        "--nocapture",
                    ])
                    .env(MODE, "descendant")
                    .spawn()
                    .expect("fixture descendant");
                fs::write("descendant.pid", descendant.id().to_string()).expect("pid");
                fs::write("worker.ready", b"ready").expect("ready");
                thread::sleep(Duration::from_secs(15));
            }
            _ => {
                let directory = tempdir().expect("temp");
                let output = directory.path().join("out");
                fs::create_dir(&output).expect("output");
                let original = directory.path().join("slow.txt");
                fs::write(&original, "slow worker").expect("source");
                let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
                    asset: analyze_one(&original).expect("asset"),
                    output_directory: output.display().to_string(),
                    collision: CollisionPolicy::Fail,
                    options: TxtToDocxOptions {
                        preserve_blank_lines: true,
                        line_break_mode: TxtLineBreakMode::Paragraph,
                    },
                })
                .expect("plan");
                let destination = sealed_destination_for_plan(&plan).expect("destination");
                let sandbox = SealedSandbox::create(
                    &destination,
                    Uuid::parse_str(&plan.job_id).expect("uuid"),
                )
                .expect("sandbox");
                copy_original_to_sandbox(&original, &sandbox.input_path()).expect("copy");
                drop(sandbox);
                let fixture_dir = directory.path().join("fixture");
                fs::create_dir(&fixture_dir).expect("fixture dir");
                let fixture = fixture_dir.join("docupilot-worker.exe");
                fs::copy(std::env::current_exe().expect("current exe"), &fixture)
                    .expect("copy fixture");
                let state = state();
                {
                    let db = state.db.lock().expect("db");
                    record_conversion_start(&db, &plan).expect("start");
                }
                let runtime = Arc::new(ActiveRuntime::new());
                let release = Arc::new((Mutex::new(false), Condvar::new()));
                let worker_plan = plan.clone();
                let worker_runtime = Arc::clone(&runtime);
                let worker_release = Arc::clone(&release);
                let worker_db = Arc::clone(&state.db);
                std::env::set_var(MODE, "parent");
                let worker = thread::spawn(move || {
                    let result = bundled_worker_jsonl_with_args(
                        &worker_plan, &fixture, Some(&worker_runtime),
                        &["--exact", "tests::windows_cancelled_worker_waits_for_job_tree_before_persisting_cancelled", "--nocapture"],
                    );
                    assert_eq!(result.expect_err("cancelled").code, "CANCELLED");
                    fs::write(worker_plan.sandbox.join("tree.empty"), b"verified")
                        .expect("tree marker");
                    let (lock, cv) = &*worker_release;
                    let release = lock.lock().expect("release");
                    let _release = cv
                        .wait_while(release, |value| !*value)
                        .expect("release wait");
                    let db = worker_db.lock().expect("db");
                    record_conversion_cancelled(&db, &worker_plan).expect("cancel terminal");
                    worker_runtime.finish();
                });
                let ready = plan.sandbox.join("worker.ready");
                let deadline = Instant::now() + Duration::from_secs(5);
                while !ready.is_file() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                assert!(ready.is_file(), "fixture must enter running state");
                let descendant_pid: u32 = fs::read_to_string(plan.sandbox.join("descendant.pid"))
                    .expect("pid")
                    .trim()
                    .parse()
                    .expect("numeric pid");
                runtime.request_cancel();
                let empty_marker = plan.sandbox.join("tree.empty");
                while !empty_marker.is_file() && Instant::now() < deadline + Duration::from_secs(5)
                {
                    thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    empty_marker.is_file(),
                    "runner must verify ActiveProcesses == 0"
                );
                let db = state.db.lock().expect("db");
                assert!(matches!(
                    get_job_from_db(&db, &plan.job_id).expect("job").state,
                    JobStatus::Queued | JobStatus::Preparing | JobStatus::Running
                ));
                drop(db);
                let process_check = Command::new("powershell")
                    .args(["-NoProfile", "-Command", &format!("if (Get-Process -Id {descendant_pid} -ErrorAction SilentlyContinue) {{ exit 1 }}")])
                    .status().expect("process query");
                assert!(
                    process_check.success(),
                    "descendant must be dead before terminal state"
                );
                let (lock, cv) = &*release;
                *lock.lock().expect("release") = true;
                cv.notify_all();
                worker.join().expect("worker thread");
                std::env::remove_var(MODE);
                let db = state.db.lock().expect("db");
                assert_eq!(
                    get_job_from_db(&db, &plan.job_id).expect("job").state,
                    JobStatus::Cancelled
                );
            }
        }
    }

    #[test]
    fn cancel_before_launch_is_observed_without_a_job_handle() {
        let runtime = ActiveRuntime::new();
        runtime.request_cancel();
        assert!(runtime.is_cancelled());
        runtime.finish();
        assert!(runtime.wait_done(Duration::from_millis(1)));
    }

    #[test]
    fn cancel_after_complete_is_idempotent() {
        let state = state();
        let db = state.db.lock().expect("db");
        db.execute("INSERT INTO jobs (id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available) VALUES ('complete','txt-to-docx','completed',1.0,?1,?1,NULL,NULL,0)", [now()]).expect("job");
        let job = cancel_without_runtime(&db, "complete").expect("idempotent cancel");
        assert_eq!(job.state, JobStatus::Completed);
    }

    #[test]
    #[cfg(windows)]
    fn legacy_completed_output_requires_strict_artifact_proof() {
        let state = state();
        let db = state.db.lock().expect("db");
        let directory = tempdir().expect("output directory");
        let destination = directory.path().join("submitted.docx");
        insert_job(
            &db,
            "completed-output",
            JobStatus::Completed,
            false,
            Some(1.0),
            None,
        );
        db.execute(
            "INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'published','input','hash','submitted.docx',?2,?2)",
            params!["completed-output", now()],
        )
        .expect("journal");
        db.execute(
            "INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,NULL,NULL,?4)",
            params!["completed-output", directory.path().join("stage.docx").display().to_string(), destination.display().to_string(), now()],
        )
        .expect("recovery");

        assert_eq!(
            resolve_job_output_directory(&db, "completed-output")
                .expect_err("legacy row lacks artifact proof")
                .code,
            "JOB_OUTPUT_UNAVAILABLE"
        );
    }

    #[test]
    #[cfg(windows)]
    fn rejects_missing_non_completed_and_unavailable_job_output_directories() {
        let state = state();
        let db = state.db.lock().expect("db");
        let missing = resolve_job_output_directory(&db, "missing").expect_err("missing job");
        assert_eq!(missing.code, "JOB_NOT_FOUND");

        insert_job(&db, "running-output", JobStatus::Running, false, None, None);
        let running = resolve_job_output_directory(&db, "running-output").expect_err("running job");
        assert_eq!(running.code, "JOB_OUTPUT_NOT_COMPLETED");
        assert_eq!(running.message_key, "error.jobTransition");

        insert_job(
            &db,
            "without-recovery",
            JobStatus::Completed,
            false,
            Some(1.0),
            None,
        );
        let no_recovery =
            resolve_job_output_directory(&db, "without-recovery").expect_err("missing recovery");
        assert_eq!(no_recovery.code, "JOB_OUTPUT_UNAVAILABLE");

        let vanished = {
            let directory = tempdir().expect("vanished output directory");
            directory.path().join("missing.docx")
        };
        insert_job(
            &db,
            "unavailable-output",
            JobStatus::Completed,
            false,
            Some(1.0),
            None,
        );
        db.execute(
            "INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'published','input','hash','missing.docx',?2,?2)",
            params!["unavailable-output", now()],
        )
        .expect("journal");
        db.execute(
            "INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,NULL,NULL,?4)",
            params!["unavailable-output", "staging", vanished.display().to_string(), now()],
        )
        .expect("recovery");
        let unavailable = resolve_job_output_directory(&db, "unavailable-output")
            .expect_err("unavailable directory");
        assert_eq!(unavailable.code, "JOB_OUTPUT_UNAVAILABLE");
        assert_eq!(unavailable.message_key, "home.outputUnavailable");
    }

    #[test]
    #[cfg(windows)]
    fn recovery_staged_validated_and_after_move_are_idempotent() {
        let state = state();
        let db = state.db.lock().expect("db");
        let directory = tempdir().expect("temp");
        for phase in ["staged", "validated"] {
            let id = format!("recover-{phase}");
            insert_job(&db, &id, JobStatus::Running, false, None, None);
            let staging = directory.path().join(format!("{phase}.docx"));
            fs::write(&staging, b"staging").expect("stage");
            let destination = directory.path().join(format!("{phase}-out.docx"));
            db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,?2,'input','hash','out.docx',?3,?3)", params![id, phase, now()]).expect("journal");
            db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,NULL,NULL,?4)", params![id, staging.display().to_string(), destination.display().to_string(), now()]).expect("recovery");
            recover_conversion_journals(&db).expect("recover");
            assert!(staging.exists(), "legacy coordinates must be preserved");
            let journal: String = db
                .query_row(
                    "SELECT state FROM conversion_journal WHERE job_id=?1",
                    [&id],
                    |row| row.get(0),
                )
                .expect("journal state");
            assert_eq!(journal, "failed");
        }
        let id = "recover-after-move";
        insert_job(&db, id, JobStatus::Running, false, None, None);
        let destination = directory.path().join("published.docx");
        fs::write(&destination, b"published").expect("destination");
        let hash = sha256_path(&destination).expect("hash");
        db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'publishing','input',?2,'out.docx',?3,?3)", params![id, hash, now()]).expect("journal");
        db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,NULL,NULL,?4)", params![id, directory.path().join("gone.docx").display().to_string(), destination.display().to_string(), now()]).expect("recovery");
        recover_conversion_journals(&db).expect("recover after move");
        assert_eq!(
            get_job_from_db(&db, id).expect("job").state,
            JobStatus::Failed
        );
        let journal: String = db
            .query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [id],
                |row| row.get(0),
            )
            .expect("journal");
        assert_eq!(journal, "failed");
    }

    #[test]
    fn cancel_wins_before_commit_never_publishes() {
        let directory = tempdir().expect("temp");
        let destination = directory.path().join("never.docx");
        let runtime = ActiveRuntime::new();
        runtime.request_cancel();
        assert!(!runtime.begin_commit());
        assert!(!destination.exists());
    }

    #[test]
    fn commit_wins_cancel_returns_completed() {
        let state = state();
        let db = state.db.lock().expect("db");
        db.execute("INSERT INTO jobs (id,kind,state,progress,created_at,updated_at,error_code,error_message_key,rollback_available) VALUES ('commit-win','txt-to-docx','completed',1.0,?1,?1,NULL,NULL,0)", [now()]).expect("job");
        let runtime = ActiveRuntime::new();
        assert!(runtime.begin_commit());
        runtime.request_cancel();
        assert!(!runtime.is_cancelled());
        assert_eq!(
            cancel_without_runtime(&db, "commit-win")
                .expect("terminal")
                .state,
            JobStatus::Completed
        );
    }

    #[test]
    #[cfg(windows)]
    fn recovery_overwrite_backup_restores_before_move_and_ambiguous_preserves_files() {
        let state = state();
        let db = state.db.lock().expect("db");
        let directory = tempdir().expect("temp");
        let destination = directory.path().join("out.docx");
        let backup = directory.path().join("backup.docx");
        fs::write(&destination, b"corrupt").expect("destination");
        fs::write(&backup, b"previous").expect("backup");
        let id = "recover-backup";
        insert_job(&db, id, JobStatus::Running, false, None, None);
        db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'publishing','in','expected','out.docx',?2,?2)", params![id, now()]).expect("journal");
        db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,?4,?5,?6)", params![id, directory.path().join("missing.docx").display().to_string(), destination.display().to_string(), backup.display().to_string(), sha256_path(&backup).expect("hash"), now()]).expect("recovery");
        recover_conversion_journals(&db).expect("recover");
        assert_eq!(fs::read(&destination).expect("preserved"), b"corrupt");
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [id],
                |row| row.get::<_, String>(0)
            )
            .expect("journal"),
            "failed"
        );

        let failed_id = "recover-backup-invalid";
        let failed_destination = directory.path().join("failed-out.docx");
        fs::write(&failed_destination, b"current").expect("current");
        let failed_backup = directory.path().join("failed-backup.docx");
        fs::write(&failed_backup, b"previous").expect("backup");
        insert_job(&db, failed_id, JobStatus::Running, false, None, None);
        db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'publishing','in','expected','out.docx',?2,?2)", params![failed_id, now()]).expect("journal");
        db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,?4,?5,?6)", params![failed_id, directory.path().join("failed-stage.docx").display().to_string(), failed_destination.display().to_string(), failed_backup.display().to_string(), "0".repeat(64), now()]).expect("recovery");
        recover_conversion_journals(&db).expect("recover failed backup");
        assert_eq!(
            fs::read(&failed_destination).expect("preserved destination"),
            b"current"
        );
        assert_eq!(
            fs::read(&failed_backup).expect("preserved backup"),
            b"previous"
        );
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [failed_id],
                |row| row.get::<_, String>(0)
            )
            .expect("failed journal"),
            "failed"
        );

        let missing_id = "recover-backup-missing";
        let missing_destination = directory.path().join("missing-out.docx");
        fs::write(&missing_destination, b"current").expect("current");
        let missing_backup = directory.path().join("missing-backup.docx");
        insert_job(&db, missing_id, JobStatus::Running, false, None, None);
        db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'publishing','in','expected','out.docx',?2,?2)", params![missing_id, now()]).expect("journal");
        db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,?4,?5,?6)", params![missing_id, directory.path().join("missing-stage.docx").display().to_string(), missing_destination.display().to_string(), missing_backup.display().to_string(), "a".repeat(64), now()]).expect("recovery");
        recover_conversion_journals(&db).expect("recover missing backup");
        assert_eq!(
            fs::read(&missing_destination).expect("preserved destination"),
            b"current"
        );
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [missing_id],
                |row| row.get::<_, String>(0)
            )
            .expect("missing journal"),
            "failed"
        );
    }

    #[test]
    #[cfg(windows)]
    fn recovery_requires_durable_backup_copy_before_rollback() {
        let state = state();
        let db = state.db.lock().expect("db");
        let directory = tempdir().expect("temp");
        let destination = directory.path().join("out.docx");
        let backup = directory.path().join("backup.docx");
        fs::write(&destination, b"current").expect("destination");
        fs::write(&backup, b"previous").expect("backup");
        let id = "recover-backup-sync-failure";
        insert_job(&db, id, JobStatus::Running, false, None, None);
        db.execute("INSERT INTO conversion_journal (job_id,state,input_hash,staged_hash,output_name,created_at,updated_at) VALUES (?1,'publishing','in','expected','out.docx',?2,?2)", params![id, now()]).expect("journal");
        db.execute("INSERT INTO conversion_recovery (job_id,staging_path,destination_path,backup_path,backup_hash,updated_at) VALUES (?1,?2,?3,?4,?5,?6)", params![id, directory.path().join("staging.docx").display().to_string(), destination.display().to_string(), backup.display().to_string(), sha256_path(&backup).expect("hash"), now()]).expect("recovery");
        TEST_FAIL_RECOVERY_SYNC.with(|hook| hook.set(true));
        let result = recover_conversion_journals(&db);
        TEST_FAIL_RECOVERY_SYNC.with(|hook| hook.set(false));
        result.expect("recover sync failure");
        assert_eq!(
            fs::read(&destination).expect("preserved destination"),
            b"current"
        );
        assert_eq!(fs::read(&backup).expect("preserved backup"), b"previous");
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [id],
                |row| row.get::<_, String>(0)
            )
            .expect("journal"),
            "failed"
        );
        assert_eq!(
            db.query_row("SELECT error_code FROM jobs WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .expect("job error"),
            "RECOVERY_NEEDS_ATTENTION"
        );
    }

    #[cfg(windows)]
    #[test]
    fn startup_v2_retained_artifacts_drop_before_complete_and_restore_cleanup() {
        fn new_plan(
            directory: &Path,
            stem: &str,
        ) -> (SealedTxtToDocxPlan, SealedDestination, PathBuf) {
            let source = directory.join(format!("{stem}.txt"));
            fs::write(&source, "startup retained proof").expect("source");
            let plan = sealed_txt_to_docx_plan(&TxtToDocxRequest {
                asset: analyze_one(&source).expect("asset"),
                output_directory: directory.display().to_string(),
                collision: CollisionPolicy::Fail,
                options: TxtToDocxOptions {
                    preserve_blank_lines: true,
                    line_break_mode: TxtLineBreakMode::Paragraph,
                },
            })
            .expect("plan");
            let destination = sealed_destination_for_plan(&plan).expect("destination");
            (plan, destination, source)
        }

        let state = state();
        let db = state.db.lock().expect("db");
        let directory = tempdir().expect("temp");

        // A retained destination proof must be released before cleanup deletes
        // the sandbox after the durable CompletePublished transaction.
        let (plan, destination, source) = new_plan(directory.path(), "startup-complete");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        copy_original_to_sandbox(&source, &sandbox.input_path()).expect("copy");
        write_minimal_docx(&sandbox.staged_path(OutputContractId::Docx));
        record_conversion_validated(
            &db,
            &plan,
            &validate_docx_output(&plan.staged_output).expect("hash"),
        )
        .expect("validated");
        fs::copy(
            sandbox.staged_path(OutputContractId::Docx),
            destination.final_path(),
        )
        .expect("published file");
        record_conversion_publishing(&db, &plan, PublishMode::Create, None).expect("publishing");
        let staged_hash = sha256_path(&destination.final_path()).expect("hash");
        drop(sandbox);
        recover_conversion_journals(&db).expect("startup complete");
        assert_eq!(
            get_job_from_db(&db, &plan.job_id).expect("job").state,
            JobStatus::Completed
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM job_outputs WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, i64>(0)
            )
            .expect("outputs"),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM job_events WHERE job_id=?1 AND code='CONVERSION_PUBLISHED'",
                [&plan.job_id],
                |row| row.get::<_, i64>(0)
            )
            .expect("events"),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT hash FROM job_outputs WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("output hash"),
            staged_hash
        );
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "complete"
        );
        assert!(!destination
            .staging_directory(Uuid::parse_str(&plan.job_id).expect("uuid"))
            .exists());

        // Restore uses a retained backup proof; its no-delete handle must be
        // gone before cleanup removes the backup and exact sandbox.
        let (plan, destination, source) = new_plan(directory.path(), "startup-restore");
        record_conversion_start_v2(&db, &plan, &destination).expect("intent");
        let sandbox =
            SealedSandbox::create(&destination, Uuid::parse_str(&plan.job_id).expect("uuid"))
                .expect("sandbox");
        copy_original_to_sandbox(&source, &sandbox.input_path()).expect("copy");
        write_minimal_docx(&sandbox.staged_path(OutputContractId::Docx));
        record_conversion_validated(
            &db,
            &plan,
            &validate_docx_output(&plan.staged_output).expect("hash"),
        )
        .expect("validated");
        fs::remove_file(sandbox.staged_path(OutputContractId::Docx)).expect("remove staged");
        write_minimal_docx(&sandbox.backup_path(OutputContractId::Docx));
        let expected =
            sha256_path(&sandbox.backup_path(OutputContractId::Docx)).expect("backup hash");
        record_conversion_publishing(&db, &plan, PublishMode::Replace, Some(&expected))
            .expect("publishing");
        drop(sandbox);
        recover_conversion_journals(&db).expect("startup restore");
        assert_eq!(
            get_job_from_db(&db, &plan.job_id).expect("job").state,
            JobStatus::Failed
        );
        assert_eq!(
            sha256_path(&destination.final_path()).expect("restored hash"),
            expected
        );
        assert_eq!(
            db.query_row(
                "SELECT state FROM conversion_journal WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("journal"),
            "rolled_back"
        );
        assert_eq!(
            db.query_row(
                "SELECT cleanup_state FROM conversion_recovery_v2 WHERE job_id=?1",
                [&plan.job_id],
                |row| row.get::<_, String>(0)
            )
            .expect("cleanup"),
            "complete"
        );
        assert!(!destination
            .staging_directory(Uuid::parse_str(&plan.job_id).expect("uuid"))
            .exists());
        assert!(!directory
            .path()
            .join("previous-output-backup.docx")
            .exists());
    }
}
