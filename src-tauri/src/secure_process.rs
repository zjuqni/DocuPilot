//! Closed, media-neutral Windows process execution. No shell-shaped API exists.

use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

pub const MAX_CAPTURE_BYTES: usize = 256 * 1024;
pub const MAX_TOTAL_DRAIN_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedArg(String);
impl ClosedArg {
    pub fn new(value: impl Into<String>) -> Result<Self, SecureProcessError> {
        let value = value.into();
        if value.contains('\0') || value.len() > 32_767 {
            return Err(SecureProcessError::InvalidRequest);
        }
        Ok(Self(value))
    }
    fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub struct PrivateDirectory {
    path: PathBuf,
    /// A deny-write/delete directory handle retained from validation through
    /// CreateProcessW. This makes the private CWD an identity, not a pathname.
    #[cfg(windows)]
    retained: std::fs::File,
    #[cfg(windows)]
    identity: DirectoryIdentity,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirectoryIdentity {
    volume_serial: u64,
    file_id: [u8; 16],
}

#[cfg(all(test, windows))]
thread_local! {
    static PRIVATE_DIRECTORY_DRIFT_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(test, windows))]
fn force_private_directory_drift_once() {
    PRIVATE_DIRECTORY_DRIFT_ONCE.with(|drift| drift.set(true));
}
impl PrivateDirectory {
    /// The caller owns this freshly-created sandbox. The executor verifies it is
    /// canonical, regular and non-reparse before making it a child CWD/TEMP.
    pub fn validate(path: impl AsRef<Path>) -> Result<Self, SecureProcessError> {
        let declared = path.as_ref();
        if !declared.is_absolute() {
            return Err(SecureProcessError::InvalidRequest);
        }
        let canonical = declared
            .canonicalize()
            .map_err(|_| SecureProcessError::InvalidRequest)?;
        let metadata = std::fs::symlink_metadata(&canonical)
            .map_err(|_| SecureProcessError::InvalidRequest)?;
        if !metadata.is_dir() {
            return Err(SecureProcessError::InvalidRequest);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                return Err(SecureProcessError::InvalidRequest);
            }
        }
        #[cfg(windows)]
        {
            let retained = open_private_directory(&canonical)?;
            let identity = directory_identity(&retained)?;
            Ok(Self {
                path: canonical,
                retained,
                identity,
            })
        }
        #[cfg(not(windows))]
        Ok(Self { path: canonical })
    }
    fn path(&self) -> &Path {
        &self.path
    }
    fn revalidate(&self) -> Result<Option<std::fs::File>, SecureProcessError> {
        #[cfg(windows)]
        {
            #[cfg(test)]
            if PRIVATE_DIRECTORY_DRIFT_ONCE.with(|drift| drift.replace(false)) {
                return Err(SecureProcessError::InvalidRequest);
            }
            // Open the *current pathname* separately. The retained validation
            // handle cannot prove what that pathname resolves to after an
            // ancestor replacement; both handles stay alive through launch.
            let current_handle = open_private_directory(&self.path)?;
            let current = self
                .path
                .canonicalize()
                .map_err(|_| SecureProcessError::InvalidRequest)?;
            if current != self.path {
                return Err(SecureProcessError::InvalidRequest);
            }
            let metadata = std::fs::symlink_metadata(&current)
                .map_err(|_| SecureProcessError::InvalidRequest)?;
            use std::os::windows::fs::MetadataExt;
            if !metadata.is_dir()
                || metadata.file_attributes()
                    & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                    != 0
                || directory_identity(&self.retained)? != self.identity
                || directory_identity(&current_handle)? != self.identity
            {
                return Err(SecureProcessError::InvalidRequest);
            }
            Ok(Some(current_handle))
        }
        #[cfg(not(windows))]
        Ok(None)
    }
}

#[cfg(windows)]
fn open_private_directory(path: &Path) -> Result<std::fs::File, SecureProcessError> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{
            SetHandleInformation, GENERIC_READ, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        },
    };
    let mut wide = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let handle = unsafe {
        CreateFileW(
            wide.as_mut_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(SecureProcessError::InvalidRequest);
    }
    // Keep this parent-only identity handle out of the exact child allowlist.
    unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

#[cfg(windows)]
fn directory_identity(file: &std::fs::File) -> Result<DirectoryIdentity, SecureProcessError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
    };
    let mut info: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileIdInfo,
            &mut info as *mut _ as *mut _,
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(SecureProcessError::InvalidRequest);
    }
    Ok(DirectoryIdentity {
        volume_serial: info.VolumeSerialNumber,
        file_id: info.FileId.Identifier,
    })
}

#[derive(Debug, Clone)]
pub enum StdinPolicy {
    Null,
    ReadOnlyFile(PathBuf),
}
#[derive(Debug, Clone)]
pub enum OutputPolicy {
    #[allow(dead_code)] // reserved for sealed FFmpeg G/A/V execution in B.
    Null,
    Capture {
        limit: usize,
    },
    CreateNewFile(PathBuf),
}
#[derive(Debug, Clone)]
pub struct PipePolicy {
    pub stdin: StdinPolicy,
    pub stdout: OutputPolicy,
    pub stderr: OutputPolicy,
    /// A shared ceiling across every continuously-drained pipe. The child Job
    /// is killed as soon as a reader crosses it; captured bytes are separate.
    pub aggregate_read_limit: usize,
}
impl PipePolicy {
    pub fn bounded_capture(stdout_limit: usize, stderr_limit: usize) -> Self {
        Self {
            stdin: StdinPolicy::Null,
            stdout: OutputPolicy::Capture {
                limit: stdout_limit,
            },
            stderr: OutputPolicy::Capture {
                limit: stderr_limit,
            },
            aggregate_read_limit: MAX_TOTAL_DRAIN_BYTES,
        }
    }
    pub fn txt_jsonl(input: PathBuf, output: PathBuf) -> Self {
        Self {
            stdin: StdinPolicy::ReadOnlyFile(input),
            stdout: OutputPolicy::CreateNewFile(output.clone()),
            stderr: OutputPolicy::CreateNewFile(output),
            aggregate_read_limit: 0,
        }
    }
}

