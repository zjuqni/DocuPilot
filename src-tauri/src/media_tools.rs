//! Closed FFmpeg/ffprobe discovery and identity proofs.
//!
//! Discovery is the only phase permitted to look at PATH. Execution clients use
//! `verify_for_use`, which accepts only a previously resolved canonical pair and
//! keeps read-only, deny-write/deny-delete file handles alive for the caller.

use crate::secure_process::{self, ClosedArg, PipePolicy, PrivateDirectory, SecureProcessRequest};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const VERSION_STDOUT: usize = 16 * 1024;
const VERSION_STDERR: usize = 16 * 1024;
const CAPABILITY_TIMEOUT: Duration = Duration::from_secs(5);
const CAPABILITY_STDOUT: usize = 64 * 1024;
const CAPABILITY_STDERR: usize = 16 * 1024;
const CAPABILITY_AGGREGATE: Duration = Duration::from_secs(120);
const MEDIA_ACTIVE_PROCESS_LIMIT: u32 = 1;
const _: () = assert!(MEDIA_ACTIVE_PROCESS_LIMIT <= 1);
const SHIM_SCAN_MAX_BYTES: u64 = 512 * 1024;

fn capability_probe_timeout(remaining: Duration) -> Option<Duration> {
    (!remaining.is_zero()).then_some(CAPABILITY_TIMEOUT.min(remaining))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaToolError {
    Unavailable,
    InvalidTool,
    InvalidPair,
    ProbeFailed,
    Drift,
    CapabilityMissing,
    TimedOut,
    DiagnosticFlood,
}

impl MediaToolError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "MEDIA_TOOLS_UNAVAILABLE",
            Self::InvalidTool | Self::InvalidPair => "MEDIA_TOOLS_INVALID",
            Self::ProbeFailed => "MEDIA_TOOLS_PROBE_FAILED",
            Self::Drift => "MEDIA_TOOL_DRIFT",
            Self::CapabilityMissing => "MEDIA_CAPABILITY_MISSING",
            Self::TimedOut => "MEDIA_TOOLS_TIMEOUT",
            Self::DiagnosticFlood => "MEDIA_DIAGNOSTIC_FLOOD",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolIdentityProof {
    pub size: u64,
    pub modified_filetime: u64,
    pub volume_serial: u64,
    pub file_id: [u8; 16],
    pub sha256: String,
    pub version_token: String,
    pub configuration_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaToolPairProof {
    pub ffmpeg: ToolIdentityProof,
    pub ffprobe: ToolIdentityProof,
    pub parent_fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct MediaToolPair {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    proof: MediaToolPairProof,
}

impl MediaToolPair {
    pub fn proof(&self) -> &MediaToolPairProof {
        &self.proof
    }
    pub fn approved_ffmpeg_path(&self) -> &Path {
        &self.ffmpeg
    }
    pub(crate) fn ffmpeg_path(&self) -> &Path {
        &self.ffmpeg
    }
    pub(crate) fn ffprobe_path(&self) -> &Path {
        &self.ffprobe
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaCapabilities {
    available: BTreeSet<String>,
}
impl MediaCapabilities {
    pub fn has(&self, kind: &str, name: &str) -> bool {
        self.available.contains(&format!("{kind}:{name}"))
    }
    pub fn route_is_available(&self, requirements: &[(&str, &str)]) -> bool {
        requirements.iter().all(|(kind, name)| self.has(kind, name))
    }
}

/// Live handles are intentionally not serializable and never enter job events.
pub struct VerifiedMediaPair {
    pub pair: MediaToolPair,
    #[cfg(windows)]
    _ffmpeg_handle: fs::File,
    #[cfg(windows)]
    _ffprobe_handle: fs::File,
}

fn expected_name(path: &Path, expected: &str) -> bool {
    path.file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|v| v.eq_ignore_ascii_case(expected))
}

fn parse_pe_x64(bytes: &[u8]) -> bool {
    if bytes.len() < 0x40 || &bytes[..2] != b"MZ" {
        return false;
    }
    let offset = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    bytes.len() >= offset.saturating_add(6)
        && &bytes[offset..offset + 4] == b"PE\0\0"
        && u16::from_le_bytes([bytes[offset + 4], bytes[offset + 5]]) == 0x8664
}

fn sha256_file(file: &mut fs::File) -> Result<String, MediaToolError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| MediaToolError::InvalidTool)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| MediaToolError::InvalidTool)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| MediaToolError::InvalidTool)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn configuration_hash(line: &str) -> String {
    format!("{:x}", Sha256::digest(line.as_bytes()))
}

fn parse_version_output(tool: &str, stdout: &[u8]) -> Result<(String, String), MediaToolError> {
    let text = std::str::from_utf8(stdout).map_err(|_| MediaToolError::ProbeFailed)?;
    let mut lines = text.lines();
    let first = lines.next().ok_or(MediaToolError::ProbeFailed)?.trim();
    let prefix = format!("{tool} version ");
    if first.len() > 512 || !first.starts_with(&prefix) {
        return Err(MediaToolError::ProbeFailed);
    }
    let version = first[prefix.len()..]
        .split_whitespace()
        .next()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 128
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        })
        .ok_or(MediaToolError::ProbeFailed)?;
    let config = lines
        .find(|line| line.trim_start().starts_with("configuration:"))
        .map(str::trim)
        .ok_or(MediaToolError::ProbeFailed)?;
    if config.len() > 8192 {
        return Err(MediaToolError::ProbeFailed);
    }
    Ok((version.into(), configuration_hash(config)))
}

