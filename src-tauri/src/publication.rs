#![allow(dead_code)] // C1 is intentionally a standalone authority foundation; C2 consumes it.

//! Sealed Windows publication coordinates used by the next publication slice.
//!
//! This module intentionally does not promise to defeat a malicious unrelated
//! local process, nor does it promise directory-metadata persistence after an
//! abrupt loss of power.  Its boundary is: a retained no-delete parent handle,
//! a named DocuPilot permit, immediate pathname/identity rechecks, and (in C2)
//! atomic namespace operations followed by hash/native validation.  Any failed
//! check is an error or a recovery `NeedsAttention`, never a best-effort path.

use crate::{DomainError, DomainResult};
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle};
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    ffi::OsStr,
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
    time::Duration,
};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Globalization::{LCMapStringEx, LCMAP_UPPERCASE, LOCALE_NAME_INVARIANT},
    Storage::FileSystem::{
        CreateFileW, FileCaseSensitiveInfo, FileIdInfo, GetFileInformationByHandleEx,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    },
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
};

const DOCX_MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const PERMIT_WAIT_SLICE: Duration = Duration::from_millis(50);
#[cfg(test)]
static TEST_FORCE_RECOVERY_PROBE_OPEN_FAILURE: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_FORCE_PREIMAGE_SNAPSHOT_DRIFT: AtomicBool = AtomicBool::new(false);

fn publication_error(code: &str, message: &str) -> DomainError {
    DomainError::new(code, "error.publication", message)
}

/// A closed authority token.  Request/DB strings are deliberately unable to
/// construct one; C1 has only the DOCX contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputContractId {
    Docx,
}

impl OutputContractId {
    pub(crate) fn from_persisted(value: &str) -> DomainResult<Self> {
        match value {
            "docx" => Ok(Self::Docx),
            _ => Err(publication_error(
                "OUTPUT_CONTRACT_INVALID",
                "The output contract is not supported.",
            )),
        }
    }

    pub(crate) const fn persisted(self) -> &'static str {
        match self {
            Self::Docx => "docx",
        }
    }

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
        }
    }

    pub(crate) const fn mime(self) -> &'static str {
        match self {
            Self::Docx => DOCX_MIME,
        }
    }

    pub(crate) const fn staged_name(self) -> &'static str {
        match self {
            Self::Docx => "result.docx",
        }
    }

    pub(crate) const fn backup_name(self) -> &'static str {
        match self {
            Self::Docx => "previous-output-backup.docx",
        }
    }

    /// Native validation remains crate-private: callers can select neither a
    /// validator by name nor an extension/MIME pair from untrusted data.
    pub(crate) fn validate_native(self, path: &Path) -> DomainResult<String> {
        match self {
            Self::Docx => super::validate_docx_output(path),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SafeFinalName(String);

impl SafeFinalName {
    pub(crate) fn as_os_str(&self) -> &OsStr {
        OsStr::new(&self.0)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn invariant_key(&self) -> DomainResult<Vec<u16>> {
        invariant_uppercase(self.as_os_str())
    }
}

/// Makes one ordinary Windows final component from a trusted suggested stem.
/// The suffix is derived only from the sealed contract.
pub(crate) fn safe_final_name(
    stem: &str,
    contract: OutputContractId,
) -> DomainResult<SafeFinalName> {
    if stem.is_empty()
        || matches!(stem, "." | "..")
        || stem.ends_with([' ', '.'])
        || stem.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        || Path::new(stem).is_absolute()
        || Path::new(stem).components().count() != 1
    {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "The requested output name is not a safe Windows file name.",
        ));
    }
    let device_stem = stem.split('.').next().unwrap_or_default();
    if is_reserved_device_name(device_stem) {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "The requested output name is reserved by Windows.",
        ));
    }
    let name = format!("{stem}.{}", contract.extension());
    let wide: Vec<u16> = OsStr::new(&name).encode_wide().collect();
    if wide.is_empty() || wide.len() > 255 || wide.contains(&0) {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "The requested output name is not a valid UTF-16 Windows component.",
        ));
    }
    Ok(SafeFinalName(name))
}

fn is_reserved_device_name(stem: &str) -> bool {
    if stem.eq_ignore_ascii_case("CON")
        || stem.eq_ignore_ascii_case("PRN")
        || stem.eq_ignore_ascii_case("AUX")
        || stem.eq_ignore_ascii_case("NUL")
    {
        return true;
    }
    let mut chars = stem.chars();
    let (Some(first), Some(second), Some(third), Some(unit)) =
        (chars.next(), chars.next(), chars.next(), chars.next())
    else {
        return false;
    };
    chars.next().is_none()
        && ((matches!(first, 'C' | 'c')
            && matches!(second, 'O' | 'o')
            && matches!(third, 'M' | 'm'))
            || (matches!(first, 'L' | 'l')
                && matches!(second, 'P' | 'p')
                && matches!(third, 'T' | 't')))
        && matches!(unit, '1'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}')
}