#[derive(Debug)]
pub struct SecureProcessRequest {
    pub application: PathBuf,
    pub arguments: Vec<ClosedArg>,
    pub private_directory: PrivateDirectory,
    pub timeout: Duration,
    pub pipes: PipePolicy,
    /// Job/process hard cap. Version/capability probes use 256 MiB; TXT keeps
    /// its frozen 1 GiB cap and future converters select their sealed caps.
    pub process_memory_limit_bytes: usize,
    /// Default media probes use one. Bundled PyInstaller TXT sidecars require
    /// their documented bootstrap child and therefore seal this at two.
    pub active_process_limit: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecureProcessOutput {
    pub exit_code: u32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecureProcessError {
    InvalidRequest,
    Unavailable,
    StartFailed,
    TimedOut,
    Cancelled,
    DiagnosticFlood,
    TreeDidNotExit,
    ReaderFailed,
}

// Two PyInstaller processes plus an external converter and its helpers.
pub const WORKSPACE_PROCESSES: u32 = 6;
fn validate_execution_limits(
    memory: usize,
    active_process_limit: u32,
) -> Result<(), SecureProcessError> {
    if memory == 0 || !matches!(active_process_limit, 1 | 2 | WORKSPACE_PROCESSES) {
        return Err(SecureProcessError::InvalidRequest);
    }
    Ok(())
}

/// Pure bounded reader used by the Windows pipe drainers and deterministic
/// tests. `total` counts all bytes read, not merely captured diagnostics.
fn drain_bounded<R: Read>(
    mut reader: R,
    capture: usize,
    total: &AtomicUsize,
    ceiling: usize,
) -> Result<Vec<u8>, SecureProcessError> {
    let mut result = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| SecureProcessError::ReaderFailed)?;
        if read == 0 {
            return Ok(result);
        }
        let prior = total.fetch_add(read, Ordering::AcqRel);
        if prior.saturating_add(read) > ceiling {
            return Err(SecureProcessError::DiagnosticFlood);
        }
        let accepted = read.min(capture.saturating_sub(result.len()));
        result.extend_from_slice(&buffer[..accepted]);
    }
}

fn choose_pipe_failure(
    stdout: &Result<Vec<u8>, SecureProcessError>,
    stderr: &Result<Vec<u8>, SecureProcessError>,
    reader_cause: bool,
    flood_cause: bool,
) -> Option<SecureProcessError> {
    if reader_cause
        || matches!(stdout, Err(SecureProcessError::ReaderFailed))
        || matches!(stderr, Err(SecureProcessError::ReaderFailed))
    {
        Some(SecureProcessError::ReaderFailed)
    } else if flood_cause
        || matches!(stdout, Err(SecureProcessError::DiagnosticFlood))
        || matches!(stderr, Err(SecureProcessError::DiagnosticFlood))
    {
        Some(SecureProcessError::DiagnosticFlood)
    } else {
        None
    }
}

pub fn quote_windows_argv_token(value: &str) -> Result<String, SecureProcessError> {
    if value.contains('\0') {
        return Err(SecureProcessError::InvalidRequest);
    }
    if value.is_empty() {
        return Ok("\"\"".into());
    }
    if !value.chars().any(|c| c.is_whitespace() || c == '\"') {
        return Ok(value.into());
    }
    let mut result = String::from("\"");
    let mut slashes = 0usize;
    for character in value.chars() {
        match character {
            '\\' => slashes += 1,
            '\"' => {
                result.push_str(&"\\".repeat(slashes.saturating_mul(2).saturating_add(1)));
                result.push('\"');
                slashes = 0;
            }
            other => {
                result.push_str(&"\\".repeat(slashes));
                result.push(other);
                slashes = 0;
            }
        }
    }
    result.push_str(&"\\".repeat(slashes.saturating_mul(2)));
    result.push('\"');
    Ok(result)
}