fn fixed_args(values: &[&str]) -> Result<Vec<ClosedArg>, MediaToolError> {
    values
        .iter()
        .map(|v| ClosedArg::new(*v).map_err(|_| MediaToolError::InvalidTool))
        .collect()
}

fn process_error(error: secure_process::SecureProcessError) -> MediaToolError {
    match error {
        secure_process::SecureProcessError::TimedOut => MediaToolError::TimedOut,
        secure_process::SecureProcessError::DiagnosticFlood => MediaToolError::DiagnosticFlood,
        _ => MediaToolError::ProbeFailed,
    }
}

fn probe_version(path: &Path, tool: &str) -> Result<(String, String), MediaToolError> {
    let cwd = tempfile::Builder::new()
        .prefix("docupilot-media-version-")
        .tempdir()
        .map_err(|_| MediaToolError::ProbeFailed)?;
    let output = secure_process::run(
        SecureProcessRequest {
            application: path.to_path_buf(),
            arguments: fixed_args(&["-version"])?,
            private_directory: PrivateDirectory::validate(cwd.path()).map_err(process_error)?,
            timeout: VERSION_TIMEOUT,
            pipes: PipePolicy::bounded_capture(VERSION_STDOUT, VERSION_STDERR),
            process_memory_limit_bytes: 256 * 1024 * 1024,
            active_process_limit: MEDIA_ACTIVE_PROCESS_LIMIT,
        },
        || false,
    )
    .map_err(process_error)?;
    if output.exit_code != 0 {
        return Err(MediaToolError::ProbeFailed);
    }
    parse_version_output(tool, &output.stdout)
}

fn safe_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && component.len() <= 128
        && component
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn regular_non_reparse(is_regular_file: bool, is_reparse: bool) -> bool {
    is_regular_file && !is_reparse
}