fn invariant_uppercase(value: &OsStr) -> DomainResult<Vec<u16>> {
    let mut source: Vec<u16> = value.encode_wide().collect();
    if source.is_empty() || source.contains(&0) || source.len() > i32::MAX as usize {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "The requested output name is not valid UTF-16.",
        ));
    }
    // LCMapStringEx with the invariant locale is independent of a user's
    // locale. Its result is the key input; the mutex itself contains only a
    // hash of it, never a pathname or filename.
    source.push(0);
    let count = unsafe {
        LCMapStringEx(
            LOCALE_NAME_INVARIANT,
            LCMAP_UPPERCASE,
            source.as_ptr(),
            (source.len() - 1) as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if count <= 0 {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "Windows could not normalize the output name.",
        ));
    }
    let mut mapped = vec![0_u16; count as usize];
    let written = unsafe {
        LCMapStringEx(
            LOCALE_NAME_INVARIANT,
            LCMAP_UPPERCASE,
            source.as_ptr(),
            (source.len() - 1) as i32,
            mapped.as_mut_ptr(),
            count,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if written != count {
        return Err(publication_error(
            "OUTPUT_NAME_INVALID",
            "Windows could not normalize the output name.",
        ));
    }
    Ok(mapped)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DirectoryIdentity {
    volume_serial: [u8; 8],
    file_id: [u8; 16],
}

struct RetainedDirectory(HANDLE);

// Win32 handles may be moved between threads; ownership remains unique and
// Drop closes exactly that handle.  C2 moves retained publication authority
// into the background conversion thread.
unsafe impl Send for RetainedDirectory {}

#[repr(C)]
struct FileCaseSensitiveInfo {
    flags: u32,
}

impl Drop for RetainedDirectory {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Coordinate authority for a single direct-child destination.  The retained
/// handle omits `FILE_SHARE_DELETE`; it is an interference detector/barrier,
/// not a claim that an unrelated hostile process cannot cause denial of service.
pub(crate) struct SealedDestination {
    canonical_parent: PathBuf,
    identity: DirectoryIdentity,
    final_name: SafeFinalName,
    contract: OutputContractId,
    _directory_handle: RetainedDirectory,
}

impl SealedDestination {
    pub(crate) fn seal(
        parent: &Path,
        final_name: SafeFinalName,
        contract: OutputContractId,
    ) -> DomainResult<Self> {
        validate_untrusted_local_absolute_path(parent)?;
        reject_reparse_ancestors(parent)?;
        let canonical_parent = fs::canonicalize(parent).map_err(|_| {
            publication_error(
                "DESTINATION_INVALID",
                "The output directory is unavailable.",
            )
        })?;
        validate_canonical_local_path(&canonical_parent)?;
        reject_reparse_ancestors(&canonical_parent)?;
        let handle = open_directory_no_delete(&canonical_parent)?;
        let identity = directory_identity(handle.0)?;
        if directory_is_case_sensitive(handle.0)? {
            return Err(publication_error(
                "DESTINATION_CASE_SENSITIVE",
                "Case-sensitive output directories are not supported.",
            ));
        }
        Ok(Self {
            canonical_parent,
            identity,
            final_name,
            contract,
            _directory_handle: handle,
        })
    }

    pub(crate) fn final_path(&self) -> PathBuf {
        self.canonical_parent.join(self.final_name.as_os_str())
    }

    pub(crate) fn staging_directory(&self, job_id: Uuid) -> PathBuf {
        self.canonical_parent
            .join(format!(".docupilot-staging-{}", job_id.hyphenated()))
    }

    pub(crate) fn staged_path(&self, job_id: Uuid) -> PathBuf {
        self.staging_directory(job_id)
            .join(self.contract.staged_name())
    }

    pub(crate) fn backup_path(&self, job_id: Uuid) -> PathBuf {
        self.staging_directory(job_id)
            .join(self.contract.backup_name())
    }

    /// C1 never removes anything. A future creator must call this first and
    /// must reject a pre-existing, reparse, or parent-identity-drifted sandbox.
    pub(crate) fn validate_sandbox_absent(&self, job_id: Uuid) -> DomainResult<()> {
        self.revalidate()?;
        let sandbox = self.staging_directory(job_id);
        if fs::symlink_metadata(&sandbox).is_ok() {
            return Err(publication_error(
                "SANDBOX_EXISTS",
                "The publication staging directory already exists.",
            ));
        }
        Ok(())
    }

    pub(crate) fn inspect_sandbox(&self, job_id: Uuid) -> DomainResult<PathBuf> {
        self.revalidate()?;
        let sandbox = self.staging_directory(job_id);
        let metadata = fs::symlink_metadata(&sandbox).map_err(|_| {
            publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory is unavailable.",
            )
        })?;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory is unsafe.",
            ));
        }
        let canonical = fs::canonicalize(&sandbox).map_err(|_| {
            publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory is unavailable.",
            )
        })?;
        if canonical.parent() != Some(self.canonical_parent.as_path())
            || canonical.file_name() != sandbox.file_name()
        {
            return Err(publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory identity drifted.",
            ));
        }
        Ok(canonical)
    }

    /// Rechecks the currently named parent at every publication authority boundary.
    pub(crate) fn revalidate(&self) -> DomainResult<()> {
        reject_reparse_ancestors(&self.canonical_parent)?;
        let current = fs::canonicalize(&self.canonical_parent)
            .map_err(|_| publication_error("DESTINATION_DRIFT", "The output directory changed."))?;
        if current != self.canonical_parent {
            return Err(publication_error(
                "DESTINATION_DRIFT",
                "The output directory changed.",
            ));
        }
        let current_handle = open_directory_no_delete(&current)?;
        if directory_identity(current_handle.0)? != self.identity
            || directory_is_case_sensitive(current_handle.0)?
        {
            return Err(publication_error(
                "DESTINATION_DRIFT",
                "The output directory identity changed.",
            ));
        }
        Ok(())
    }

    pub(crate) fn permit_key(&self) -> DomainResult<PermitKey> {
        PermitKey::derive(self.identity, &self.final_name.invariant_key()?)
    }

    pub(crate) fn canonical_parent(&self) -> &Path {
        &self.canonical_parent
    }

    pub(crate) fn final_name(&self) -> &SafeFinalName {
        &self.final_name
    }

    pub(crate) fn contract(&self) -> OutputContractId {
        self.contract
    }

    pub(crate) fn identity_bytes(&self) -> ([u8; 8], [u8; 16]) {
        (self.identity.volume_serial, self.identity.file_id)
    }
}

