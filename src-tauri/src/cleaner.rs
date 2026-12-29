//! Scan without writes. Only an exact duplicate from the most recent scan can move.
use super::*;
use serde_json::{json, Value};
use workspace::{finish, problem, start};
#[derive(Serialize, Clone)]
pub(super) struct Duplicate {
    path: PathBuf,
    keep: PathBuf,
    size: u64,
    hash: String,
    #[serde(skip)]
    original: FileSnapshot,
    #[serde(skip)]
    survivor: FileSnapshot,
}
#[derive(Default)]
pub(super) struct Plans(Mutex<HashMap<String, Duplicate>>);
fn vault() -> DomainResult<PathBuf> {
    directories::ProjectDirs::from("com", "DocuPilot", "DocuPilot")
        .map(|d| d.data_local_dir().join("recovery"))
        .ok_or_else(|| problem("IO"))
}
// Moving a name with aliases cannot recover its size and would let edits
// through a remaining alias modify a file in the private recovery folder.
#[cfg(unix)]
fn single_link(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.nlink() == 1)
}

#[cfg(windows)]
fn single_link(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: file owns a live handle, and success initializes the output structure.
    unsafe {
        GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr()) != 0
            && info.assume_init().nNumberOfLinks == 1
    }
}

fn scan(
    root: PathBuf,
    threshold: u64,
    excluded: &Path,
) -> DomainResult<(Value, HashMap<String, Duplicate>)> {
    let root = root.canonicalize().map_err(|_| problem("IO"))?;
    let excluded = excluded
        .canonicalize()
        .unwrap_or_else(|_| excluded.to_owned());
    if !root.is_dir() || root.parent().is_none() || root.starts_with(&excluded) {
        return Err(problem("INVALID"));
    }
    let mut dirs = vec![root];
    let mut sizes: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let (mut skipped, mut count, mut bytes) = (0, 0, 0u64);
    let mut issues = vec![];
    let mut types = HashMap::<String, u64>::new();
    while let Some(dir) = dirs.pop() {
        if dir.canonicalize().ok().as_ref() != Some(&dir) {
            skipped += 1;
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            skipped += 1;
            continue;
        };
        for item in entries {
            let Ok(entry) = item else {
                skipped += 1;
                continue;
            };
            let p = entry.path();
            let Ok(m) = p.symlink_metadata() else {
                skipped += 1;
                continue;
            };
            if p.starts_with(&excluded)
                || entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".docupilot-")
                || p.to_str().is_none()
                || raw_path_is_rejected(&p)
            {
                skipped += 1;
                continue;
            }
            if m.is_dir() {
                dirs.push(p);
                continue;
            }
            if !m.is_file() {
                skipped += 1;
                continue;
            }
            count += 1;
            if count > 50000 {
                return Err(problem("LIMIT"));
            }
            bytes = bytes.saturating_add(m.len());
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("–")
                .to_lowercase();
            *types.entry(ext).or_default() += m.len();
            if m.len() == 0
                || m.len() >= threshold
                || m.modified()
                    .is_ok_and(|d| d.elapsed().is_ok_and(|t| t.as_secs() > 365 * 86400))
            {
                issues.push(json!({"path":p,"size":m.len(),"reason":if m.len()==0{"empty"}else if m.len()>=threshold{"large"}else{"old"}}))
            }
            if m.len() > 0 {
                sizes.entry(m.len()).or_default().push(p);
            }
        }
    }
    let mut plans = HashMap::new();
    for (size, mut group) in sizes {
        if group.len() < 2 {
            continue;
        }
        group.sort();
        let mut seen = HashMap::<String, (PathBuf, FileSnapshot)>::new();
        for p in group {
            if !single_link(&p) {
                skipped += 1;
                continue;
            }
            let Ok(proof) = source_proof_from_path(&p) else {
                skipped += 1;
                continue;
            };
            if proof.snapshot.size != size {
                skipped += 1;
                continue;
            }
            let hash = proof.hash;
            if let Some((keep, survivor)) = seen.get(&hash) {
                if survivor.identity == proof.snapshot.identity {
                    skipped += 1;
                    continue;
                }
                let action = Duplicate {
                    original: proof.snapshot,
                    survivor: *survivor,
                    path: p,
                    keep: PathBuf::clone(keep),
                    size,
                    hash,
                };
                plans.insert(Uuid::new_v4().to_string(), action);
            } else {
                seen.insert(hash, (p, proof.snapshot));
            }
        }
    }
    Ok((
        json!({"count":count,"bytes":bytes,"issues":issues,"types":types,"skipped":skipped,"duplicates":plans}),
        plans,
    ))
}
#[tauri::command]
pub(super) async fn scan_folder(
    root: PathBuf,
    threshold: u32,
    plans: State<'_, Plans>,
) -> DomainResult<Value> {
    plans.0.lock().map_err(|_| db_error())?.clear();
    let (data, actions) = tauri::async_runtime::spawn_blocking(move || {
        scan(
            root,
            u64::from(threshold.max(1)) * 1024 * 1024,
            vault()?.parent().unwrap(),
        )
    })
    .await
    .map_err(|_| db_error())??;
    *plans.0.lock().map_err(|_| db_error())? = actions;
    Ok(data)
}
fn checked(path: &Path, hash: &str) -> DomainResult<FileSnapshot> {
    if !path.is_absolute() || path.canonicalize().ok().as_deref() != Some(path) {
        return Err(problem("SOURCE_REVALIDATION_FAILED"));
    }
    let proof = source_proof_from_path(path)?;
    if proof.hash != hash {
        return Err(problem("SOURCE_REVALIDATION_FAILED"));
    }
    Ok(proof.snapshot)
}
fn check_identity(path: &Path, expected: FileSnapshot) -> DomainResult<()> {
    if path.canonicalize().ok().as_deref() != Some(path) {
        return Err(problem("SOURCE_REVALIDATION_FAILED"));
    }
    reject_reparse_point(path)?;
    let current = snapshot_open_file(
        &fs::File::open(path).map_err(|_| problem("SOURCE_REVALIDATION_FAILED"))?,
    )?;
    if !snapshots_match(expected, current, current.size) {
        return Err(problem("SOURCE_REVALIDATION_FAILED"));
    }
    Ok(())
}