/// Parses the one permitted Chocolatey shim target grammar. It consumes only
/// read-only shim bytes and returns no target unless exactly one clean relative
/// target is present.
pub fn parse_chocolatey_shim_target(bytes: &[u8], executable: &str) -> Option<String> {
    let mut candidates = BTreeSet::new();
    let mut sequences = Vec::new();
    let mut current = Vec::new();
    for byte in bytes.iter().copied().chain([0]) {
        if byte.is_ascii_graphic() || byte == b' ' {
            current.push(byte);
        } else {
            if current.len() >= 8 {
                sequences.push(String::from_utf8_lossy(&current).into_owned());
            }
            current.clear();
        }
    }
    // Chocolatey's shim format also contains a UTF-16LE target on supported
    // versions. Decode only printable, bounded ASCII runs; no arbitrary string
    // reinterpretation is used for a path.
    for chunk in bytes.chunks_exact(2) {
        if chunk[1] == 0 && (chunk[0].is_ascii_graphic() || chunk[0] == b' ') {
            current.push(chunk[0]);
        } else {
            if current.len() >= 8 {
                sequences.push(String::from_utf8_lossy(&current).into_owned());
            }
            current.clear();
        }
    }
    for sequence in sequences {
        let sequence = sequence.replace('/', "\\");
        let mut remaining = sequence.as_str();
        while let Some(offset) = remaining.find("..\\lib\\") {
            let after_prefix = &remaining[offset..];
            let token = after_prefix
                .split(|c: char| c.is_whitespace() || c == '\0' || c == '"' || c == '\'')
                .next()
                .expect("split has one value");
            let components = token.split('\\').collect::<Vec<_>>();
            if components.len() >= 5
                && components[0] == ".."
                && components[1].eq_ignore_ascii_case("lib")
                && safe_component(components[2])
                && components.len() <= 8
                && components
                    .last()
                    .is_some_and(|value| value.eq_ignore_ascii_case(executable))
                && components[3] == "tools"
                && components[4..components.len() - 1]
                    .iter()
                    .all(|component| safe_component(component))
                && !token.starts_with("\\")
                && !token.contains(':')
                && !token.contains("..\\..")
                && !token.contains("\\..\\")
            {
                candidates.insert(token.to_owned());
            }
            remaining = &after_prefix[2..];
        }
    }
    (candidates.len() == 1).then(|| candidates.into_iter().next().expect("one target"))
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        ffi::OsStr,
        os::windows::{
            ffi::OsStrExt,
            fs::MetadataExt,
            io::{AsRawHandle, FromRawHandle},
        },
    };
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FileIdInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_INFO, FILE_SHARE_READ, OPEN_EXISTING,
        },
    };

    fn is_reparse(metadata: &fs::Metadata) -> bool {
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    fn wide_nul(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain([0]).collect()
    }
    pub(super) struct LockedCandidate {
        pub canonical: PathBuf,
        pub file: fs::File,
        pub scan: Vec<u8>,
        pub size: u64,
    }
    pub(super) fn open_locked(
        path: &Path,
        expected: &str,
    ) -> Result<LockedCandidate, MediaToolError> {
        if !path.is_absolute() || !expected_name(path, expected) {
            return Err(MediaToolError::InvalidTool);
        }
        let declared = fs::symlink_metadata(path).map_err(|_| MediaToolError::Unavailable)?;
        if !regular_non_reparse(declared.file_type().is_file(), is_reparse(&declared)) {
            return Err(MediaToolError::InvalidTool);
        }
        let canonical = path
            .canonicalize()
            .map_err(|_| MediaToolError::Unavailable)?;
        if !expected_name(&canonical, expected) {
            return Err(MediaToolError::InvalidTool);
        }
        let canonical_metadata =
            fs::symlink_metadata(&canonical).map_err(|_| MediaToolError::Unavailable)?;
        if !regular_non_reparse(
            canonical_metadata.file_type().is_file(),
            is_reparse(&canonical_metadata),
        ) {
            return Err(MediaToolError::InvalidTool);
        }
        let mut raw = wide_nul(canonical.as_os_str());
        let handle = unsafe {
            CreateFileW(
                raw.as_mut_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(MediaToolError::Unavailable);
        }
        let mut file = unsafe { fs::File::from_raw_handle(handle) };
        let size = file
            .metadata()
            .map_err(|_| MediaToolError::InvalidTool)?
            .file_size();
        let scan_len = usize::try_from(size.min(SHIM_SCAN_MAX_BYTES))
            .map_err(|_| MediaToolError::InvalidTool)?;
        let mut scan = vec![0u8; scan_len];
        file.read_exact(&mut scan)
            .map_err(|_| MediaToolError::InvalidTool)?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| MediaToolError::InvalidTool)?;
        Ok(LockedCandidate {
            canonical,
            file,
            scan,
            size,
        })
    }
    pub(super) fn proof(
        file: &mut fs::File,
        version: (String, String),
    ) -> Result<ToolIdentityProof, MediaToolError> {
        let metadata = file.metadata().map_err(|_| MediaToolError::InvalidTool)?;
        let mut identity: FILE_ID_INFO = unsafe { std::mem::zeroed() };
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileIdInfo,
                &mut identity as *mut FILE_ID_INFO as *mut _,
                std::mem::size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(MediaToolError::InvalidTool);
        }
        Ok(ToolIdentityProof {
            size: metadata.file_size(),
            modified_filetime: metadata.last_write_time(),
            volume_serial: identity.VolumeSerialNumber,
            file_id: identity.FileId.Identifier,
            sha256: sha256_file(file)?,
            version_token: version.0,
            configuration_sha256: version.1,
        })
    }
    pub(super) fn inspect(
        path: &Path,
        expected: &str,
        tool: &str,
    ) -> Result<(PathBuf, fs::File, ToolIdentityProof), MediaToolError> {
        let locked = open_locked(path, expected)?;
        inspect_locked(locked, expected, tool)
    }
    pub(super) fn inspect_locked(
        locked: LockedCandidate,
        expected: &str,
        tool: &str,
    ) -> Result<(PathBuf, fs::File, ToolIdentityProof), MediaToolError> {
        let LockedCandidate {
            canonical,
            mut file,
            scan,
            ..
        } = locked;
        if !expected_name(&canonical, expected) || !parse_pe_x64(&scan) {
            return Err(MediaToolError::InvalidTool);
        }
        let before = proof(&mut file, probe_version(&canonical, tool)?)?;
        let after = proof(&mut file, probe_version(&canonical, tool)?)?;
        if before != after {
            return Err(MediaToolError::Drift);
        }
        Ok((canonical, file, before))
    }
    pub(super) fn validate_shim_at_root(
        locked: &LockedCandidate,
        expected: &str,
        program_data: Option<&Path>,
    ) -> Result<PathBuf, MediaToolError> {
        let path = &locked.canonical;
        let program_data = program_data.ok_or(MediaToolError::Unavailable)?;
        if chocolatey_bin_model(Some(program_data), expected).is_none()
            || (!chocolatey_bin_request_matches_model(path, Some(program_data), expected)
                && !is_chocolatey_shim_candidate(path, expected))
        {
            return Err(MediaToolError::InvalidTool);
        }
        let root = program_data.join("chocolatey");
        let bin = root.join("bin");
        let lib = root.join("lib");
        let canonical_bin = bin
            .canonicalize()
            .map_err(|_| MediaToolError::Unavailable)?;
        if locked.size > SHIM_SCAN_MAX_BYTES
            || path.parent() != Some(canonical_bin.as_path())
            || !expected_name(path, expected)
        {
            return Err(MediaToolError::InvalidTool);
        }
        // `scan` was read from the same deny-write/delete handle retained in
        // `locked`; no path read occurs between classification and parsing.
        let target = shim_target_from_locked_scan(locked.size, &locked.scan, expected)?;
        let target = bin
            .join(target)
            .canonicalize()
            .map_err(|_| MediaToolError::InvalidTool)?;
        let canonical_lib = lib
            .canonicalize()
            .map_err(|_| MediaToolError::Unavailable)?;
        if !target.starts_with(&canonical_lib) || !expected_name(&target, expected) {
            return Err(MediaToolError::InvalidTool);
        }
        Ok(target)
    }
    pub(super) fn validate_shim(
        locked: &LockedCandidate,
        expected: &str,
    ) -> Result<PathBuf, MediaToolError> {
        let program_data = std::env::var_os("ProgramData").map(PathBuf::from);
        validate_shim_at_root(locked, expected, program_data.as_deref())
    }
}

#[cfg(not(windows))]
mod windows {
    use super::*;
    pub(super) struct LockedCandidate {
        pub canonical: PathBuf,
        pub file: fs::File,
        pub scan: Vec<u8>,
        pub size: u64,
    }
    pub(super) fn open_locked(_: &Path, _: &str) -> Result<LockedCandidate, MediaToolError> {
        Err(MediaToolError::Unavailable)
    }
    pub(super) fn inspect(
        _: &Path,
        _: &str,
        _: &str,
    ) -> Result<(PathBuf, fs::File, ToolIdentityProof), MediaToolError> {
        Err(MediaToolError::Unavailable)
    }
    pub(super) fn inspect_locked(
        _: LockedCandidate,
        _: &str,
        _: &str,
    ) -> Result<(PathBuf, fs::File, ToolIdentityProof), MediaToolError> {
        Err(MediaToolError::Unavailable)
    }
    pub(super) fn validate_shim(_: &LockedCandidate, _: &str) -> Result<PathBuf, MediaToolError> {
        Err(MediaToolError::Unavailable)
    }
}