/// The only staging coordinate C2 permits.  It is created as one new direct
/// child and retains a no-delete handle until the owner has preflighted the
/// complete tree and is ready to remove the now-empty directory.
pub(crate) struct SealedSandbox {
    path: PathBuf,
    identity: DirectoryIdentity,
    _handle: RetainedDirectory,
}

/// A retained proof of the exact existing direct-child artifact selected for
/// replacement.  The handle denies write/delete sharing while its hash and
/// identity are recorded, so the publishing journal never describes a loose
/// pathname preimage.
pub(crate) struct SealedPreimage {
    handle: HANDLE,
    identity: DirectoryIdentity,
    size: u64,
    modified: std::time::SystemTime,
    hash: String,
}

/// Closed recovery probe: absence is distinct from every unsafe/open failure.
/// A sealed artifact owns the only File used for its hash and later restore
/// copy; callers never turn an unsafe existing node into "missing".
pub(crate) enum RecoveryArtifactState {
    Missing,
    Sealed(SealedArtifact),
    Unsafe,
}

pub(crate) struct SealedArtifact {
    file: fs::File,
    identity: DirectoryIdentity,
    size: u64,
    modified: std::time::SystemTime,
    hash: String,
}

impl SealedArtifact {
    pub(crate) fn hash(&self) -> &str {
        &self.hash
    }

    /// Checks the retained handle itself; callers keep this authority alive
    /// while any path-based native validator consumes the same coordinate.
    pub(crate) fn revalidate(&self) -> DomainResult<()> {
        let metadata = self.file.metadata().map_err(|_| {
            publication_error(
                "RECOVERY_ARTIFACT_INVALID",
                "The recovery artifact changed.",
            )
        })?;
        let modified = metadata.modified().map_err(|_| {
            publication_error(
                "RECOVERY_ARTIFACT_INVALID",
                "The recovery artifact changed.",
            )
        })?;
        if !metadata.is_file()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.len() != self.size
            || modified != self.modified
            || directory_identity(self.file.as_raw_handle() as HANDLE)? != self.identity
        {
            return Err(publication_error(
                "RECOVERY_ARTIFACT_INVALID",
                "The recovery artifact changed.",
            ));
        }
        Ok(())
    }

    pub(crate) fn copy_into_create_new(&mut self, target: &Path) -> DomainResult<()> {
        use std::io::{Read, Seek, SeekFrom, Write};
        self.revalidate()?;
        self.file.seek(SeekFrom::Start(0)).map_err(|_| {
            publication_error(
                "RECOVERY_ARTIFACT_INVALID",
                "The recovery artifact could not be read.",
            )
        })?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .map_err(|_| {
                publication_error(
                    "RECOVERY_FAILED",
                    "The recovery artifact could not be restored.",
                )
            })?;
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            let count = self.file.read(&mut buffer).map_err(|_| {
                publication_error(
                    "RECOVERY_ARTIFACT_INVALID",
                    "The recovery artifact could not be read.",
                )
            })?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count]).map_err(|_| {
                publication_error(
                    "RECOVERY_FAILED",
                    "The recovery artifact could not be restored.",
                )
            })?;
        }
        output.sync_all().map_err(|_| {
            publication_error(
                "RECOVERY_DURABILITY_FAILED",
                "The recovery artifact could not be made durable.",
            )
        })?;
        self.revalidate()
    }
}

pub(crate) fn probe_recovery_artifact(path: &Path) -> RecoveryArtifactState {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    // Test-only seam models an access-denied/open failure.  It is deliberately
    // after coordinate construction and before CreateFileW so no production
    // classification path is changed.
    #[cfg(test)]
    if TEST_FORCE_RECOVERY_PROBE_OPEN_FAILURE.load(Ordering::SeqCst) {
        return RecoveryArtifactState::Unsafe;
    }
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0x8000_0000,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // Win32 errors 2/3 are the only closed absence signals.
        let error = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return if matches!(error, 2 | 3) {
            RecoveryArtifactState::Missing
        } else {
            RecoveryArtifactState::Unsafe
        };
    }
    let mut file = unsafe { fs::File::from_raw_handle(handle) };
    let before = match file.metadata() {
        Ok(value) => value,
        Err(_) => return RecoveryArtifactState::Unsafe,
    };
    if !before.is_file() || before.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return RecoveryArtifactState::Unsafe;
    }
    let identity = match directory_identity(file.as_raw_handle() as HANDLE) {
        Ok(value) => value,
        Err(_) => return RecoveryArtifactState::Unsafe,
    };
    use std::io::{Read, Seek, SeekFrom};
    if file.seek(SeekFrom::Start(0)).is_err() {
        return RecoveryArtifactState::Unsafe;
    }
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => digest.update(&buffer[..count]),
            Err(_) => return RecoveryArtifactState::Unsafe,
        }
    }
    let after = match file.metadata() {
        Ok(value) => value,
        Err(_) => return RecoveryArtifactState::Unsafe,
    };
    let Ok(modified) = before.modified() else {
        return RecoveryArtifactState::Unsafe;
    };
    if before.len() != after.len()
        || after.modified().ok() != Some(modified)
        || directory_identity(file.as_raw_handle() as HANDLE).ok() != Some(identity)
    {
        return RecoveryArtifactState::Unsafe;
    }
    RecoveryArtifactState::Sealed(SealedArtifact {
        file,
        identity,
        size: before.len(),
        modified,
        hash: format!("{:x}", digest.finalize()),
    })
}