// Atomic no-overwrite creation. A prior interrupted restore can leave both
// names, so accept an existing target only if it names the very same file.
fn link_verified(
    source: &Path,
    target: &Path,
    expected: FileSnapshot,
    hash: &str,
    resume: bool,
) -> DomainResult<()> {
    check_identity(source, expected)?;
    match fs::hard_link(source, target) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !resume || check_identity(target, expected).is_err() {
                return Err(problem("COLLISION"));
            }
        }
        Err(_) => return Err(problem("VOLUME")),
    }
    checked(target, hash)?;
    check_identity(target, expected)?;
    check_identity(source, expected)
}
fn quarantine(db: &Connection, action: &Duplicate, vault: &Path) -> DomainResult<Value> {
    if action.keep == action.path || action.original.identity == action.survivor.identity {
        return Err(problem("INVALID"));
    }
    for (path, snapshot) in [
        (&action.path, action.original),
        (&action.keep, action.survivor),
    ] {
        if !single_link(path)
            || !snapshots_match(snapshot, checked(path, &action.hash)?, action.size)
        {
            return Err(problem("SOURCE_REVALIDATION_FAILED"));
        }
    }
    let size: u64 = db
        .query_row(
            "SELECT COALESCE(SUM(size),0) FROM local_recovery",
            [],
            |r| r.get(0),
        )
        .map_err(|_| db_error())?;
    if size.saturating_add(action.size)
        > u64::from(get_settings_from_db(db)?.recovery_limit_mb) * 1024 * 1024
    {
        return Err(problem("LIMIT"));
    }
    fs::create_dir_all(vault).map_err(|_| problem("IO"))?;
    if !vault.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(problem("IO"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(vault, fs::Permissions::from_mode(0o700)).map_err(|_| problem("IO"))?;
    }
    let vault = vault.canonicalize().map_err(|_| problem("IO"))?;
    let id = start(db, "clean")?;
    let dest = vault.join(&id);
    let result = (|| {
        db.execute(
            "INSERT INTO local_recovery VALUES(?1,?2,?3,?4,?5)",
            params![id, action.path.to_str(), action.hash, action.size, now()],
        )
        .map_err(|_| db_error())?;
        link_verified(&action.path, &dest, action.original, &action.hash, false)?;
        check_identity(&action.keep, action.survivor)?;
        fs::remove_file(&action.path).map_err(|_| problem("IO"))?;
        checked(&dest, &action.hash)?;
        Ok(json!({"id":id}))
    })();
    if result.is_err() && matches!(dest.try_exists(), Ok(false)) {
        db.execute("DELETE FROM local_recovery WHERE id=?1", [&id])
            .map_err(|_| db_error())?;
    }
    finish(db, &id, &result)?;
    result
}
#[tauri::command]
pub(super) async fn move_duplicate(
    id: String,
    plans: State<'_, Plans>,
    state: State<'_, AppState>,
) -> DomainResult<Value> {
    let action = plans
        .0
        .lock()
        .map_err(|_| db_error())?
        .get(&id)
        .cloned()
        .ok_or_else(|| problem("INVALID"))?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        quarantine(&*db.lock().map_err(|_| db_error())?, &action, &vault()?)
    })
    .await
    .map_err(|_| db_error())?
}
#[tauri::command]
pub(super) fn recoveries(state: State<'_, AppState>) -> DomainResult<Vec<Value>> {
    let db = state.db.lock().map_err(|_| db_error())?;
    let mut stmt = db
        .prepare("SELECT id,original,size,created_at FROM local_recovery ORDER BY created_at DESC")
        .map_err(|_| db_error())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_,String>(0)?,
                "path": r.get::<_,String>(1)?,
                "size": r.get::<_,u64>(2)?,
                "date": r.get::<_,String>(3)?
            }))
        })
        .map_err(|_| db_error())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|_| db_error())
}
fn restore(db: &Connection, id: &str, vault: &Path, folder: Option<PathBuf>) -> DomainResult<()> {
    Uuid::parse_str(id).map_err(|_| problem("INVALID"))?;
    let (path, hash): (String, String) = db
        .query_row(
            "SELECT original,hash FROM local_recovery WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| db_error())?;
    let mut target = PathBuf::from(path);
    if let Some(dir) = folder {
        target = dir
            .canonicalize()
            .map_err(|_| problem("DESTINATION"))?
            .join(target.file_name().ok_or_else(|| problem("INVALID"))?);
    }
    let parent = target.parent().ok_or_else(|| problem("INVALID"))?;
    if !vault.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(problem("IO"));
    }
    let vault = vault.canonicalize().map_err(|_| problem("IO"))?;
    if parent.canonicalize().ok().as_deref() != Some(parent) || target.starts_with(&vault) {
        return Err(problem("DESTINATION"));
    }
    let source = vault.join(id);
    let expected = checked(&source, &hash)?;
    // Prepare SQL before changing the filesystem. Until commit, the recovery
    // record and its original file are intact and a retry can resume the link.
    let tx = db.unchecked_transaction().map_err(|_| db_error())?;
    tx.execute("DELETE FROM local_recovery WHERE id=?1", [id])
        .map_err(|_| db_error())?;
    tx.execute("UPDATE jobs SET state='rolled_back',updated_at=?2,error_code=NULL,error_message_key=NULL WHERE id=?1",params![id,now()]).map_err(|_|db_error())?;
    insert_job_event(&tx, id, "info", "RESTORED").map_err(|_| db_error())?;
    link_verified(&source, &target, expected, &hash, true)?;
    tx.commit().map_err(|_| db_error())?;
    check_identity(&target, expected)?;
    check_identity(&source, expected)?;
    fs::remove_file(source).map_err(|_| problem("IO"))?;
    checked(&target, &hash)?;
    Ok(())
}
#[tauri::command]
pub(super) async fn restore_file(
    id: String,
    folder: Option<PathBuf>,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        restore(&*db.lock().map_err(|_| db_error())?, &id, &vault()?, folder)
    })
    .await
    .map_err(|_| db_error())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_requires_survivor_and_restores_without_overwriting() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let vault = root.join("vault");
        for name in ["a", "b"] {
            fs::write(root.join(name), "café").unwrap();
        }
        let (_, plans) = scan(root.clone(), 1, &vault).unwrap();
        assert_eq!(plans.len(), 1);
        let action = plans.values().next().unwrap();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        fs::write(&action.keep, "edited").unwrap();
        assert!(quarantine(&db, action, &vault).is_err());
        fs::write(&action.keep, "café").unwrap();
        let (_, plans) = scan(root.clone(), 1, &vault).unwrap();
        let action = plans.values().next().unwrap();
        let result = quarantine(&db, action, &vault).unwrap();
        let id = result["id"].as_str().unwrap();
        assert!(!action.path.exists());
        fs::write(&action.path, "new").unwrap();
        assert!(restore(&db, id, &vault, None).is_err());
        assert_eq!(fs::read_to_string(&action.path).unwrap(), "new");
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        restore(&db, id, &vault, Some(other.clone())).unwrap();
        assert_eq!(fs::read_to_string(other.join("b")).unwrap(), "café");
    }

    fn pair() -> (tempfile::TempDir, PathBuf, Duplicate) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let vault = root.join("vault");
        for name in ["a", "b"] {
            fs::write(root.join(name), "same").unwrap();
        }
        let (_, plans) = scan(root, 1, &vault).unwrap();
        (tmp, vault, plans.into_values().next().unwrap())
    }

    #[test]
    fn hard_links_are_not_independent_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(root.join("a"), "same").unwrap();
        fs::hard_link(root.join("a"), root.join("b")).unwrap();
        let (_, plans) = scan(root.clone(), 1, &root.join("vault")).unwrap();
        assert!(plans.is_empty());
    }

    #[test]
    fn replacing_a_candidate_with_identical_bytes_invalidates_the_plan() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        fs::rename(&action.path, action.path.with_extension("old")).unwrap();
        fs::write(&action.path, "same").unwrap();
        assert!(quarantine(&db, &action, &vault).is_err());
        assert!(action.path.exists());
    }

    #[test]
    fn a_new_alias_invalidates_the_plan() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        fs::hard_link(&action.path, action.path.with_extension("alias")).unwrap();
        assert!(quarantine(&db, &action, &vault).is_err());
        assert!(action.path.exists());
    }

    #[test]
    fn database_failure_does_not_strand_the_recovery() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        let result = quarantine(&db, &action, &vault).unwrap();
        let id = result["id"].as_str().unwrap();
        db.execute_batch("CREATE TEMP TRIGGER interrupt_restore BEFORE DELETE ON local_recovery BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(restore(&db, id, &vault, None).is_err());
        assert!(vault.join(id).is_file());
        assert!(!action.path.exists());
        db.execute_batch("DROP TRIGGER interrupt_restore").unwrap();
        restore(&db, id, &vault, None).unwrap();
        assert_eq!(fs::read_to_string(&action.path).unwrap(), "same");
    }

    #[test]
    fn interrupted_restore_can_resume_a_verified_link() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        let result = quarantine(&db, &action, &vault).unwrap();
        let id = result["id"].as_str().unwrap();
        fs::hard_link(vault.join(id), &action.path).unwrap();
        restore(&db, id, &vault, None).unwrap();
        assert!(!vault.join(id).exists());
        assert_eq!(fs::read_to_string(&action.path).unwrap(), "same");
    }

    #[test]
    fn register_failure_leaves_no_running_job() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        db.execute_batch("CREATE TEMP TRIGGER deny_move BEFORE INSERT ON local_recovery BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(quarantine(&db, &action, &vault).is_err());
        assert!(action.path.is_file());
        assert!(action.keep.is_file());
        let state: String = db
            .query_row("SELECT state FROM jobs WHERE kind='clean'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(state, "failed");
    }
    #[test]
    fn an_independent_target_with_identical_content_is_a_collision() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        let result = quarantine(&db, &action, &vault).unwrap();
        let id = result["id"].as_str().unwrap();
        fs::write(&action.path, "same").unwrap();
        assert_eq!(
            restore(&db, id, &vault, None).unwrap_err().code,
            "COLLISION"
        );
        assert!(vault.join(id).is_file());
        assert!(action.path.is_file());
    }
    #[test]
    fn retry_after_commit_failure_keeps_recovery_available() {
        let (_tmp, vault, action) = pair();
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let db = state.db.lock().unwrap();
        let result = quarantine(&db, &action, &vault).unwrap();
        let id = result["id"].as_str().unwrap();
        // Force an actual COMMIT failure, after the target link was created.
        db.execute_batch("CREATE TABLE deferred_failure(id TEXT REFERENCES jobs(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TEMP TRIGGER fail_commit AFTER DELETE ON local_recovery BEGIN
            INSERT INTO deferred_failure VALUES('missing-job');
            END;").unwrap();
        assert!(restore(&db, id, &vault, None).is_err());
        assert!(vault.join(id).is_file());
        db.execute_batch("DROP TRIGGER fail_commit").unwrap();
        restore(&db, id, &vault, None).unwrap();
        assert_eq!(fs::read_to_string(&action.path).unwrap(), "same");
        assert!(!vault.join(id).exists());
    }
}