fn inspect_pair(
    ffmpeg_candidate: &Path,
) -> Result<(MediaToolPair, fs::File, fs::File), MediaToolError> {
    let resolved = if expected_name(ffmpeg_candidate, "ffmpeg.exe") {
        ffmpeg_candidate.to_path_buf()
    } else {
        return Err(MediaToolError::InvalidTool);
    };
    let candidate = windows::open_locked(&resolved, "ffmpeg.exe")?;
    let shim = is_chocolatey_shim_candidate(&resolved, "ffmpeg.exe")
        || suspected_chocolatey_shim(candidate.size, &candidate.scan);
    let (ffmpeg, ffmpeg_file, ffmpeg_proof) = if shim {
        let actual = windows::validate_shim(&candidate, "ffmpeg.exe")?;
        drop(candidate);
        windows::inspect(&actual, "ffmpeg.exe", "ffmpeg")?
    } else {
        windows::inspect_locked(candidate, "ffmpeg.exe", "ffmpeg")?
    };
    let sibling = ffmpeg
        .parent()
        .ok_or(MediaToolError::InvalidPair)?
        .join("ffprobe.exe");
    let (ffprobe, ffprobe_file, ffprobe_proof) =
        windows::inspect(&sibling, "ffprobe.exe", "ffprobe")?;
    if !pair_shape_is_valid(&ffmpeg, &ffprobe, &ffmpeg_proof, &ffprobe_proof) {
        return Err(MediaToolError::InvalidPair);
    }
    let parent_fingerprint = format!(
        "{:x}",
        Sha256::digest(
            ffmpeg
                .parent()
                .expect("parent")
                .as_os_str()
                .to_string_lossy()
                .as_bytes()
        )
    );
    Ok((
        MediaToolPair {
            ffmpeg,
            ffprobe,
            proof: MediaToolPairProof {
                ffmpeg: ffmpeg_proof,
                ffprobe: ffprobe_proof,
                parent_fingerprint,
            },
        },
        ffmpeg_file,
        ffprobe_file,
    ))
}

fn pair_shape_is_valid(
    ffmpeg: &Path,
    ffprobe: &Path,
    ffmpeg_proof: &ToolIdentityProof,
    ffprobe_proof: &ToolIdentityProof,
) -> bool {
    expected_name(ffmpeg, "ffmpeg.exe")
        && expected_name(ffprobe, "ffprobe.exe")
        && ffmpeg.parent().is_some()
        && ffmpeg.parent() == ffprobe.parent()
        && ffmpeg_proof.version_token == ffprobe_proof.version_token
        && ffmpeg_proof.configuration_sha256 == ffprobe_proof.configuration_sha256
}

fn pair_snapshot_matches(current: &MediaToolPair, approved: &MediaToolPair) -> bool {
    current.proof == approved.proof && current.ffprobe_path() == approved.ffprobe_path()
}

fn is_chocolatey_shim_candidate(path: &Path, expected: &str) -> bool {
    let folded = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    folded.ends_with(&format!("\\chocolatey\\bin\\{expected}").to_ascii_lowercase())
}

/// Model ProgramData explicitly so tests never need to mutate global process
/// state. Relative or traversal-bearing roots cannot designate an approved
/// Chocolatey shim location.
fn chocolatey_bin_model(program_data: Option<&Path>, expected: &str) -> Option<PathBuf> {
    let program_data = program_data?;
    if !program_data.is_absolute()
        || program_data.components().any(|component| {
            matches!(
                component,
                std::path::Component::CurDir | std::path::Component::ParentDir
            )
        })
    {
        return None;
    }
    Some(program_data.join("chocolatey").join("bin").join(expected))
}

fn chocolatey_bin_request_matches_model(
    requested: &Path,
    program_data: Option<&Path>,
    expected: &str,
) -> bool {
    chocolatey_bin_model(program_data, expected).as_deref() == Some(requested)
}

fn suspected_chocolatey_shim(size: u64, scan: &[u8]) -> bool {
    if size == 392_704 {
        return true;
    }
    looks_like_shim_bytes(scan)
}

fn shim_target_from_locked_scan(
    size: u64,
    scan: &[u8],
    expected: &str,
) -> Result<String, MediaToolError> {
    if size > SHIM_SCAN_MAX_BYTES {
        return Err(MediaToolError::InvalidTool);
    }
    parse_chocolatey_shim_target(scan, expected).ok_or(MediaToolError::InvalidTool)
}

fn looks_like_shim_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"MZ")
        && [
            b"Chocolatey".as_slice(),
            b"ShimGen".as_slice(),
            b"mscoree.dll".as_slice(),
        ]
        .iter()
        .any(|marker| {
            bytes
                .windows(marker.len())
                .any(|window| window.eq_ignore_ascii_case(marker))
        })
}

fn known_candidates_at_root(program_data: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(program_data) = program_data {
        let root = program_data.join("chocolatey");
        candidates.push(
            root.join("lib")
                .join("ffmpeg")
                .join("tools")
                .join("ffmpeg")
                .join("bin")
                .join("ffmpeg.exe"),
        );
        candidates.push(root.join("bin").join("ffmpeg.exe"));
    }
    candidates
}