impl Drop for SealedPreimage {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

impl SealedPreimage {
    pub(crate) fn open(destination: &SealedDestination) -> DomainResult<Self> {
        destination.revalidate()?;
        let handle = open_file_read_no_write_delete(&destination.final_path())?;
        let (identity, size, modified, hash) = snapshot_hash_handle(handle)?;
        Ok(Self {
            handle,
            identity,
            size,
            modified,
            hash,
        })
    }

    pub(crate) fn hash(&self) -> &str {
        &self.hash
    }

    /// Performs the final named-coordinate proof before releasing this handle
    /// for ReplaceFileW's delete access requirement.
    pub(crate) fn revalidate_before_replace(
        &self,
        destination: &SealedDestination,
    ) -> DomainResult<()> {
        destination.revalidate()?;
        let second = open_file_read_no_write_delete(&destination.final_path())?;
        let (identity, size, modified, hash) = match snapshot_hash_handle(second) {
            Ok(value) => {
                unsafe { CloseHandle(second) };
                value
            }
            Err(error) => return Err(error), // snapshot consumed/closed it
        };
        if identity != self.identity
            || size != self.size
            || modified != self.modified
            || hash != self.hash
        {
            return Err(publication_error(
                "PUBLISH_PREIMAGE_DRIFT",
                "The existing output changed before publication.",
            ));
        }
        Ok(())
    }
}

fn open_file_read_no_write_delete(path: &Path) -> DomainResult<HANDLE> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0x8000_0000,     // GENERIC_READ
            FILE_SHARE_READ, // explicitly deny writer and deleter shares
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output could not be opened safely.",
        ));
    }
    Ok(handle)
}

fn snapshot_hash_handle(
    handle: HANDLE,
) -> DomainResult<(DirectoryIdentity, u64, std::time::SystemTime, String)> {
    // Temporarily borrow the owned HANDLE through File, then return the raw
    // handle so SealedPreimage remains the sole closer.
    let mut file = unsafe { fs::File::from_raw_handle(handle) };
    let metadata = file.metadata().map_err(|_| {
        publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output could not be verified.",
        )
    })?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        // `File` owns the handle on every error path and closes it on drop.
        // Raw ownership is returned only on the success path below.
        return Err(publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output is unsafe.",
        ));
    }
    let before = (
        metadata.len(),
        metadata.modified().map_err(|_| {
            publication_error(
                "PUBLISH_PREIMAGE_INVALID",
                "The existing output could not be verified.",
            )
        })?,
    );
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0)).map_err(|_| {
        publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output could not be read.",
        )
    })?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|_| {
            publication_error(
                "PUBLISH_PREIMAGE_INVALID",
                "The existing output could not be read.",
            )
        })?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    let after = file.metadata().map_err(|_| {
        publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output could not be verified.",
        )
    })?;
    let after_modified = after.modified().map_err(|_| {
        publication_error(
            "PUBLISH_PREIMAGE_INVALID",
            "The existing output could not be verified.",
        )
    })?;
    let identity = directory_identity(handle)?;
    #[cfg(test)]
    let forced_drift = TEST_FORCE_PREIMAGE_SNAPSHOT_DRIFT.load(Ordering::SeqCst);
    #[cfg(not(test))]
    let forced_drift = false;
    if before.0 != after.len() || before.1 != after_modified || forced_drift {
        return Err(publication_error(
            "PUBLISH_PREIMAGE_DRIFT",
            "The existing output changed while it was verified.",
        ));
    }
    // Transfer raw ownership only after every fallible/drift check.  There
    // must be no `?` or early return after this point.
    let _ = file.into_raw_handle();
    Ok((
        identity,
        before.0,
        before.1,
        format!("{:x}", digest.finalize()),
    ))
}

impl SealedSandbox {
    pub(crate) fn create(destination: &SealedDestination, job_id: Uuid) -> DomainResult<Self> {
        destination.validate_sandbox_absent(job_id)?;
        let path = destination.staging_directory(job_id);
        fs::create_dir(&path).map_err(|_| {
            publication_error(
                "SANDBOX_UNAVAILABLE",
                "The publication staging directory is unavailable.",
            )
        })?;
        Self::open(destination, job_id)
    }

    pub(crate) fn open(destination: &SealedDestination, job_id: Uuid) -> DomainResult<Self> {
        let path = destination.inspect_sandbox(job_id)?;
        let handle = open_directory_no_delete(&path).map_err(|_| {
            publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory is unavailable.",
            )
        })?;
        let identity = directory_identity(handle.0)?;
        Ok(Self {
            path,
            identity,
            _handle: handle,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn input_path(&self) -> PathBuf {
        self.path.join("input.txt")
    }

    pub(crate) fn staged_path(&self, contract: OutputContractId) -> PathBuf {
        self.path.join(contract.staged_name())
    }

    pub(crate) fn backup_path(&self, contract: OutputContractId) -> PathBuf {
        self.path.join(contract.backup_name())
    }

    pub(crate) fn revalidate(
        &self,
        destination: &SealedDestination,
        job_id: Uuid,
    ) -> DomainResult<()> {
        let named = destination.inspect_sandbox(job_id)?;
        if named != self.path {
            return Err(publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory identity drifted.",
            ));
        }
        let current = open_directory_no_delete(&named)?;
        if directory_identity(current.0)? != self.identity {
            return Err(publication_error(
                "SANDBOX_INVALID",
                "The publication staging directory identity drifted.",
            ));
        }
        Ok(())
    }
}

fn validate_untrusted_local_absolute_path(path: &Path) -> DomainResult<()> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim_disk = matches!(
        (path.components().next(), path.components().nth(1)),
        (Some(Component::Prefix(prefix)), Some(Component::RootDir))
            if matches!(prefix.kind(), Prefix::VerbatimDisk(_))
    );
    if wide.len() < 3
        || wide.contains(&0)
        || !(verbatim_disk
            || ((wide[0] as u8).is_ascii_alphabetic()
                && wide[1] == b':' as u16
                && matches!(wide[2], 92 | 47)))
        || (!verbatim_disk && wide[3..].contains(&(b':' as u16)))
        || !path.is_absolute()
    {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory must be an absolute local Windows path.",
        ));
    }
    Ok(())
}

