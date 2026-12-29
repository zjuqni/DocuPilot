//! Explicit file selection, read-only previews and journaled, reversible moves.
use super::*;
use serde_json::{json, Value};
use workspace::problem;

#[derive(Default)]
pub(super) struct Pending {
    plan: Mutex<Option<Plan>>,
    lock: Arc<Mutex<()>>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    source: PathBuf,
    destination: PathBuf,
    stage: PathBuf,
    proof: SourceProof,
}
struct Plan {
    token: String,
    entries: Vec<Entry>,
}

fn occupied(path: &Path) -> DomainResult<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(problem("IO")),
    }
}
fn clean_component(name: &str) -> DomainResult<()> {
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
    {
        return Err(problem("TEMPLATE"));
    }
    Ok(())
}
fn category(ext: &str) -> &'static str {
    match ext {
        "pdf" | "doc" | "docx" | "rtf" | "epub" | "odt" | "md" | "txt" | "html" | "ppt"
        | "pptx" | "xls" | "xlsx" | "csv" => "Documentos",
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "svg" | "gif" | "tiff" | "heic" | "dng" => {
            "Imagenes"
        }
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" => "Audio",
        "avi" | "mp4" | "mkv" | "webm" | "mov" => "Video",
        "zip" | "gz" | "rar" | "7z" | "tar" | "zst" => "Comprimidos",
        _ => "Otros",
    }
}
fn destination(
    source: &Path,
    pattern: &str,
    group: &str,
    index: usize,
    modified: SystemTime,
) -> DomainResult<PathBuf> {
    let base = source.parent().ok_or_else(|| problem("INVALID"))?;
    let name = source
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or_else(|| problem("TEMPLATE"))?;
    let ext = source.extension().and_then(|v| v.to_str()).unwrap_or("");
    let lower = ext.to_lowercase();
    let kind = category(&lower);
    let date = chrono::DateTime::<chrono::Local>::from(modified);
    let year = date.format("%Y").to_string();
    let month = date.format("%m").to_string();
    let folder = match group {
        "none" => base.to_owned(),
        "type" => base.join(kind),
        "year" => base.join(&year),
        "month" => base.join(format!("{year}-{month}")),
        "ext" => {
            let label = if lower.is_empty() { "Otros" } else { &lower };
            clean_component(label)?;
            base.join(label)
        }
        _ => return Err(problem("TEMPLATE")),
    };
    let mut output = String::new();
    let mut rest = pattern;
    while let Some((literal, tail)) = rest.split_once('{') {
        if literal.contains('}') {
            return Err(problem("TEMPLATE"));
        }
        output.push_str(literal);
        let (var, tail) = tail.split_once('}').ok_or_else(|| problem("TEMPLATE"))?;
        match var {
            "name" => output.push_str(name),
            "ext" => output.push_str(ext),
            "year" => output.push_str(&year),
            "month" => output.push_str(&month),
            "date" => output.push_str(&date.format("%Y-%m-%d").to_string()),
            "counter" => output.push_str(&format!("{index:03}")),
            "type" => output.push_str(kind),
            _ => return Err(problem("TEMPLATE")),
        }
        rest = tail;
    }
    if rest.contains('}') {
        return Err(problem("TEMPLATE"));
    }
    output.push_str(rest);
    clean_component(&output)?;
    if !ext.is_empty() {
        output.push('.');
        output.push_str(ext)
    }
    clean_component(&output)?;
    Ok(folder.join(output))
}
fn directory(path: &Path) -> DomainResult<()> {
    if !path.is_dir() || path.canonicalize().ok().as_deref() != Some(path) {
        return Err(problem("DESTINATION"));
    }
    Ok(())
}
fn preview(paths: Vec<PathBuf>, pattern: &str, group: &str) -> DomainResult<(Value, Option<Plan>)> {
    if !(1..=500).contains(&paths.len()) || pattern.len() > 200 {
        return Err(problem("LIMIT"));
    }
    let private = directories::ProjectDirs::from("com", "DocuPilot", "DocuPilot")
        .ok_or_else(|| problem("IO"))?;
    let private = private
        .data_local_dir()
        .canonicalize()
        .unwrap_or_else(|_| private.data_local_dir().to_owned());
    let token = Uuid::new_v4().to_string();
    let mut sources = HashSet::new();
    let mut targets = HashMap::new();
    let mut entries = vec![];
    for (i, path) in paths.into_iter().enumerate() {
        if !path.is_absolute()
            || raw_path_is_rejected(&path)
            || !path.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            return Err(problem("INVALID"));
        }
        let source = path.canonicalize().map_err(|_| problem("INVALID"))?;
        if source.starts_with(&private)
            || !sources.insert(source.clone())
            || source
                .file_name()
                .is_none_or(|v| v.to_string_lossy().starts_with(".docupilot-"))
        {
            return Err(problem("INVALID"));
        }
        let proof = source_proof_from_path(&source)?;
        let destination = destination(&source, pattern, group, i + 1, proof.snapshot.modified)?;
        let parent = destination.parent().unwrap();
        if occupied(parent)? {
            directory(parent)?;
        }
        *targets
            .entry(destination.to_string_lossy().to_lowercase())
            .or_insert(0usize) += 1;
        let stage = source.with_file_name(format!(".docupilot-{token}-{i}"));
        entries.push(Entry {
            source,
            destination,
            stage,
            proof,
        });
    }
    let mut rows = vec![];
    let mut conflicts = false;
    for e in &entries {
        let conflict = targets[&e.destination.to_string_lossy().to_lowercase()] > 1
            || (occupied(&e.destination)? && !sources.contains(&e.destination));
        conflicts |= conflict;
        rows.push(json!({"source":e.source,"destination":e.destination,"conflict":conflict,"size":e.proof.snapshot.size}));
    }
    entries.retain(|e| e.source != e.destination);
    let changes = entries.len();
    let plan = (!conflicts && changes > 0).then_some(Plan { token, entries });
    Ok((
        json!({"rows":rows,"changes":changes,"token":plan.as_ref().map(|p|&p.token)}),
        plan,
    ))
}
#[tauri::command]
pub(super) async fn preview_names(
    paths: Vec<PathBuf>,
    pattern: String,
    group: String,
    pending: State<'_, Pending>,
) -> DomainResult<Value> {
    *pending.plan.lock().map_err(|_| db_error())? = None;
    let (result, plan) =
        tauri::async_runtime::spawn_blocking(move || preview(paths, &pattern, &group))
            .await
            .map_err(|_| problem("IO"))??;
    *pending.plan.lock().map_err(|_| db_error())? = plan;
    Ok(result)
}