#[cfg(windows)]
mod platform {
    use super::*;
    #[cfg(test)]
    use std::cell::Cell;
    use std::{
        ffi::{c_void, OsStr, OsString},
        fs::File,
        mem,
        os::windows::{
            ffi::OsStrExt,
            io::{FromRawHandle, IntoRawHandle},
        },
        sync::{
            atomic::{AtomicU8, AtomicUsize, Ordering},
            Arc,
        },
        thread,
        time::Instant,
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, SetHandleInformation, GENERIC_READ, GENERIC_WRITE, HANDLE,
            HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            JobObjects::{
                CreateJobObjectW, JobObjectBasicAccountingInformation,
                JobObjectExtendedLimitInformation, QueryInformationJobObject,
                SetInformationJobObject, TerminateJobObject,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            },
            Pipes::CreatePipe,
            Threading::{
                CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess,
                GetExitCodeProcess, InitializeProcThreadAttributeList, UpdateProcThreadAttribute,
                WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT,
                EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                STARTF_USESTDHANDLES, STARTUPINFOEXW,
            },
        },
    };

    #[cfg(test)]
    thread_local! {
        static FAIL_AFTER_ATTRIBUTES_ONCE: Cell<bool> = const { Cell::new(false) };
        static FAIL_DRAIN_SPAWN_AT: Cell<u8> = const { Cell::new(0) };
        static DRAIN_SPAWN_COUNT: Cell<u8> = const { Cell::new(0) };
    }

    #[cfg(test)]
    pub(super) fn fail_after_attributes_once() {
        FAIL_AFTER_ATTRIBUTES_ONCE.with(|fail| fail.set(true));
    }
    #[cfg(test)]
    pub(super) fn fail_drain_spawn_at(slot: u8) {
        FAIL_DRAIN_SPAWN_AT.with(|fail| fail.set(slot));
        DRAIN_SPAWN_COUNT.with(|count| count.set(0));
    }
    #[cfg(test)]
    fn should_fail_drain_spawn() -> bool {
        let count = DRAIN_SPAWN_COUNT.with(|count| {
            let next = count.get().saturating_add(1);
            count.set(next);
            next
        });
        FAIL_DRAIN_SPAWN_AT.with(|fail| {
            if fail.get() == count {
                fail.set(0);
                true
            } else {
                false
            }
        })
    }

    struct Handle(HANDLE);
    pub(super) const PIPE_CAUSE_NONE: u8 = 0;
    pub(super) const PIPE_CAUSE_FLOOD: u8 = 1;
    pub(super) const PIPE_CAUSE_READER: u8 = 2;
    impl Handle {
        fn raw(&self) -> HANDLE {
            self.0
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    struct Job(Handle);
    impl Job {
        fn create(memory: usize, active_process_limit: u32) -> Result<Self, SecureProcessError> {
            unsafe {
                validate_execution_limits(memory, active_process_limit)?;
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(SecureProcessError::StartFailed);
                }
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                    | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                    | JOB_OBJECT_LIMIT_JOB_MEMORY;
                limits.BasicLimitInformation.ActiveProcessLimit = active_process_limit;
                limits.ProcessMemoryLimit = memory;
                limits.JobMemoryLimit = memory;
                if SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const c_void,
                    mem::size_of_val(&limits) as u32,
                ) == 0
                {
                    CloseHandle(handle);
                    return Err(SecureProcessError::StartFailed);
                }
                Ok(Self(Handle(handle)))
            }
        }
        fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0.raw(), 1);
            }
        }
        fn empty_within(&self, timeout: Duration) -> bool {
            let began = Instant::now();
            loop {
                let mut a: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { mem::zeroed() };
                if unsafe {
                    QueryInformationJobObject(
                        self.0.raw(),
                        JobObjectBasicAccountingInformation,
                        &mut a as *mut _ as *mut c_void,
                        mem::size_of_val(&a) as u32,
                        std::ptr::null_mut(),
                    )
                } != 0
                    && a.ActiveProcesses == 0
                {
                    return true;
                }
                if began.elapsed() >= timeout {
                    return false;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    struct Attributes {
        pointer: *mut c_void,
        initialized: bool,
        #[allow(dead_code)] // owns the backing allocation for pointer until Drop.
        storage: Vec<usize>,
    }
    impl Attributes {
        fn create(job: HANDLE, handles: &[HANDLE]) -> Result<Self, SecureProcessError> {
            unsafe {
                let mut bytes = 0usize;
                InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut bytes);
                if bytes == 0 {
                    return Err(SecureProcessError::StartFailed);
                }
                let mut storage = vec![0usize; bytes.div_ceil(mem::size_of::<usize>())];
                let pointer = storage.as_mut_ptr().cast::<c_void>();
                if InitializeProcThreadAttributeList(pointer, 2, 0, &mut bytes) == 0 {
                    return Err(SecureProcessError::StartFailed);
                }
                let result = Self {
                    pointer,
                    initialized: true,
                    storage,
                };
                if UpdateProcThreadAttribute(
                    result.pointer,
                    0,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                    &job as *const HANDLE as *mut c_void,
                    mem::size_of::<HANDLE>(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) == 0
                    || UpdateProcThreadAttribute(
                        result.pointer,
                        0,
                        PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                        handles.as_ptr() as *mut c_void,
                        mem::size_of_val(handles),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    ) == 0
                {
                    return Err(SecureProcessError::StartFailed);
                }
                Ok(result)
            }
        }
    }
    impl Drop for Attributes {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { DeleteProcThreadAttributeList(self.pointer) };
            }
        }
    }
    struct Process {
        process: Handle,
        #[allow(dead_code)] // Drop closes the creation thread handle exactly once.
        thread: Handle,
    }
    impl Process {
        fn exit_code(&self) -> u32 {
            let mut code = 1;
            unsafe {
                GetExitCodeProcess(self.process.raw(), &mut code);
            }
            code
        }
    }
    fn wide_nul(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain([0]).collect()
    }
    fn inherited(handle: HANDLE) -> Result<Handle, SecureProcessError> {
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            unsafe { CloseHandle(handle) };
            return Err(SecureProcessError::StartFailed);
        }
        Ok(Handle(handle))
    }
    fn nul(access: u32) -> Result<Handle, SecureProcessError> {
        let mut name = wide_nul(OsStr::new("NUL"));
        let raw = unsafe {
            CreateFileW(
                name.as_mut_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return Err(SecureProcessError::StartFailed);
        }
        inherited(raw)
    }
    fn pipe() -> Result<(File, Handle), SecureProcessError> {
        unsafe {
            let mut read = std::ptr::null_mut();
            let mut write = std::ptr::null_mut();
            if CreatePipe(&mut read, &mut write, std::ptr::null(), 0) == 0 {
                return Err(SecureProcessError::StartFailed);
            }
            match inherited(write) {
                Ok(write) => Ok((File::from_raw_handle(read), write)),
                Err(error) => {
                    CloseHandle(read);
                    Err(error)
                }
            }
        }
    }
    fn environment(cwd: &Path, workspace: bool) -> Result<Vec<u16>, SecureProcessError> {
        let root = std::env::var_os("SystemRoot").ok_or(SecureProcessError::Unavailable)?;
        #[allow(unused_mut, clippy::useless_vec)] // test-only fixture appends one sealed variable.
        let mut values = vec![
            format!("SystemRoot={}", root.to_string_lossy()),
            format!("WINDIR={}", root.to_string_lossy()),
            format!("TEMP={}", cwd.display()),
            format!("TMP={}", cwd.display()),
        ];
        if workspace {
            if let Some(prefix) = crate::workspace::tool_prefix() {
                values.push(format!("DOCUPILOT_TOOLS={}", prefix.display()));
            }
        }
        #[cfg(test)]
        if let Some(mode) = std::env::var_os("DOCUPILOT_TEST_SLOW_WORKER_MODE") {
            values.push(format!(
                "DOCUPILOT_TEST_SLOW_WORKER_MODE={}",
                mode.to_string_lossy()
            ));
        }
        Ok(values.join("\0").encode_utf16().chain([0, 0]).collect())
    }
    fn drain(
        reader: File,
        capture: usize,
        total: Arc<AtomicUsize>,
        cause: Arc<AtomicU8>,
        job: usize,
        ceiling: usize,
    ) -> Result<Vec<u8>, SecureProcessError> {
        match drain_bounded(reader, capture, &total, ceiling) {
            Ok(bytes) => Ok(bytes),
            Err(error) => {
                let priority = if error == SecureProcessError::DiagnosticFlood {
                    PIPE_CAUSE_FLOOD
                } else {
                    // A real pipe read failure is never reclassified as flood,
                    // even if another reader concurrently crossed its ceiling.
                    PIPE_CAUSE_READER
                };
                cause.fetch_max(priority, Ordering::AcqRel);
                unsafe { TerminateJobObject(job as HANDLE, 1) };
                Err(error)
            }
        }
    }
    enum ChildOutput {
        Null(Handle),
        Capture {
            read: File,
            write: Handle,
            limit: usize,
        },
        File(Handle),
    }
    type ReaderThread = thread::JoinHandle<Result<Vec<u8>, SecureProcessError>>;
    impl ChildOutput {
        fn handle(&self) -> HANDLE {
            match self {
                Self::Null(v) | Self::File(v) => v.raw(),
                Self::Capture { write, .. } => write.raw(),
            }
        }
        fn reader(
            self,
            total: Arc<AtomicUsize>,
            cause: Arc<AtomicU8>,
            job: HANDLE,
            ceiling: usize,
        ) -> Option<Result<ReaderThread, SecureProcessError>> {
            match self {
                Self::Capture { read, limit, .. } => Some({
                    #[cfg(test)]
                    if should_fail_drain_spawn() {
                        return Some(Err(SecureProcessError::StartFailed));
                    }
                    let job = job as usize;
                    thread::Builder::new()
                        .name("docupilot-secure-drain".into())
                        .spawn(move || drain(read, limit, total, cause, job, ceiling))
                        .map_err(|_| SecureProcessError::StartFailed)
                }),
                _ => None,
            }
        }
    }
    fn output(
        policy: &OutputPolicy,
        existing: Option<(&Path, HANDLE)>,
    ) -> Result<ChildOutput, SecureProcessError> {
        match policy {
            OutputPolicy::Null => Ok(ChildOutput::Null(nul(GENERIC_WRITE)?)),
            OutputPolicy::Capture { limit } => {
                if *limit > MAX_CAPTURE_BYTES {
                    return Err(SecureProcessError::InvalidRequest);
                }
                let (read, write) = pipe()?;
                Ok(ChildOutput::Capture {
                    read,
                    write,
                    limit: *limit,
                })
            }
            OutputPolicy::CreateNewFile(path) => {
                if let Some((same, handle)) = existing {
                    if path == same {
                        unsafe {
                            let duplicate = windows_sys::Win32::Foundation::DuplicateHandle;
                            let mut copied = std::ptr::null_mut();
                            if duplicate(
                                GetCurrentProcess(),
                                handle,
                                GetCurrentProcess(),
                                &mut copied,
                                0,
                                1,
                                2,
                            ) == 0
                            {
                                return Err(SecureProcessError::StartFailed);
                            }
                            return Ok(ChildOutput::File(Handle(copied)));
                        }
                    }
                }
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|_| SecureProcessError::StartFailed)?;
                let raw = file.into_raw_handle() as HANDLE;
                Ok(ChildOutput::File(inherited(raw)?))
            }
        }
    }
    pub(super) fn run(
        request: SecureProcessRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<SecureProcessOutput, SecureProcessError> {
        let captures = matches!(request.pipes.stdout, OutputPolicy::Capture { .. })
            || matches!(request.pipes.stderr, OutputPolicy::Capture { .. });
        if !request.application.is_absolute()
            || !request.application.is_file()
            || request.timeout.is_zero()
            || request.pipes.aggregate_read_limit > MAX_TOTAL_DRAIN_BYTES
            || (captures && request.pipes.aggregate_read_limit == 0)
        {
            return Err(SecureProcessError::InvalidRequest);
        }
        let cwd = request.private_directory.path();
        let mut command = quote_windows_argv_token(&request.application.display().to_string())?;
        for arg in &request.arguments {
            command.push(' ');
            command.push_str(&quote_windows_argv_token(arg.as_str())?);
        }
        let mut app = wide_nul(request.application.as_os_str());
        let mut command = wide_nul(&OsString::from(command));
        let mut cwd_wide = wide_nul(cwd.as_os_str());
        let workspace =
            request.arguments.len() == 1 && request.arguments[0].as_str() == "--workspace";
        if !workspace && request.active_process_limit == WORKSPACE_PROCESSES {
            return Err(SecureProcessError::InvalidRequest);
        }
        let mut env = environment(cwd, workspace)?;
        let input = match &request.pipes.stdin {
            StdinPolicy::Null => nul(GENERIC_READ)?,
            StdinPolicy::ReadOnlyFile(path) => {
                let file = File::open(path).map_err(|_| SecureProcessError::StartFailed)?;
                inherited(file.into_raw_handle() as HANDLE)?
            }
        };
        let stdout = output(&request.pipes.stdout, None)?;
        let stdout_existing = match &request.pipes.stdout {
            OutputPolicy::CreateNewFile(path) => Some((path.as_path(), stdout.handle())),
            _ => None,
        };
        let stderr = output(&request.pipes.stderr, stdout_existing)?;
        let handles = vec![input.raw(), stdout.handle(), stderr.handle()];
        let job = Job::create(
            request.process_memory_limit_bytes,
            request.active_process_limit,
        )?;
        // Validate immediately before creation-time launch setup while the
        // retained identity handle is still live and parent-only.
        let current_cwd_handle = request.private_directory.revalidate()?;
        let attrs = Attributes::create(job.0.raw(), &handles)?;
        #[cfg(test)]
        if FAIL_AFTER_ATTRIBUTES_ONCE.with(|fail| fail.replace(false)) {
            // Exercise every Drop path after pipe/job/attribute setup but before
            // CreateProcessW. This seam is compiled out of production builds.
            return Err(SecureProcessError::StartFailed);
        }
        let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
        startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = input.raw();
        startup.StartupInfo.hStdOutput = stdout.handle();
        startup.StartupInfo.hStdError = stderr.handle();
        startup.lpAttributeList = attrs.pointer;
        let mut info: PROCESS_INFORMATION = unsafe { mem::zeroed() };
        if unsafe {
            CreateProcessW(
                app.as_mut_ptr(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                env.as_mut_ptr().cast(),
                cwd_wide.as_mut_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        } == 0
        {
            return Err(SecureProcessError::StartFailed);
        }
        let process = Process {
            process: Handle(info.hProcess),
            thread: Handle(info.hThread),
        };
        drop(current_cwd_handle);
        drop(attrs);
        drop(input);
        let total = Arc::new(AtomicUsize::new(0));
        let cause = Arc::new(AtomicU8::new(PIPE_CAUSE_NONE));
        let stdout_thread = stdout.reader(
            Arc::clone(&total),
            Arc::clone(&cause),
            job.0.raw(),
            request.pipes.aggregate_read_limit,
        );
        let stderr_thread = stderr.reader(
            Arc::clone(&total),
            Arc::clone(&cause),
            job.0.raw(),
            request.pipes.aggregate_read_limit,
        );
        if stdout_thread.as_ref().is_some_and(Result::is_err)
            || stderr_thread.as_ref().is_some_and(Result::is_err)
        {
            job.terminate();
            drop(process);
            let empty = job.empty_within(Duration::from_secs(10));
            drop(job);
            let stdout_result = match stdout_thread {
                Some(Ok(handle)) => handle
                    .join()
                    .map_err(|_| SecureProcessError::ReaderFailed)
                    .and_then(|result| result),
                None => Ok(Vec::new()),
                Some(Err(error)) => Err(error),
            };
            let stderr_result = match stderr_thread {
                Some(Ok(handle)) => handle
                    .join()
                    .map_err(|_| SecureProcessError::ReaderFailed)
                    .and_then(|result| result),
                None => Ok(Vec::new()),
                Some(Err(error)) => Err(error),
            };
            if !empty {
                return Err(SecureProcessError::TreeDidNotExit);
            }
            return Err(
                choose_pipe_failure(&stdout_result, &stderr_result, false, false)
                    .unwrap_or(SecureProcessError::StartFailed),
            );
        }
        let began = Instant::now();
        let mut outcome = None;
        loop {
            match cause.load(Ordering::Acquire) {
                PIPE_CAUSE_READER => {
                    outcome = Some(SecureProcessError::ReaderFailed);
                    job.terminate();
                    break;
                }
                PIPE_CAUSE_FLOOD => {
                    outcome = Some(SecureProcessError::DiagnosticFlood);
                    job.terminate();
                    break;
                }
                _ => {}
            }
            if cancelled() {
                outcome = Some(SecureProcessError::Cancelled);
                job.terminate();
                break;
            }
            if unsafe { WaitForSingleObject(process.process.raw(), 10) } == WAIT_OBJECT_0 {
                break;
            }
            if began.elapsed() >= request.timeout {
                outcome = Some(SecureProcessError::TimedOut);
                job.terminate();
                break;
            }
        }
        let exit = process.exit_code();
        drop(process);
        let empty = job.empty_within(Duration::from_secs(10));
        drop(job);
        // Join both drainers before deciding the terminal reason. A later
        // reader error must not be hidden by whichever stream reported flood
        // first, and neither stream order affects the result.
        let stdout_result = match stdout_thread {
            Some(Ok(handle)) => handle
                .join()
                .map_err(|_| SecureProcessError::ReaderFailed)
                .and_then(|result| result),
            None => Ok(Vec::new()),
            Some(Err(error)) => Err(error),
        };
        let stderr_result = match stderr_thread {
            Some(Ok(handle)) => handle
                .join()
                .map_err(|_| SecureProcessError::ReaderFailed)
                .and_then(|result| result),
            None => Ok(Vec::new()),
            Some(Err(error)) => Err(error),
        };
        let pipe_failure = choose_pipe_failure(
            &stdout_result,
            &stderr_result,
            cause.load(Ordering::Acquire) == PIPE_CAUSE_READER,
            cause.load(Ordering::Acquire) == PIPE_CAUSE_FLOOD,
        );
        if pipe_failure == Some(SecureProcessError::ReaderFailed) {
            return Err(SecureProcessError::ReaderFailed);
        }
        if !empty {
            return Err(SecureProcessError::TreeDidNotExit);
        }
        if pipe_failure == Some(SecureProcessError::DiagnosticFlood) {
            return Err(SecureProcessError::DiagnosticFlood);
        }
        if let Some(error) = outcome {
            return Err(error);
        }
        let stdout = stdout_result?;
        let stderr = stderr_result?;
        Ok(SecureProcessOutput {
            exit_code: exit,
            stdout,
            stderr,
        })
    }
}
#[cfg(not(windows))]
mod platform {
    use super::*;
    pub(super) fn run(
        _: SecureProcessRequest,
        _: &dyn Fn() -> bool,
    ) -> Result<SecureProcessOutput, SecureProcessError> {
        Err(SecureProcessError::Unavailable)
    }
}
pub fn run(
    request: SecureProcessRequest,
    cancelled: impl Fn() -> bool,
) -> Result<SecureProcessOutput, SecureProcessError> {
    platform::run(request, &cancelled)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::sync::{Mutex, MutexGuard, OnceLock};

    #[cfg(windows)]
    fn fixture_test_lock() -> MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    struct BrokenReader;
    impl Read for BrokenReader {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("fixture read failure"))
        }
    }
    #[test]
    fn quotes_windows_arguments_without_shell_interpretation() {
        assert_eq!(
            quote_windows_argv_token("two words").expect("quote"),
            "\"two words\""
        );
        assert_eq!(
            quote_windows_argv_token("a\\\"b").expect("quote"),
            "\"a\\\\\\\"b\""
        );
        assert_eq!(
            quote_windows_argv_token("bad\0").expect_err("nul"),
            SecureProcessError::InvalidRequest
        );
    }

    #[test]
    fn bounded_capture_counts_total_and_propagates_read_errors() {
        let total = AtomicUsize::new(0);
        let captured = drain_bounded(std::io::Cursor::new(vec![b'x'; 8192]), 16, &total, 8192)
            .expect("bounded capture");
        assert_eq!(captured.len(), 16);
        assert_eq!(total.load(Ordering::Acquire), 8192);
        let total = AtomicUsize::new(0);
        assert_eq!(
            drain_bounded(std::io::Cursor::new(vec![b'x'; 8193]), 64, &total, 8192),
            Err(SecureProcessError::DiagnosticFlood)
        );
        assert_eq!(
            drain_bounded(BrokenReader, 64, &AtomicUsize::new(0), 8192),
            Err(SecureProcessError::ReaderFailed)
        );
    }

    #[cfg(windows)]
    #[test]
    fn reader_failure_cause_has_priority_over_concurrent_flood() {
        use std::sync::atomic::AtomicU8;

        let cause = AtomicU8::new(platform::PIPE_CAUSE_FLOOD);
        // This is the exact priority operation used by the live drain thread.
        cause.fetch_max(platform::PIPE_CAUSE_READER, Ordering::AcqRel);
        assert_eq!(cause.load(Ordering::Acquire), platform::PIPE_CAUSE_READER);
    }

    #[test]
    fn executor_pipe_arbitration_prefers_reader_failure_in_both_stream_orders() {
        let flood = Err(SecureProcessError::DiagnosticFlood);
        let reader = Err(SecureProcessError::ReaderFailed);
        assert_eq!(
            choose_pipe_failure(&flood, &reader, false, true),
            Some(SecureProcessError::ReaderFailed)
        );
        assert_eq!(
            choose_pipe_failure(&reader, &flood, false, true),
            Some(SecureProcessError::ReaderFailed)
        );
    }

    #[test]
    fn process_limit_policy_has_three_explicit_budgets() {
        assert!(validate_execution_limits(2_147_483_648, WORKSPACE_PROCESSES).is_ok());
        assert!(validate_execution_limits(256 * 1024 * 1024, 1).is_ok());
        assert!(validate_execution_limits(1024 * 1024 * 1024, 2).is_ok());
        assert_eq!(
            validate_execution_limits(0, 1),
            Err(SecureProcessError::InvalidRequest)
        );
        assert_eq!(
            validate_execution_limits(1, 3),
            Err(SecureProcessError::InvalidRequest)
        );
    }

    #[test]
    fn private_directory_requires_an_absolute_existing_directory() {
        let directory = tempfile::tempdir().expect("temp");
        assert!(PrivateDirectory::validate(directory.path()).is_ok());
        assert_eq!(
            PrivateDirectory::validate("relative").expect_err("relative"),
            SecureProcessError::InvalidRequest
        );
    }

    #[cfg(windows)]
    fn build_windows_fixture(directory: &Path) -> PathBuf {
        let source = directory.join("secure_fixture.rs");
        let executable = directory.join("secure_fixture.exe");
        std::fs::write(&source, r#"
use std::{env, io::{self, Write}, process::Command, thread, time::Duration};
fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
fn main() {
  let args: Vec<String> = env::args().skip(1).collect();
  let mode = args.first().map(String::as_str).unwrap_or("");
  match mode {
    "observe" => {
      println!("ARGS:{}", args.iter().map(|v| hex(v.as_bytes())).collect::<Vec<_>>().join(","));
      let mut names = env::vars_os().map(|(k,_)| k.to_string_lossy().into_owned()).collect::<Vec<_>>(); names.sort();
      println!("ENV:{}", names.join(","));
      println!("PATH:{}", env::var_os("PATH").is_some());
      println!("CWD:{}", env::current_dir().unwrap().display());
    }
    "write" => { let bytes = vec![b'x'; 17 * 1024 * 1024]; io::stdout().write_all(&bytes).unwrap(); }
    "spawn" => { let child = Command::new(env::current_exe().unwrap()).arg("sleep").spawn(); println!("CHILD:{}", child.is_ok()); }
    "sleep" => thread::sleep(Duration::from_secs(5)),
    "alloc" => { let mut bytes = vec![0u8; 64 * 1024 * 1024]; for index in (0..bytes.len()).step_by(4096) { bytes[index] = 1; } let checksum: u64 = bytes.iter().map(|value| *value as u64).sum(); std::hint::black_box(&bytes); println!("ALLOC:{checksum}"); }
    "probe" => { let raw = args.get(1).expect("raw handle").parse::<isize>().expect("numeric handle"); let mut flags = 0u32; #[link(name = "kernel32")] unsafe extern "system" { fn GetHandleInformation(handle: isize, flags: *mut u32) -> i32; } println!("SENTINEL:{}", unsafe { GetHandleInformation(raw, &mut flags) != 0 }); }
    _ => std::process::exit(2),
  }
}
"#).expect("fixture source");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let status = std::process::Command::new(rustc)
            .args([
                source.as_os_str(),
                std::ffi::OsStr::new("-O"),
                std::ffi::OsStr::new("-o"),
                executable.as_os_str(),
            ])
            .status()
            .expect("rustc starts");
        assert!(status.success(), "fixture compiles");
        executable
    }

    #[cfg(windows)]
    fn fixture_request(
        executable: PathBuf,
        directory: &Path,
        args: &[&str],
        pipes: PipePolicy,
        memory: usize,
        active: u32,
    ) -> SecureProcessRequest {
        SecureProcessRequest {
            application: executable,
            arguments: args
                .iter()
                .map(|arg| ClosedArg::new(*arg).expect("closed arg"))
                .collect(),
            private_directory: PrivateDirectory::validate(directory).expect("private dir"),
            timeout: Duration::from_secs(10),
            pipes,
            process_memory_limit_bytes: memory,
            active_process_limit: active,
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_fixture_round_trip_argv_env_and_private_cwd() {
        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        let values = [
            "observe",
            "",
            "two words",
            "a\\\"b",
            "tail slash \\",
            "\u{00f1}",
            "\u{4e2d}",
        ];
        let output = run(
            fixture_request(
                executable,
                directory.path(),
                &values,
                PipePolicy::bounded_capture(64 * 1024, 64 * 1024),
                256 * 1024 * 1024,
                1,
            ),
            || false,
        )
        .expect("fixture run");
        assert_eq!(output.exit_code, 0);
        let text = String::from_utf8(output.stdout).expect("utf8 fixture");
        let expected = values
            .iter()
            .map(|value| {
                value
                    .as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(",");
        assert!(text.contains(&format!("ARGS:{expected}")));
        assert!(text.contains("PATH:false"));
        let env = text
            .lines()
            .find_map(|line| line.strip_prefix("ENV:"))
            .expect("env")
            .split(',')
            .collect::<Vec<_>>();
        for name in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            assert!(env.contains(&name), "{name}");
        }
        assert!(
            env.iter().all(
                |name| ["SystemRoot", "WINDIR", "TEMP", "TMP"].contains(name)
                    || name.starts_with('=')
                    // A concurrent TXT cancellation fixture may opt in to its
                    // test-only child mode. This branch is cfg(test) only; the
                    // production environment builder has no such variable.
                    || *name == "DOCUPILOT_TEST_SLOW_WORKER_MODE"
            ),
            "only production whitelist/pseudo variables may be injected: {env:?}"
        );
        let cwd = text
            .lines()
            .find_map(|line| line.strip_prefix("CWD:"))
            .expect("cwd");
        assert!(cwd.eq_ignore_ascii_case(
            &directory
                .path()
                .canonicalize()
                .expect("canonical")
                .display()
                .to_string()
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_fixture_inherits_only_the_explicit_standard_handle_allowlist() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};

        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        // It is deliberately inheritable in the parent, but is not supplied in
        // PROC_THREAD_ATTRIBUTE_HANDLE_LIST. The child probes this exact raw
        // value; a successful probe would prove broad inherit-handle leakage.
        let sentinel = std::fs::File::open("NUL").expect("sentinel");
        assert_ne!(
            unsafe {
                SetHandleInformation(
                    sentinel.as_raw_handle() as _,
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                )
            },
            0
        );
        let raw = (sentinel.as_raw_handle() as isize).to_string();
        let output = run(
            fixture_request(
                executable,
                directory.path(),
                &["probe", &raw],
                PipePolicy::bounded_capture(4096, 4096),
                256 * 1024 * 1024,
                1,
            ),
            || false,
        )
        .expect("fixture run");
        assert_eq!(output.exit_code, 0);
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("SENTINEL:false"),
            "only the explicit stdin/stdout/stderr handles may be inherited"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_early_failure_after_attributes_does_not_leak_handles() {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

        fn count() -> u32 {
            let mut count = 0;
            assert_ne!(
                unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) },
                0
            );
            count
        }

        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        let before = count();
        for _ in 0..64 {
            platform::fail_after_attributes_once();
            assert_eq!(
                run(
                    fixture_request(
                        executable.clone(),
                        directory.path(),
                        &["observe"],
                        PipePolicy::bounded_capture(4096, 4096),
                        256 * 1024 * 1024,
                        1,
                    ),
                    || false,
                ),
                Err(SecureProcessError::StartFailed)
            );
        }
        let after = count();
        assert!(
            after <= before.saturating_add(4),
            "RAII failure path leaked handles: before={before}, after={after}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_partial_drain_spawn_failure_joins_the_other_reader() {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

        fn count() -> u32 {
            let mut count = 0;
            assert_ne!(
                unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) },
                0
            );
            count
        }

        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        let before = count();
        for slot in [1, 2] {
            platform::fail_drain_spawn_at(slot);
            assert_eq!(
                run(
                    fixture_request(
                        executable.clone(),
                        directory.path(),
                        &["observe"],
                        PipePolicy::bounded_capture(4096, 4096),
                        256 * 1024 * 1024,
                        1,
                    ),
                    || false,
                ),
                Err(SecureProcessError::StartFailed),
                "drainer slot {slot}"
            );
        }
        assert!(
            count() <= before.saturating_add(4),
            "partial startup leaked handles"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_private_directory_drift_before_launch_is_rejected() {
        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        force_private_directory_drift_once();
        assert_eq!(
            run(
                fixture_request(
                    executable,
                    directory.path(),
                    &["observe"],
                    PipePolicy::bounded_capture(4096, 4096),
                    256 * 1024 * 1024,
                    1,
                ),
                || false,
            ),
            Err(SecureProcessError::InvalidRequest)
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_private_directory_retained_handle_blocks_or_detects_real_substitution() {
        let _guard = fixture_test_lock();
        let root = tempfile::tempdir().expect("temp");
        let private = root.path().join("private");
        std::fs::create_dir(&private).expect("private");
        let executable = build_windows_fixture(root.path());
        let private_directory = PrivateDirectory::validate(&private).expect("validated private");
        let replacement = root.path().join("replacement");
        let moved = root.path().join("moved-private");
        std::fs::create_dir(&replacement).expect("replacement");
        let mutation = std::fs::rename(&private, &moved);
        let request = SecureProcessRequest {
            application: executable,
            arguments: vec![ClosedArg::new("observe").expect("arg")],
            private_directory,
            timeout: Duration::from_secs(5),
            pipes: PipePolicy::bounded_capture(4096, 4096),
            process_memory_limit_bytes: 256 * 1024 * 1024,
            active_process_limit: 1,
        };
        if mutation.is_ok() {
            std::fs::rename(&replacement, &private).expect("replace validated pathname");
            // The original validated pathname now resolves to a different
            // directory. Production FileId comparison must reject it before
            // CreateProcessW rather than merely observing a missing path.
            assert_eq!(
                run(request, || false),
                Err(SecureProcessError::InvalidRequest)
            );
        } else {
            // Expected Windows behavior: retained sharing denies rename/delete.
            let output = run(request, || false).expect("launch remains safe");
            assert_eq!(output.exit_code, 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_fixture_timeout_terminates_the_job_tree() {
        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        let mut request = fixture_request(
            executable,
            directory.path(),
            &["sleep"],
            PipePolicy::bounded_capture(4096, 4096),
            256 * 1024 * 1024,
            1,
        );
        request.timeout = Duration::from_millis(100);
        assert_eq!(run(request, || false), Err(SecureProcessError::TimedOut));
    }

    #[cfg(windows)]
    #[test]
    fn windows_fixture_null_flood_active_limit_and_memory_limit() {
        let _guard = fixture_test_lock();
        let directory = tempfile::tempdir().expect("temp");
        let executable = build_windows_fixture(directory.path());
        let null = run(
            fixture_request(
                executable.clone(),
                directory.path(),
                &["write"],
                PipePolicy {
                    stdin: StdinPolicy::Null,
                    stdout: OutputPolicy::Null,
                    stderr: OutputPolicy::Null,
                    aggregate_read_limit: 0,
                },
                256 * 1024 * 1024,
                1,
            ),
            || false,
        )
        .expect("null output does not block");
        assert_eq!(null.stdout, Vec::<u8>::new());
        let flood = run(
            fixture_request(
                executable.clone(),
                directory.path(),
                &["write"],
                PipePolicy::bounded_capture(MAX_CAPTURE_BYTES, MAX_CAPTURE_BYTES),
                256 * 1024 * 1024,
                1,
            ),
            || false,
        );
        assert_eq!(flood, Err(SecureProcessError::DiagnosticFlood));
        let active = run(
            fixture_request(
                executable.clone(),
                directory.path(),
                &["spawn"],
                PipePolicy::bounded_capture(4096, 4096),
                256 * 1024 * 1024,
                1,
            ),
            || false,
        )
        .expect("active fixture");
        assert!(String::from_utf8_lossy(&active.stdout).contains("CHILD:false"));
        let memory = run(
            fixture_request(
                executable,
                directory.path(),
                &["alloc"],
                PipePolicy::bounded_capture(4096, 4096),
                32 * 1024 * 1024,
                1,
            ),
            || false,
        );
        match memory {
            Err(_) => {}
            Ok(result) => {
                assert_ne!(
                    result.exit_code, 0,
                    "the capped allocator exited successfully"
                );
                assert!(
                    !String::from_utf8_lossy(&result.stdout).contains("ALLOC:"),
                    "the capped allocator reported a successful touched allocation"
                );
            }
        }
    }
}