/// `canonicalize` returns the Win32 verbatim form (`\\?\C:\...`) on normal
/// Windows installations. It is a trusted internal representation, but it is
/// still restricted to a local disk path: never UNC, device namespace, or ADS.
fn validate_canonical_local_path(path: &Path) -> DomainResult<()> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory is not a local Windows path.",
        ));
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || !matches!(components.next(), Some(Component::RootDir))
    {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory is not a local Windows path.",
        ));
    }
    for component in components {
        let Component::Normal(component) = component else {
            return Err(publication_error(
                "DESTINATION_INVALID",
                "The output directory is not canonical.",
            ));
        };
        let wide: Vec<u16> = component.encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) || wide.contains(&(b':' as u16)) {
            return Err(publication_error(
                "DESTINATION_INVALID",
                "The output directory contains an alternate data stream.",
            ));
        }
    }
    Ok(())
}

fn reject_reparse_ancestors(path: &Path) -> DomainResult<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => current.push("\\"),
            Component::Normal(component) => {
                current.push(component);
                let metadata = fs::symlink_metadata(&current).map_err(|_| {
                    publication_error(
                        "DESTINATION_INVALID",
                        "The output directory is unavailable.",
                    )
                })?;
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(publication_error(
                        "DESTINATION_REPARSE",
                        "The output directory contains a reparse point.",
                    ));
                }
            }
            Component::CurDir | Component::ParentDir => {
                return Err(publication_error(
                    "DESTINATION_INVALID",
                    "The output directory is not canonical.",
                ))
            }
        }
    }
    Ok(())
}

fn open_directory_no_delete(path: &Path) -> DomainResult<RetainedDirectory> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0x8000_0000, // GENERIC_READ; explicitly no DELETE access
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory could not be opened safely.",
        ));
    }
    Ok(RetainedDirectory(handle))
}

fn directory_identity(handle: HANDLE) -> DomainResult<DirectoryIdentity> {
    let mut info = std::mem::MaybeUninit::<FILE_ID_INFO>::zeroed();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory identity could not be read.",
        ));
    }
    let info = unsafe { info.assume_init() };
    Ok(DirectoryIdentity {
        volume_serial: info.VolumeSerialNumber.to_le_bytes(),
        file_id: info.FileId.Identifier,
    })
}

fn directory_is_case_sensitive(handle: HANDLE) -> DomainResult<bool> {
    let mut info = FileCaseSensitiveInfo { flags: 0 };
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileCaseSensitiveInfo,
            (&mut info as *mut FileCaseSensitiveInfo).cast(),
            std::mem::size_of::<FileCaseSensitiveInfo>() as u32,
        )
    };
    if ok == 0 {
        return Err(publication_error(
            "DESTINATION_INVALID",
            "The output directory case-sensitivity state could not be verified.",
        ));
    }
    Ok(info.flags & 1 != 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PermitKey([u8; 32]);

impl PermitKey {
    fn derive(identity: DirectoryIdentity, invariant_name: &[u16]) -> DomainResult<Self> {
        if invariant_name.is_empty() {
            return Err(publication_error(
                "OUTPUT_NAME_INVALID",
                "The output name has no lock key.",
            ));
        }
        let mut hash = Sha256::new();
        hash.update(identity.volume_serial);
        hash.update(identity.file_id);
        for unit in invariant_name {
            hash.update(unit.to_le_bytes());
        }
        Ok(Self(hash.finalize().into()))
    }

    pub(crate) fn object_name(&self) -> String {
        let mut name = String::from("Local\\DocuPilotPublication-");
        for byte in self.0 {
            use std::fmt::Write as _;
            let _ = write!(name, "{byte:02x}");
        }
        name
    }
}

/// A genuine kernel named mutex. A same-user hostile process that knows the
/// name can only hold it and deny service; it cannot grant itself publication
/// authority or bypass the subsequent identity/preimage/postcondition checks.
pub(crate) struct DestinationPermit {
    handle: HANDLE,
}

impl DestinationPermit {
    pub(crate) fn acquire<F>(
        destination: &SealedDestination,
        mut cancelled: F,
    ) -> DomainResult<Self>
    where
        F: FnMut() -> bool,
    {
        destination.revalidate()?;
        let key = destination.permit_key()?;
        Self::acquire_key(&key, &mut cancelled, || destination.revalidate())
    }

    fn acquire_key<F, R>(
        key: &PermitKey,
        cancelled: &mut F,
        mut revalidate: R,
    ) -> DomainResult<Self>
    where
        F: FnMut() -> bool,
        R: FnMut() -> DomainResult<()>,
    {
        let mut wide: Vec<u16> = OsStr::new(&key.object_name()).encode_wide().collect();
        wide.push(0);
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(publication_error(
                "DESTINATION_PERMIT_FAILED",
                "The output permit could not be created.",
            ));
        }
        loop {
            if cancelled() {
                unsafe { CloseHandle(handle) };
                return Err(publication_error(
                    "CANCELLED",
                    "The operation was cancelled while waiting for the output permit.",
                ));
            }
            match unsafe { WaitForSingleObject(handle, PERMIT_WAIT_SLICE.as_millis() as u32) } {
                WAIT_OBJECT_0 => {
                    if let Err(error) = revalidate() {
                        unsafe {
                            ReleaseMutex(handle);
                            CloseHandle(handle);
                        };
                        return Err(error);
                    }
                    return Ok(Self { handle });
                }
                WAIT_ABANDONED => {
                    if let Err(error) = revalidate() {
                        unsafe {
                            ReleaseMutex(handle);
                            CloseHandle(handle)
                        };
                        return Err(error);
                    }
                    return Ok(Self { handle });
                }
                WAIT_TIMEOUT => continue,
                _ => {
                    unsafe { CloseHandle(handle) };
                    return Err(publication_error(
                        "DESTINATION_PERMIT_FAILED",
                        "The output permit wait failed.",
                    ));
                }
            }
        }
    }
}