fn validate(path: &Path, proof: &SourceProof) -> DomainResult<()> {
    if path.canonicalize().ok().as_deref() != Some(path) {
        return Err(problem("SOURCE_REVALIDATION_FAILED"));
    }
    verify_source_proof(path, proof).map_err(|_| problem("SOURCE_REVALIDATION_FAILED"))
}

// Never let a newly created destination be replaced between preflight and commit.
#[cfg(target_os = "linux")]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let a = CString::new(from.as_os_str().as_bytes())?;
    let b = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: a and b are valid, NUL-terminated strings throughout the call.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (a, b) = (wide(from), wide(to));
    // The default flags disallow replacement and cross-volume copies.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
fn rename_new(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
fn transfer(from: &Path, to: &Path, proof: &SourceProof) -> DomainResult<()> {
    directory(to.parent().ok_or_else(|| problem("DESTINATION"))?)?;
    validate(from, proof)?;
    rename_new(from, to).map_err(|e| {
        problem(if e.kind() == std::io::ErrorKind::AlreadyExists {
            "COLLISION"
        } else {
            "DESTINATION"
        })
    })?;
    validate(to, proof)
}

type Db = Mutex<Connection>;
fn set_phase(db: &Db, id: &str, phase: &str) -> DomainResult<()> {
    let conn = db.lock().map_err(|_| db_error())?;
    if conn
        .execute(
            "UPDATE rename_batches SET phase=?2 WHERE id=?1",
            params![id, phase],
        )
        .map_err(|_| db_error())?
        != 1
    {
        return Err(db_error());
    }
    Ok(())
}

fn apply(db: &Db, plan: Plan) -> DomainResult<()> {
    let entries = plan.entries;
    let sources: HashSet<_> = entries.iter().map(|e| &e.source).collect();
    // The entire preview must still be valid. No writes during preflight.
    for e in &entries {
        validate(&e.source, &e.proof)?;
        if occupied(&e.stage)? || (!sources.contains(&e.destination) && occupied(&e.destination)?) {
            return Err(problem("COLLISION"));
        }
        let dir = e.destination.parent().unwrap();
        if occupied(dir)? {
            directory(dir)?
        }
    }
    let serialized = serde_json::to_string(&entries).map_err(|_| db_error())?;
    let id = {
        let conn = db.lock().map_err(|_| db_error())?;
        let tx = conn.unchecked_transaction().map_err(|_| db_error())?;
        let id = Uuid::new_v4().to_string();
        let created = now();
        tx.execute("INSERT INTO jobs(id,kind,state,created_at,updated_at) VALUES(?1,'organize','running',?2,?2)",params![id,created]).map_err(|_|db_error())?;
        insert_job_event(&tx, &id, "info", "JOB_RUNNING").map_err(|_| db_error())?;
        tx.execute(
            "INSERT INTO rename_batches VALUES(?1,?2,'staging',?3)",
            params![id, created, serialized],
        )
        .map_err(|_| db_error())?;
        tx.commit().map_err(|_| db_error())?;
        id
    };
    let result = (|| -> DomainResult<Value> {
        for e in &entries {
            let dir = e.destination.parent().unwrap();
            if !occupied(dir)? {
                directory(dir.parent().ok_or_else(|| problem("INVALID"))?)?;
                fs::create_dir(dir).map_err(|_| problem("DESTINATION"))?;
            }
            directory(dir)?;
        }
        for e in &entries {
            transfer(&e.source, &e.stage, &e.proof)?
        }
        set_phase(db, &id, "publishing")?;
        for e in &entries {
            transfer(&e.stage, &e.destination, &e.proof)?
        }
        set_phase(db, &id, "applied")?;
        Ok(Value::Null)
    })();
    workspace::finish(&*db.lock().map_err(|_| db_error())?, &id, &result)?;
    if let Err(error) = result {
        undo(db, &id).map_err(|_| problem("BATCH_RECOVERY"))?;
        return Err(error);
    }
    Ok(())
}

// Each journal phase has only two possible locations for a file. A crash
// between the filesystem rename and a phase change can be retried safely.
fn undo(db: &Db, id: &str) -> DomainResult<()> {
    let (phase, raw): (String, String) = db
        .lock()
        .map_err(|_| db_error())?
        .query_row(
            "SELECT phase,entries FROM rename_batches WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| problem("INVALID"))?;
    let entries: Vec<Entry> = serde_json::from_str(&raw).map_err(|_| db_error())?;
    let published = matches!(phase.as_str(), "applied" | "publishing" | "returning");
    let mut remaining = HashSet::new();
    for e in &entries {
        let staged = occupied(&e.stage)?;
        if staged && phase == "applied" {
            return Err(problem("COLLISION"));
        }
        let current = if staged {
            &e.stage
        } else if published {
            &e.destination
        } else {
            &e.source
        };
        validate(current, &e.proof)?;
        remaining.insert(current);
    }
    for e in &entries {
        if !remaining.contains(&e.source) && occupied(&e.source)? {
            return Err(problem("COLLISION"));
        }
    }
    if published {
        set_phase(db, id, "returning")?;
        for e in &entries {
            if remaining.contains(&e.destination) {
                transfer(&e.destination, &e.stage, &e.proof)?
            }
        }
    }
    set_phase(db, id, "restoring")?;
    for e in &entries {
        if occupied(&e.stage)? {
            transfer(&e.stage, &e.source, &e.proof)?
        } else {
            validate(&e.source, &e.proof)?
        }
    }
    let conn = db.lock().map_err(|_| db_error())?;
    let tx = conn.unchecked_transaction().map_err(|_| db_error())?;
    tx.execute("DELETE FROM rename_batches WHERE id=?1", [id])
        .map_err(|_| db_error())?;
    tx.execute("UPDATE jobs SET state='rolled_back',updated_at=?2,error_code=NULL,error_message_key=NULL WHERE id=?1",params![id,now()]).map_err(|_|db_error())?;
    insert_job_event(&tx, id, "info", "NAMES_RESTORED").map_err(|_| db_error())?;
    tx.commit().map_err(|_| db_error())
}
#[tauri::command]
pub(super) async fn apply_names(
    token: String,
    pending: State<'_, Pending>,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let plan = pending
        .plan
        .lock()
        .map_err(|_| db_error())?
        .take_if(|p| p.token == token)
        .ok_or_else(|| problem("STALE_PLAN"))?;
    let db = state.db.clone();
    let lock = pending.lock.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().map_err(|_| db_error())?;
        apply(&db, plan)
    })
    .await
    .map_err(|_| db_error())?
}
#[tauri::command]
pub(super) async fn undo_names(
    id: String,
    pending: State<'_, Pending>,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let db = state.db.clone();
    let lock = pending.lock.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().map_err(|_| db_error())?;
        undo(&db, &id)
    })
    .await
    .map_err(|_| db_error())?
}
#[tauri::command]
pub(super) fn name_batches(state: State<'_, AppState>) -> DomainResult<Vec<Value>> {
    let conn = state.db.lock().map_err(|_| db_error())?;
    let mut stmt = conn
        .prepare("SELECT id,created_at,phase,entries FROM rename_batches ORDER BY created_at DESC")
        .map_err(|_| db_error())?;
    let mut rows = stmt.query([]).map_err(|_| db_error())?;
    let mut batches = vec![];
    while let Some(r) = rows.next().map_err(|_| db_error())? {
        let raw: String = r.get(3).map_err(|_| db_error())?;
        let entries: Vec<Entry> = serde_json::from_str(&raw).map_err(|_| db_error())?;
        let paths:Vec<_>=entries.iter().map(|e| json!({"source":e.source,"destination":e.destination,"size":e.proof.snapshot.size})).collect();
        batches.push(json!({"id":r.get::<_,String>(0).map_err(|_|db_error())?,"date":r.get::<_,String>(1).map_err(|_|db_error())?,"phase":r.get::<_,String>(2).map_err(|_|db_error())?,"rows":paths}))
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, Vec<PathBuf>, AppState) {
        let tmp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["002.txt", "001.txt"]
            .iter()
            .map(|n| tmp.path().canonicalize().unwrap().join(n))
            .collect();
        fs::write(&paths[0], "uno").unwrap();
        fs::write(&paths[1], "dos").unwrap();
        (tmp, paths, AppState::new(Path::new(":memory:")).unwrap())
    }
    fn id(db: &Db) -> String {
        db.lock()
            .unwrap()
            .query_row("SELECT id FROM rename_batches", [], |r| r.get(0))
            .unwrap()
    }
    #[test]
    fn cyclic_names_survive_apply_and_undo() {
        let (_tmp, paths, state) = setup();
        let (_, plan) = preview(paths.clone(), "{counter}", "none").unwrap();
        apply(&state.db, plan.unwrap()).unwrap();
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "dos");
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "uno");
        undo(&state.db, &id(&state.db)).unwrap();
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "uno");
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "dos");
    }
    #[test]
    fn no_writes_during_preview_and_undo_after_restart() {
        let (tmp, paths, _) = setup();
        let db_path = tmp.path().join("history.db");
        let (_, plan) = preview(
            paths.clone(),
            "{type}-{date}-{year}-{month}-{counter}-{name}-{ext}",
            "ext",
        )
        .unwrap();
        let plan = plan.unwrap();
        let target = plan.entries[0].destination.clone();
        assert!(target.to_str().unwrap().ends_with("001-002-txt.txt"));
        assert!(!target.parent().unwrap().exists());
        apply(&AppState::new(&db_path).unwrap().db, plan).unwrap();
        let state = AppState::new(&db_path).unwrap();
        fs::write(&paths[0], "occupied").unwrap();
        assert!(undo(&state.db, &id(&state.db)).is_err());
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "occupied");
        assert_eq!(fs::read_to_string(&target).unwrap(), "uno");
        fs::remove_file(&paths[0]).unwrap();
        undo(&state.db, &id(&state.db)).unwrap();
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "uno");
    }
    #[test]
    fn preview_blocks_conflicts_traversal_and_unknown_variables() {
        let (_tmp, paths, _) = setup();
        for pattern in ["../{name}", "{x}", "{name}/folder", "{name", "a}"] {
            assert!(preview(paths.clone(), pattern, "none").is_err());
        }
        let (rows, plan) = preview(paths.clone(), "same", "none").unwrap();
        assert!(plan.is_none());
        assert_eq!(rows["rows"][1]["conflict"], true);
        let (_, plan) = preview(vec![paths[0].clone()], "001", "none").unwrap();
        assert!(plan.is_none());
    }
    #[test]
    fn changed_or_replaced_files_block_the_entire_plan() {
        let (_tmp, paths, state) = setup();
        let (_, plan) = preview(paths.clone(), "new-{counter}", "none").unwrap();
        fs::rename(&paths[1], paths[1].with_extension("previous")).unwrap();
        fs::write(&paths[1], "dos").unwrap();
        assert!(apply(&state.db, plan.unwrap()).is_err());
        assert!(paths.iter().all(|p| p.exists()));
        let (_, plan) = preview(paths.clone(), "new-{counter}", "none").unwrap();
        let plan = plan.unwrap();
        let target = plan.entries[1].destination.clone();
        fs::write(&target, "collision").unwrap();
        assert!(apply(&state.db, plan).is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "collision");
        assert!(paths.iter().all(|p| p.exists()));
    }
    #[test]
    fn interrupted_publish_is_reversible_with_staged_files() {
        let (_tmp, paths, state) = setup();
        let plan = preview(paths.clone(), "{counter}", "none")
            .unwrap()
            .1
            .unwrap();
        let id = workspace::start(&state.db.lock().unwrap(), "organize").unwrap();
        state
            .db
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO rename_batches VALUES(?1,?2,'publishing',?3)",
                params![id, now(), serde_json::to_string(&plan.entries).unwrap()],
            )
            .unwrap();
        for e in &plan.entries {
            transfer(&e.source, &e.stage, &e.proof).unwrap()
        }
        let e = &plan.entries[0];
        transfer(&e.stage, &e.destination, &e.proof).unwrap();
        undo(&state.db, &id).unwrap();
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "uno");
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "dos");
    }
    #[test]
    fn journal_failure_never_starts_a_move() {
        let (_tmp, paths, state) = setup();
        let plan = preview(paths.clone(), "new-{counter}", "none")
            .unwrap()
            .1
            .unwrap();
        state.db.lock().unwrap().execute_batch("CREATE TRIGGER fail BEFORE INSERT ON rename_batches BEGIN SELECT RAISE(ABORT,'fail'); END;").unwrap();
        assert!(apply(&state.db, plan).is_err());
        assert_eq!(
            state
                .db
                .lock()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get::<_, usize>(0))
                .unwrap(),
            0
        );
        assert!(paths.iter().all(|p| p.exists()));
    }
}