fn known_candidates() -> Vec<PathBuf> {
    let program_data = std::env::var_os("ProgramData").map(PathBuf::from);
    known_candidates_at_root(program_data.as_deref())
}

/// Resolution is only used at detection/configuration time.  Its PATH scan is
/// deliberately local to this function; `verify_for_use` never enumerates it.
pub fn detect_pair(configured: Option<&str>) -> Result<MediaToolPair, MediaToolError> {
    let configured = configured
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let path_scan = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join("ffmpeg.exe"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let candidates = configured
        .into_iter()
        .chain(known_candidates())
        .chain(path_scan);
    let mut seen = BTreeSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.clone()) {
            continue;
        }
        if let Ok((pair, _, _)) = inspect_pair(&candidate) {
            return Ok(pair);
        }
    }
    Err(MediaToolError::Unavailable)
}

/// Opens both previously-approved files again, validates all pinned identity
/// fields/version metadata, then returns guards that stay alive through child
/// creation and execution by a later checkpoint.
pub fn verify_for_use(pair: &MediaToolPair) -> Result<VerifiedMediaPair, MediaToolError> {
    let (current, ffmpeg_handle, ffprobe_handle) = inspect_pair(pair.ffmpeg_path())?;
    if !pair_snapshot_matches(&current, pair) {
        return Err(MediaToolError::Drift);
    }
    Ok(VerifiedMediaPair {
        pair: current,
        #[cfg(windows)]
        _ffmpeg_handle: ffmpeg_handle,
        #[cfg(windows)]
        _ffprobe_handle: ffprobe_handle,
    })
}

fn exact_help_header(kind: &str, name: &str, stdout: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(stdout) else {
        return false;
    };
    text.lines().any(|line| {
        let line = line.trim_end();
        match kind {
            "protocol" => line == format!("{name} AVOptions:"),
            "demuxer" | "muxer" | "encoder" => {
                let noun = match kind {
                    "demuxer" => "Demuxer",
                    "muxer" => "Muxer",
                    _ => "Encoder",
                };
                let prefix = format!("{noun} ");
                let Some((aliases, description)) = line
                    .strip_prefix(&prefix)
                    .and_then(|rest| rest.split_once(" ["))
                else {
                    return false;
                };
                description.len() > 2
                    && description.ends_with("]:")
                    && aliases.split(',').all(|alias| !alias.is_empty())
                    && aliases.split(',').any(|alias| alias == name)
            }
            "filter" => line == format!("Filter {name}"),
            _ => false,
        }
    })
}

fn contains_help_token(stdout: &[u8], token: &str) -> bool {
    std::str::from_utf8(stdout).is_ok_and(|text| {
        text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .any(|value| value == token)
    })
}

const REQUIRED_CAPABILITIES: &[(&str, &str)] = &[
    ("protocol", "file"),
    ("demuxer", "gif"),
    ("demuxer", "mp3"),
    ("demuxer", "wav"),
    ("demuxer", "flac"),
    ("demuxer", "ogg"),
    ("demuxer", "aiff"),
    ("demuxer", "mov"),
    ("demuxer", "avi"),
    ("demuxer", "matroska"),
    ("demuxer", "webm"),
    ("muxer", "webp"),
    ("muxer", "wav"),
    ("muxer", "mp3"),
    ("muxer", "flac"),
    ("muxer", "ipod"),
    ("muxer", "mp4"),
    ("muxer", "avi"),
    ("encoder", "libwebp_anim"),
    ("encoder", "pcm_s16le"),
    ("encoder", "pcm_s24le"),
    ("encoder", "libmp3lame"),
    ("encoder", "aac"),
    ("encoder", "flac"),
    ("encoder", "libx264"),
    ("encoder", "mpeg4"),
    ("filter", "color"),
    ("filter", "overlay"),
    ("filter", "format"),
    ("filter", "pad"),
    ("filter", "loudnorm"),
];

const REQUIRED_OPTION_CAPABILITIES: &[(&str, &str)] = &[
    ("option", "mov-faststart"),
    ("option", "gif-ignore_loop"),
    ("option", "gif-min_delay"),
    ("option", "gif-default_delay"),
    ("option", "gif-max_gif_delay"),
    ("option", "webp-loop"),
];

fn detect_capabilities_with<Clock, Probe>(
    mut elapsed: Clock,
    mut probe: Probe,
) -> Result<MediaCapabilities, MediaToolError>
where
    Clock: FnMut() -> Duration,
    Probe:
        FnMut(&str, &str, Duration) -> Result<secure_process::SecureProcessOutput, MediaToolError>,
{
    let mut found = BTreeSet::new();
    for (kind, name) in REQUIRED_CAPABILITIES {
        let consumed = elapsed();
        if consumed >= CAPABILITY_AGGREGATE {
            return Err(MediaToolError::TimedOut);
        }
        let remaining = CAPABILITY_AGGREGATE.saturating_sub(consumed);
        let timeout = capability_probe_timeout(remaining).ok_or(MediaToolError::TimedOut)?;
        let output = probe(kind, name, timeout)?;
        // A probe may finish after its assigned timeout due to scheduling; never
        // accept that result once the shared 120-second budget is exhausted.
        if elapsed() >= CAPABILITY_AGGREGATE {
            return Err(MediaToolError::TimedOut);
        }
        if output.exit_code == 0 && exact_help_header(kind, name, &output.stdout) {
            found.insert(format!("{kind}:{name}"));
            match (*kind, *name) {
                ("muxer", "mp4") if contains_help_token(&output.stdout, "faststart") => {
                    found.insert("option:mov-faststart".into());
                }
                ("demuxer", "gif") => {
                    for option in ["ignore_loop", "min_delay", "default_delay", "max_gif_delay"] {
                        if contains_help_token(&output.stdout, option) {
                            found.insert(format!("option:gif-{option}"));
                        }
                    }
                }
                ("muxer", "webp") if contains_help_token(&output.stdout, "loop") => {
                    found.insert("option:webp-loop".into());
                }
                _ => {}
            }
        }
    }
    let capabilities = MediaCapabilities { available: found };
    if capabilities.route_is_available(REQUIRED_CAPABILITIES)
        && capabilities.route_is_available(REQUIRED_OPTION_CAPABILITIES)
    {
        Ok(capabilities)
    } else {
        Err(MediaToolError::CapabilityMissing)
    }
}