impl Drop for DestinationPermit {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublishMode {
    Create,
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanupState {
    Pending,
    Complete,
    Attention,
}

impl PublishMode {
    pub(crate) fn from_persisted(value: &str) -> DomainResult<Self> {
        match value {
            "create" => Ok(Self::Create),
            "replace" => Ok(Self::Replace),
            _ => Err(publication_error(
                "RECOVERY_INVALID",
                "The recovery publish mode is invalid.",
            )),
        }
    }
}

impl CleanupState {
    pub(crate) fn from_persisted(value: &str) -> DomainResult<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "complete" => Ok(Self::Complete),
            "attention" => Ok(Self::Attention),
            _ => Err(publication_error(
                "RECOVERY_INVALID",
                "The recovery cleanup state is invalid.",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryDecision {
    CompletePublished,
    AlreadyRolledBack,
    RestoreBackup,
    NeedsAttention,
}

/// Validated, binary SHA-256 evidence. Recovery decisions cannot compare a
/// loose database string: callers must first validate the exact canonical
/// lowercase hexadecimal representation at their persistence boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValidatedSha256([u8; 32]);

impl ValidatedSha256 {
    pub(crate) fn parse(value: &str) -> DomainResult<Self> {
        let bytes = value.as_bytes();
        if bytes.len() != 64 {
            return Err(publication_error(
                "RECOVERY_HASH_INVALID",
                "The recovery hash is not a canonical SHA-256 value.",
            ));
        }
        let mut decoded = [0_u8; 32];
        for (index, pair) in bytes.chunks_exact(2).enumerate() {
            let high = lowercase_hex(pair[0]).ok_or_else(|| {
                publication_error(
                    "RECOVERY_HASH_INVALID",
                    "The recovery hash is not a canonical SHA-256 value.",
                )
            })?;
            let low = lowercase_hex(pair[1]).ok_or_else(|| {
                publication_error(
                    "RECOVERY_HASH_INVALID",
                    "The recovery hash is not a canonical SHA-256 value.",
                )
            })?;
            decoded[index] = (high << 4) | low;
        }
        Ok(Self(decoded))
    }

    pub(crate) fn canonical_hex(self) -> String {
        let mut result = String::with_capacity(64);
        for byte in self.0 {
            use std::fmt::Write as _;
            let _ = write!(result, "{byte:02x}");
        }
        result
    }
}

fn lowercase_hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        _ => None,
    }
}

/// Pure C2 recovery matrix. Its caller may rehydrate only closed v2 fields via
/// `OutputContractId::from_persisted` and `SealedDestination::revalidate`; no
/// database string is ever interpreted here as an arbitrary filesystem path.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RecoveryEvidence<'a> {
    pub coordinate_verified: bool,
    pub destination_hash: Option<&'a ValidatedSha256>,
    pub staged_hash: Option<&'a ValidatedSha256>,
    pub destination_native_valid: bool,
    pub mode: Option<PublishMode>,
    pub expected_previous_hash: Option<&'a ValidatedSha256>,
    pub backup_hash: Option<&'a ValidatedSha256>,
    pub backup_matches_expected: bool,
}

pub(crate) fn decide_recovery(evidence: RecoveryEvidence<'_>) -> RecoveryDecision {
    if !evidence.coordinate_verified || evidence.staged_hash.is_none() {
        return RecoveryDecision::NeedsAttention;
    }
    if evidence.destination_hash == evidence.staged_hash && evidence.destination_native_valid {
        return RecoveryDecision::CompletePublished;
    }
    if evidence.mode == Some(PublishMode::Replace)
        && evidence.destination_hash == evidence.expected_previous_hash
        && evidence.destination_hash.is_some()
    {
        return RecoveryDecision::AlreadyRolledBack;
    }
    if evidence.mode == Some(PublishMode::Replace)
        && evidence.destination_hash.is_none()
        && evidence.expected_previous_hash.is_some()
        && evidence.backup_hash == evidence.expected_previous_hash
        && evidence.backup_matches_expected
    {
        return RecoveryDecision::RestoreBackup;
    }
    if evidence.mode == Some(PublishMode::Create) && evidence.destination_hash.is_none() {
        return RecoveryDecision::AlreadyRolledBack;
    }
    RecoveryDecision::NeedsAttention
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Instant};

    #[test]
    fn sealed_contract_and_safe_names_are_closed() {
        let contract = OutputContractId::from_persisted("docx").expect("docx");
        assert_eq!(contract.extension(), "docx");
        assert_eq!(contract.mime(), DOCX_MIME);
        assert_eq!(contract.staged_name(), "result.docx");
        assert_eq!(contract.backup_name(), "previous-output-backup.docx");
        assert_eq!(
            safe_final_name("résumé", contract)
                .expect("unicode")
                .as_str(),
            "résumé.docx"
        );
        for bad in [
            "",
            ".",
            "..",
            "CON",
            "lpt9",
            "COM\u{00B9}",
            "com\u{00B2}.txt",
            "LPT\u{00B3}",
            "lpt\u{00B9}.docx",
            "name.",
            "name ",
            "a/b",
            "a:b",
            "a\0b",
        ] {
            assert!(
                safe_final_name(bad, contract).is_err(),
                "must reject {bad:?}"
            );
        }
        assert!(safe_final_name("aa\u{00e9}", contract).is_ok());
        assert!(OutputContractId::from_persisted("mp4").is_err());
    }

    #[test]
    fn permit_key_is_stable_and_does_not_leak_names() {
        let identity = DirectoryIdentity {
            volume_serial: [1; 8],
            file_id: [2; 16],
        };
        let same = PermitKey::derive(identity, &[b'A' as u16]).expect("key");
        let same_again = PermitKey::derive(identity, &[b'A' as u16]).expect("key");
        let different = PermitKey::derive(identity, &[b'B' as u16]).expect("key");
        assert_eq!(same, same_again);
        assert_ne!(same, different);
        assert!(same
            .object_name()
            .starts_with("Local\\DocuPilotPublication-"));
        assert!(!same.object_name().contains("A"));
    }

    #[test]
    fn named_mutex_blocks_same_key_but_not_different_key_and_cancels() {
        let identity = DirectoryIdentity {
            volume_serial: [3; 8],
            file_id: [4; 16],
        };
        let key = PermitKey::derive(identity, &[1]).expect("key");
        let other = PermitKey::derive(identity, &[2]).expect("key");
        let held = DestinationPermit::acquire_key(&key, &mut || false, || Ok(())).expect("held");
        let (tx, rx) = mpsc::channel();
        let key_for_thread = key.clone();
        let worker = thread::spawn(move || {
            let started = Instant::now();
            let permit = DestinationPermit::acquire_key(&key_for_thread, &mut || false, || Ok(()))
                .expect("acquire");
            tx.send(started.elapsed()).expect("send");
            drop(permit);
        });
        assert!(rx.recv_timeout(Duration::from_millis(120)).is_err());
        let independent =
            DestinationPermit::acquire_key(&other, &mut || false, || Ok(())).expect("independent");
        drop(independent);
        drop(held);
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).expect("released")
                >= Duration::from_millis(100)
        );
        worker.join().expect("thread");
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let key_for_holder = key.clone();
        let holder = thread::spawn(move || {
            let permit = DestinationPermit::acquire_key(&key_for_holder, &mut || false, || Ok(()))
                .expect("holder");
            ready_tx.send(()).expect("ready");
            release_rx.recv().expect("release");
            drop(permit);
        });
        ready_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("holder ready");
        let started = Instant::now();
        let cancellation = DestinationPermit::acquire_key(
            &key,
            &mut || started.elapsed() > Duration::from_millis(60),
            || Ok(()),
        );
        assert!(matches!(cancellation, Err(DomainError { ref code, .. }) if code == "CANCELLED"));
        release_tx.send(()).expect("release holder");
        holder.join().expect("holder thread");