pub fn detect_capabilities(
    verified: &VerifiedMediaPair,
) -> Result<MediaCapabilities, MediaToolError> {
    let began = Instant::now();
    detect_capabilities_with(
        || began.elapsed(),
        |kind, name, timeout| {
            let cwd = tempfile::Builder::new()
                .prefix("docupilot-media-cap-")
                .tempdir()
                .map_err(|_| MediaToolError::ProbeFailed)?;
            let args = fixed_args(&["-hide_banner", "-h", &format!("{kind}={name}")])?;
            secure_process::run(
                SecureProcessRequest {
                    application: verified.pair.ffmpeg_path().to_path_buf(),
                    arguments: args,
                    private_directory: PrivateDirectory::validate(cwd.path())
                        .map_err(process_error)?,
                    timeout,
                    pipes: PipePolicy::bounded_capture(CAPABILITY_STDOUT, CAPABILITY_STDERR),
                    process_memory_limit_bytes: 256 * 1024 * 1024,
                    active_process_limit: MEDIA_ACTIVE_PROCESS_LIMIT,
                },
                || false,
            )
            .map_err(process_error)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_only_one_clean_chocolatey_relative_target() {
        let clean = b"junk ..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffmpeg.exe junk";
        assert_eq!(
            parse_chocolatey_shim_target(clean, "ffmpeg.exe").as_deref(),
            Some("..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffmpeg.exe")
        );
        assert!(parse_chocolatey_shim_target(
            b"..\\lib\\ffmpeg\\tools\\..\\evil\\ffmpeg.exe",
            "ffmpeg.exe"
        )
        .is_none());
        assert!(parse_chocolatey_shim_target(b"C:\\evil\\ffmpeg.exe", "ffmpeg.exe").is_none());
        assert!(parse_chocolatey_shim_target(
            b"..\\lib\\a\\tools\\ffmpeg.exe ..\\lib\\b\\tools\\ffmpeg.exe",
            "ffmpeg.exe"
        )
        .is_none());
        assert!(parse_chocolatey_shim_target(
            b"..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffprobe.exe",
            "ffmpeg.exe"
        )
        .is_none());
        assert!(parse_chocolatey_shim_target(
            b"..\\lib\\ffmpeg\\tools\\ffmpeg.exe:alternate",
            "ffmpeg.exe"
        )
        .is_none());
        assert!(is_chocolatey_shim_candidate(
            Path::new("C:\\ProgramData\\chocolatey\\bin\\ffmpeg.exe"),
            "ffmpeg.exe"
        ));
        assert!(!is_chocolatey_shim_candidate(
            Path::new("C:\\ProgramData\\chocolatey\\lib\\ffmpeg\\ffmpeg.exe"),
            "ffmpeg.exe"
        ));
        assert!(looks_like_shim_bytes(b"MZ...Chocolatey...ShimGen"));
        assert!(!looks_like_shim_bytes(b"MZ ordinary native executable"));
        let retained_scan = b"..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffmpeg.exe";
        let retained_target =
            shim_target_from_locked_scan(retained_scan.len() as u64, retained_scan, "ffmpeg.exe")
                .expect("retained shim scan");
        // The resolver consumes this retained handle snapshot; a hypothetical
        // later pathname replacement cannot alter `retained_target`.
        assert_eq!(
            retained_target,
            "..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffmpeg.exe"
        );
        assert!(
            shim_target_from_locked_scan(SHIM_SCAN_MAX_BYTES + 1, retained_scan, "ffmpeg.exe")
                .is_err()
        );
    }

    #[test]
    fn chocolatey_programdata_model_fails_closed_for_absent_mutated_and_prefix_paths() {
        let root = std::env::temp_dir().join("docupilot-programdata-model");
        let expected = root.join("chocolatey").join("bin").join("ffmpeg.exe");
        assert!(chocolatey_bin_model(None, "ffmpeg.exe").is_none());
        assert!(chocolatey_bin_model(Some(Path::new("relative")), "ffmpeg.exe").is_none());
        assert_eq!(
            chocolatey_bin_model(Some(&root), "ffmpeg.exe"),
            Some(expected.clone())
        );
        assert!(chocolatey_bin_request_matches_model(
            &expected,
            Some(&root),
            "ffmpeg.exe"
        ));
        assert!(!chocolatey_bin_request_matches_model(
            &root.join("chocolatey-old").join("bin").join("ffmpeg.exe"),
            Some(&root),
            "ffmpeg.exe"
        ));
        assert!(!chocolatey_bin_request_matches_model(
            &expected,
            Some(&root.join("mutated")),
            "ffmpeg.exe"
        ));
        assert!(known_candidates_at_root(None).is_empty());
        assert_eq!(known_candidates_at_root(Some(&root)).len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn recognized_shim_size_cannot_fall_through_to_direct_tool_execution() {
        let directory = tempfile::tempdir().expect("temp");
        let shim = directory.path().join("ffmpeg.exe");
        let mut bytes = vec![0u8; 392_704];
        bytes[..2].copy_from_slice(b"MZ");
        fs::write(&shim, &bytes).expect("fixture shim");
        assert!(suspected_chocolatey_shim(392_704, &bytes));
        assert!(
            inspect_pair(&shim).is_err(),
            "a recognized shim must resolve by the strict grammar or be rejected"
        );
    }

    #[cfg(windows)]
    fn build_media_probe_fixture(
        directory: &Path,
        name: &str,
        version: &str,
        configuration: &str,
        salt: &str,
    ) -> PathBuf {
        let source = directory.join(format!("{name}.rs"));
        let executable = directory.join(name);
        std::fs::write(
            &source,
            format!(
                "use std::env; fn main() {{ let tool = env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned(); if env::args().any(|v| v == \"-version\") {{ println!(\"{{}} version {version}\", tool); println!(\"configuration: {configuration}\"); }} else {{ std::process::exit(2); }} std::hint::black_box(\"{salt}\"); }}"
            ),
        )
        .expect("fixture source");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let status = std::process::Command::new(rustc)
            .args([
                std::ffi::OsStr::new("--crate-name"),
                std::ffi::OsStr::new("media_fixture"),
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
    #[test]
    fn inspect_pair_rejects_real_missing_sibling_mismatch_and_verify_drift() {
        let directory = tempfile::tempdir().expect("temp");
        let bin = directory.path().join("bin");
        std::fs::create_dir(&bin).expect("bin");
        let ffmpeg = build_media_probe_fixture(&bin, "ffmpeg.exe", "8.1", "--test", "one");
        assert!(matches!(
            inspect_pair(&ffmpeg),
            Err(MediaToolError::Unavailable)
        ));

        let ffprobe = build_media_probe_fixture(&bin, "ffprobe.exe", "8.2", "--test", "two");
        assert!(matches!(
            inspect_pair(&ffmpeg),
            Err(MediaToolError::InvalidPair)
        ));
        std::fs::remove_file(&ffprobe).expect("remove mismatch");
        let _ffprobe = build_media_probe_fixture(&bin, "ffprobe.exe", "8.1", "--other", "three");
        assert!(matches!(
            inspect_pair(&ffmpeg),
            Err(MediaToolError::InvalidPair)
        ));
        std::fs::remove_file(bin.join("ffprobe.exe")).expect("remove mismatch");
        let _ffprobe = build_media_probe_fixture(&bin, "ffprobe.exe", "8.1", "--test", "four");
        let (approved, ffmpeg_handle, ffprobe_handle) = inspect_pair(&ffmpeg).expect("approved");
        drop(ffmpeg_handle);
        drop(ffprobe_handle);
        std::fs::remove_file(&ffmpeg).expect("replace fixture");
        let _replacement =
            build_media_probe_fixture(&bin, "ffmpeg.exe", "8.1", "--test", "replacement");
        assert!(matches!(
            verify_for_use(&approved),
            Err(MediaToolError::Drift)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn locked_candidate_blocks_pathname_substitution_before_shim_classification() {
        let directory = tempfile::tempdir().expect("temp");
        let fixture =
            build_media_probe_fixture(directory.path(), "ffmpeg.exe", "8.1", "--test", "locked");
        let locked = windows::open_locked(&fixture, "ffmpeg.exe").expect("locked candidate");
        // The same no-write/no-delete handle used for bounded shim scanning
        // prevents replacing the pathname while its bytes are classified.
        assert!(std::fs::remove_file(&fixture).is_err());
        drop(locked);
    }

    #[cfg(windows)]
    #[test]
    fn locked_valid_chocolatey_shim_is_parsed_and_cannot_be_replaced_live() {
        let directory = tempfile::tempdir().expect("temp");
        let program_data = directory.path().join("programdata");
        let bin = program_data.join("chocolatey").join("bin");
        let target = program_data
            .join("chocolatey")
            .join("lib")
            .join("ffmpeg")
            .join("tools")
            .join("ffmpeg")
            .join("bin")
            .join("ffmpeg.exe");
        std::fs::create_dir_all(target.parent().expect("parent")).expect("target tree");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(&target, b"target").expect("target");
        let shim = bin.join("ffmpeg.exe");
        std::fs::write(
            &shim,
            b"MZ shim ..\\lib\\ffmpeg\\tools\\ffmpeg\\bin\\ffmpeg.exe\0",
        )
        .expect("shim");
        let locked = windows::open_locked(&shim, "ffmpeg.exe").expect("locked shim");
        let resolved = windows::validate_shim_at_root(&locked, "ffmpeg.exe", Some(&program_data))
            .expect("strict locked shim parser");
        assert_eq!(resolved, target.canonicalize().expect("canonical target"));
        assert!(
            std::fs::remove_file(&shim).is_err(),
            "live shim handle denies replacement"
        );
        drop(locked);
    }
    #[test]
    fn pe_and_version_parsers_fail_closed() {
        assert!(!parse_pe_x64(b"not a pe"));
        let mut pe = vec![0u8; 256];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3c..0x40].copy_from_slice(&(128u32).to_le_bytes());
        pe[128..132].copy_from_slice(b"PE\0\0");
        pe[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
        assert!(parse_pe_x64(&pe));
        let valid = b"ffmpeg version 8.1\nbuilt with x\nconfiguration: --enable-gpl\n";
        assert_eq!(
            parse_version_output("ffmpeg", valid).expect("version").0,
            "8.1"
        );
        assert!(parse_version_output("ffprobe", valid).is_err());
        assert!(parse_version_output("ffmpeg", b"ffmpeg version 8.1\n").is_err());
        // This is the same metadata decision used by the Windows open path.
        // It remains deterministic where test environments cannot create a
        // symlink/junction without the Developer Mode privilege.
        assert!(!regular_non_reparse(true, true));
        assert!(!regular_non_reparse(false, false));
        assert!(regular_non_reparse(true, false));
    }

    #[test]
    fn pair_adversaries_reject_version_config_sibling_and_verify_drift() {
        fn proof(version: &str, config: &str, marker: u8) -> ToolIdentityProof {
            ToolIdentityProof {
                size: 1,
                modified_filetime: 1,
                volume_serial: 1,
                file_id: [marker; 16],
                sha256: format!("{marker:02x}"),
                version_token: version.into(),
                configuration_sha256: config.into(),
            }
        }
        let root = PathBuf::from(r"C:\approved\bin");
        let ffmpeg = root.join("ffmpeg.exe");
        let ffprobe = root.join("ffprobe.exe");
        let one = proof("8.1", "config", 1);
        assert!(pair_shape_is_valid(&ffmpeg, &ffprobe, &one, &one));
        assert!(!pair_shape_is_valid(
            &ffmpeg,
            &ffprobe,
            &one,
            &proof("8.2", "config", 1)
        ));
        assert!(!pair_shape_is_valid(
            &ffmpeg,
            &ffprobe,
            &one,
            &proof("8.1", "other", 1)
        ));
        assert!(!pair_shape_is_valid(
            &ffmpeg,
            &root.join("other").join("ffprobe.exe"),
            &one,
            &one
        ));
        let approved = MediaToolPair {
            ffmpeg: ffmpeg.clone(),
            ffprobe: ffprobe.clone(),
            proof: MediaToolPairProof {
                ffmpeg: one.clone(),
                ffprobe: one.clone(),
                parent_fingerprint: "parent".into(),
            },
        };
        let drifted = MediaToolPair {
            ffmpeg,
            ffprobe,
            proof: MediaToolPairProof {
                ffmpeg: proof("8.1", "config", 2),
                ffprobe: one,
                parent_fingerprint: "parent".into(),
            },
        };
        assert!(!pair_snapshot_matches(&drifted, &approved));
    }
    #[test]
    fn capability_headers_and_route_requirements_are_exact() {
        assert!(exact_help_header("muxer", "mp4", b"Muxer mp4 [MP4]:\n"));
        assert!(!exact_help_header("muxer", "mp4", b"Muxer mp4 (bad):\n"));
        assert!(contains_help_token(b"  faststart: enable\n", "faststart"));
        assert!(!contains_help_token(b"  fastest: enable\n", "faststart"));
        let mut caps = MediaCapabilities::default();
        caps.available.insert("protocol:file".into());
        assert!(caps.route_is_available(&[("protocol", "file")]));
        assert!(!caps.route_is_available(&[("protocol", "file"), ("muxer", "mp4")]));
    }

    #[test]
    fn capability_deadline_never_overshoots_remaining_budget() {
        assert_eq!(capability_probe_timeout(Duration::ZERO), None);
        assert_eq!(
            capability_probe_timeout(Duration::from_millis(1)),
            Some(Duration::from_millis(1))
        );
        assert_eq!(
            capability_probe_timeout(Duration::from_secs(30)),
            Some(CAPABILITY_TIMEOUT)
        );
    }

    #[test]
    fn capability_deadline_uses_remaining_budget_and_rejects_late_probe_result() {
        use std::{cell::RefCell, collections::VecDeque};

        let clock = RefCell::new(VecDeque::from([
            Duration::from_secs(119),
            Duration::from_secs(120),
        ]));
        let timeouts = RefCell::new(Vec::new());
        let result = detect_capabilities_with(
            || {
                clock
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or(CAPABILITY_AGGREGATE)
            },
            |_, _, timeout| {
                timeouts.borrow_mut().push(timeout);
                Ok(secure_process::SecureProcessOutput {
                    exit_code: 0,
                    stdout: b"Protocol file:\n".to_vec(),
                    stderr: Vec::new(),
                })
            },
        );
        assert_eq!(result, Err(MediaToolError::TimedOut));
        assert_eq!(*timeouts.borrow(), vec![Duration::from_secs(1)]);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the locally-installed Chocolatey FFmpeg pair; final acceptance runs it explicitly"]
    fn installed_chocolatey_pair_has_the_approved_identity() {
        let pair = detect_pair(None).expect("installed FFmpeg pair");
        assert_eq!(
            pair.proof.ffmpeg.sha256,
            "1A65D5B0B10D8D9A81D2824A3538046A40ED3607C906B335A166ADD87613F705".to_ascii_lowercase()
        );
        assert_eq!(
            pair.proof.ffprobe.sha256,
            "54B944D6095C4588D7548424D7ACD5118390A9D4F01B1C92F841547FC9A7429C".to_ascii_lowercase()
        );
        let verified = verify_for_use(&pair).expect("pinned pair remains stable");
        detect_capabilities(&verified).expect("required capabilities");
    }
}