        let post_wait_failure = DestinationPermit::acquire_key(&key, &mut || false, || {
            Err(publication_error(
                "DESTINATION_DRIFT",
                "test post-wait revalidation",
            ))
        });
        assert!(
            matches!(post_wait_failure, Err(DomainError { ref code, .. }) if code == "DESTINATION_DRIFT")
        );
    }

    #[test]
    fn sealed_destination_accepts_windows_canonical_temp_path_and_revalidates() {
        let directory = tempfile::tempdir().expect("temp directory");
        let contract = OutputContractId::Docx;
        let destination = SealedDestination::seal(
            directory.path(),
            safe_final_name("output", contract).expect("safe name"),
            contract,
        )
        .expect("seal normal temp directory");
        destination.revalidate().expect("same directory");
        assert_eq!(
            destination.final_path().file_name(),
            Some(OsStr::new("output.docx"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn retained_recovery_probe_is_tristate_and_denies_rename_while_held() {
        let directory = tempfile::tempdir().expect("temp directory");
        let missing = directory.path().join("missing.docx");
        assert!(matches!(
            probe_recovery_artifact(&missing),
            RecoveryArtifactState::Missing
        ));
        let unsafe_directory = directory.path().join("directory.docx");
        fs::create_dir(&unsafe_directory).expect("directory leaf");
        assert!(matches!(
            probe_recovery_artifact(&unsafe_directory),
            RecoveryArtifactState::Unsafe
        ));
        let file = directory.path().join("artifact.docx");
        fs::write(&file, b"retained proof").expect("artifact");
        let proof = match probe_recovery_artifact(&file) {
            RecoveryArtifactState::Sealed(proof) => proof,
            _ => panic!("regular artifact must seal"),
        };
        let renamed = directory.path().join("swapped.docx");
        assert!(
            fs::rename(&file, &renamed).is_err(),
            "no-delete handle blocks rename"
        );
        assert!(proof.revalidate().is_ok());
        drop(proof);
        fs::rename(&file, &renamed).expect("rename after retained proof drops");
    }

    #[cfg(windows)]
    #[test]
    fn forced_non_not_found_probe_failure_is_unsafe_not_missing() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_FORCE_RECOVERY_PROBE_OPEN_FAILURE.store(false, Ordering::SeqCst);
            }
        }
        let _reset = Reset;
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("artifact.docx");
        fs::write(&path, b"artifact").expect("artifact");
        TEST_FORCE_RECOVERY_PROBE_OPEN_FAILURE.store(true, Ordering::SeqCst);
        assert!(matches!(
            probe_recovery_artifact(&path),
            RecoveryArtifactState::Unsafe
        ));
    }

    #[cfg(windows)]
    #[test]
    fn invalid_preimage_snapshot_closes_its_handle_before_returning_error() {
        let directory = tempfile::tempdir().expect("temp directory");
        let destination = SealedDestination::seal(
            directory.path(),
            safe_final_name("existing", OutputContractId::Docx).expect("name"),
            OutputContractId::Docx,
        )
        .expect("destination");
        fs::create_dir(destination.final_path()).expect("unsafe directory leaf");
        assert!(SealedPreimage::open(&destination).is_err());
        // A leaked no-delete handle would make this removal fail on Windows.
        fs::remove_dir(destination.final_path()).expect("invalid snapshot handle closed");
    }

    #[cfg(windows)]
    #[test]
    fn drifted_regular_preimage_snapshot_closes_handle_before_error() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_FORCE_PREIMAGE_SNAPSHOT_DRIFT.store(false, Ordering::SeqCst);
            }
        }
        let _reset = Reset;
        let directory = tempfile::tempdir().expect("temp directory");
        let destination = SealedDestination::seal(
            directory.path(),
            safe_final_name("existing", OutputContractId::Docx).expect("name"),
            OutputContractId::Docx,
        )
        .expect("destination");
        fs::write(destination.final_path(), b"regular preimage").expect("preimage");
        TEST_FORCE_PREIMAGE_SNAPSHOT_DRIFT.store(true, Ordering::SeqCst);
        let error = match SealedPreimage::open(&destination) {
            Err(error) => error,
            Ok(_) => panic!("forced drift must fail"),
        };
        assert_eq!(error.code, "PUBLISH_PREIMAGE_DRIFT");
        let replacement = directory.path().join("replacement.docx");
        fs::rename(destination.final_path(), &replacement)
            .expect("failed snapshot must not retain a no-delete handle");
        fs::write(destination.final_path(), b"replacement").expect("replace coordinate");
    }

    #[test]
    fn recovery_matrix_requires_native_validation_for_publish_completion() {
        let staged = validated_hash('a');
        let different = validated_hash('b');
        let previous = validated_hash('c');
        let base = RecoveryEvidence {
            coordinate_verified: true,
            destination_hash: Some(&staged),
            staged_hash: Some(&staged),
            destination_native_valid: true,
            mode: Some(PublishMode::Create),
            expected_previous_hash: None,
            backup_hash: None,
            backup_matches_expected: false,
        };
        assert_eq!(decide_recovery(base), RecoveryDecision::CompletePublished);
        assert_eq!(
            decide_recovery(RecoveryEvidence {
                destination_native_valid: false,
                ..base
            }),
            RecoveryDecision::NeedsAttention
        );
        assert_eq!(
            decide_recovery(RecoveryEvidence {
                destination_hash: None,
                destination_native_valid: false,
                mode: Some(PublishMode::Create),
                expected_previous_hash: None,
                backup_hash: None,
                backup_matches_expected: false,
                ..base
            }),
            RecoveryDecision::AlreadyRolledBack
        );
        assert_eq!(
            decide_recovery(RecoveryEvidence {
                destination_hash: Some(&previous),
                staged_hash: Some(&different),
                destination_native_valid: false,
                mode: Some(PublishMode::Replace),
                expected_previous_hash: Some(&previous),
                backup_hash: Some(&previous),
                backup_matches_expected: true,
                ..base
            }),
            RecoveryDecision::AlreadyRolledBack
        );
        assert_eq!(
            decide_recovery(RecoveryEvidence {
                destination_hash: None,
                staged_hash: Some(&different),
                destination_native_valid: false,
                mode: Some(PublishMode::Replace),
                expected_previous_hash: Some(&previous),
                backup_hash: Some(&previous),
                backup_matches_expected: true,
                ..base
            }),
            RecoveryDecision::RestoreBackup
        );
    }

    #[test]
    fn recovery_hash_evidence_is_exact_lowercase_sha256() {
        let equal_left = validated_hash('a');
        let equal_right = ValidatedSha256::parse(&"a".repeat(64)).expect("same hash");
        let different = validated_hash('b');
        assert_eq!(equal_left, equal_right);
        assert_ne!(equal_left, different);
        let non_hex = "g".repeat(64);
        let uppercase = "A".repeat(64);
        let overflow = "a".repeat(65);
        for malformed in [
            "",
            "a",
            non_hex.as_str(),
            uppercase.as_str(),
            overflow.as_str(),
        ] {
            assert!(
                ValidatedSha256::parse(malformed).is_err(),
                "reject {malformed:?}"
            );
        }
    }

    fn validated_hash(nibble: char) -> ValidatedSha256 {
        ValidatedSha256::parse(&nibble.to_string().repeat(64)).expect("valid hash")
    }
}
