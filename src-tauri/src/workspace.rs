//! Shared native boundary for document tools. Only generated artifact IDs enter the worker.
use super::*;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
const ENGINES: &str = include_str!("../../src/engines.json");
const READER: &[&str] = &[
    "txt", "md", "csv", "docx", "pdf", "rtf", "odt", "html", "epub", "jpg", "png", "webp", "tiff",
    "bmp", "heic", "gif",
];
pub(super) fn problem(code: &str) -> DomainError {
    conversion_error(
        code,
        "The operation could not be completed. Check your files and destination.",
    )
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    op: String,
    assets: Vec<FileAsset>,
    destination: String,
    #[serde(default)]
    options: Options,
    #[serde(skip)]
    model: Option<PathBuf>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    page: u16,
    kind: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    value: String,
}
#[derive(Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    form_page: u16,
    proof: bool,
    marks: Vec<Mark>,
    suggest: bool,
    lang: String,
    transcript: String,
    voice_format: String,
    numbered: bool,
    quality: u8,
    speed: u16,
    range: String,
    rotation: u16,
    block_size: u16,
    values: HashMap<String, String>,
    length: u8,
    threshold: u8,
    spaces: bool,
    fold: bool,
    key: String,
    text: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            form_page: 1,
            proof: false,
            marks: vec![],
            suggest: false,
            lang: "eng".into(),
            transcript: "txt".into(),
            voice_format: "wav".into(),
            numbered: false,
            quality: 90,
            speed: 160,
            range: String::new(),
            rotation: 90,
            block_size: 1,
            values: HashMap::new(),
            length: 5,
            threshold: 20,
            spaces: false,
            fold: false,
            key: String::new(),
            text: String::new(),
        }
    }
}
fn worker() -> DomainResult<PathBuf> {
    let path = std::env::current_exe()
        .map_err(|_| problem("DEPENDENCY"))?
        .with_file_name(if cfg!(windows) {
            "docupilot-worker.exe"
        } else {
            "docupilot-worker"
        });
    if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        Ok(path)
    } else {
        Err(problem("DEPENDENCY"))
    }
}
#[cfg(windows)]
pub(super) fn tool_prefix() -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?
        .data_local_dir()
        .join("DocuPilot/engines/v1");
    base.join("ready").is_file().then_some(base)
}
#[cfg(unix)]
fn tool_prefix() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("DOCUPILOT_TOOLS")?);
    if !path.is_absolute() {
        return None;
    }
    path.canonicalize().ok()
}
#[cfg(windows)]
fn tool_path(id: &str) -> Option<PathBuf> {
    let root = tool_prefix()?;
    let path = if id == "ebook-convert" {
        root.join("calibre/ebook-convert.exe")
    } else {
        root.join("bin").join(format!("{id}.exe"))
    };
    if id == "tesseract"
        && !["eng", "spa"].iter().all(|lang| {
            root.join(format!("share/tessdata/{lang}.traineddata"))
                .is_file()
        })
    {
        return None;
    }
    path.is_file().then_some(path)
}
#[cfg(unix)]
fn tool_path(id: &str) -> Option<PathBuf> {
    let system = Path::new("/usr/bin").join(id);
    if system.is_file() {
        return Some(system);
    }
    let path = tool_prefix()?.join("bin").join(id);
    path.is_file().then_some(path)
}
#[tauri::command]
pub(crate) fn detect_adapters() -> DomainResult<Vec<Adapter>> {
    let engines: HashMap<String, Vec<String>> =
        serde_json::from_str(ENGINES).expect("engine matrix");
    let mut names: Vec<_> = engines
        .values()
        .flatten()
        .map(String::as_str)
        .chain(["tesseract"])
        .collect();
    names.sort();
    names.dedup();
    Ok(names
        .into_iter()
        .map(|id| {
            let path = tool_path(id);
            Adapter {
                id: id.into(),
                version: None,
                status: if path.is_some() {
                    "available"
                } else {
                    "requires-installation"
                }
                .into(),
                capabilities: engines
                    .iter()
                    .filter_map(|(op, tools)| tools.iter().any(|s| s == id).then_some(op.clone()))
                    .collect(),
                path: path.map(|p| p.display().to_string()),
                safe_command: "fixed".into(),
                checked_at: now(),
            }
        })
        .collect())
}
fn model_path(state: &AppState) -> Option<PathBuf> {
    let configured = get_settings_from_db(&*state.db.lock().ok()?)
        .ok()?
        .whisper_model;
    let path = if configured.is_empty() {
        tool_prefix()
            .map(|p| p.join("share/ggml-tiny.bin"))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("/usr/share/whisper.cpp/ggml-tiny.bin"))
    } else {
        PathBuf::from(configured)
    };
    if !path.is_absolute() || !path.is_file() || !path.extension()?.eq_ignore_ascii_case("bin") {
        return None;
    }
    path.canonicalize().ok()
}
#[tauri::command]
pub(crate) fn tool_status(state: State<'_, AppState>) -> Vec<String> {
    available_tools(&state, worker().is_ok())
}
fn available_tools(state: &AppState, worker_ready: bool) -> Vec<String> {
    let mut ids = vec![];
    if worker_ready {
        let engines: HashMap<String, Vec<String>> =
            serde_json::from_str(ENGINES).expect("engine matrix");
        for (op, tools) in engines {
            if op == "audio-to-text" && model_path(state).is_none() {
                continue;
            }
            if tools.iter().all(|t| tool_path(t).is_some()) {
                ids.push(op)
            }
        }
        if tool_path("tesseract").is_some() {
            ids.push("ocr".into());
        }
    }
    ids
}
fn normalized(s: &str) -> &str {
    match s {
        "dng" | "nef" | "arw" | "cr2" | "cr3" | "orf" | "raf" | "rw2" => "raw",
        "jpeg" => "jpg",
        "tif" => "tiff",
        "markdown" => "md",
        "htm" => "html",
        "aif" => "aiff",
        "heif" => "heic",
        _ => s,
    }
}
impl Request {
    fn contract(&self) -> DomainResult<String> {
        let n = self.assets.len();
        let opts = &self.options;
        if !(1..=50).contains(&n)
            || !(1..=100).contains(&opts.quality)
            || !(100..=300).contains(&opts.speed)
            || !(1..=30).contains(&opts.length)
            || !matches!(opts.lang.as_str(), "spa" | "eng" | "spa+eng")
            || opts.range.len() > 300
            || !matches!(opts.rotation, 90 | 180 | 270)
            || !(1..=300).contains(&opts.block_size)
            || opts.text.len() > 4_000_000
            || opts.values.len() > 1500
            || opts.values.values().map(String::len).sum::<usize>() > 1_000_000
            || !(1..=300).contains(&opts.form_page)
            || opts.marks.len() > 100
            || opts.marks.iter().map(|m| m.value.len()).sum::<usize>() > 4_000_000
            || (opts.proof && self.op != "fields")
            || (!opts.marks.is_empty() && self.op != "fill" && !opts.proof)
            || opts.marks.iter().any(|m| {
                !(1..=300).contains(&m.page)
                    || m.x < 0.0
                    || m.y < 0.0
                    || m.width <= 0.0
                    || m.height <= 0.0
                    || m.x + m.width > 1.000001
                    || m.y + m.height > 1.000001
                    || !matches!(m.kind.as_str(), "text" | "signature")
            })
            || opts.key.len() > 200
        {
            return Err(problem("LIMIT"));
        }
        let all = |list: &[&str]| {
            self.assets
                .iter()
                .all(|a| list.contains(&normalized(&a.extension)))
        };
        let output = match self.op.as_str() {
            "export-wav" if n == 1 && all(READER) => "wav",
            "export-mp3" if n == 1 && all(READER) => "mp3",
            "speak" if n == 1 && all(READER) => "",
            "read" if n == 1 && all(READER) => "",
            "compare" if n == 2 && all(READER) => "",
            "fields" if n == 1 && all(&["pdf", "png", "jpg"]) => "",
            "fill" if n == 1 && all(&["pdf", "png", "jpg"]) => "pdf",
            "extract" | "rotate" if n == 1 && all(&["pdf"]) => "pdf",
            "split" if n == 1 && all(&["pdf"]) => "zip",
            "images-pdf" if all(&["png", "jpg"]) => "pdf",
            "export-pdf" if n == 1 && all(READER) => "pdf",
            "merge" if n >= 2 && all(&["pdf"]) => "pdf",
            "report-html" if n == 2 && all(READER) => "html",
            "report-pdf" if n == 2 && all(READER) => "pdf",
            "report-csv" if n == 2 && all(&["csv"]) => "csv",
            "export-txt" if n == 1 && all(READER) => "txt",
            "export-md" if n == 1 && all(READER) => "md",
            id if n == 1
                && serde_json::from_str::<Value>(ENGINES)
                    .unwrap()
                    .get(id)
                    .is_some() =>
            {
                let cap = capabilities()?
                    .into_iter()
                    .find(|c| {
                        c.id == id
                            && c.input_formats
                                .iter()
                                .any(|s| s == normalized(&self.assets[0].extension))
                    })
                    .ok_or_else(|| problem("INVALID"))?;
                if matches!(id, "audio-to-text" | "text-to-audio") {
                    let selected = if id == "audio-to-text" {
                        &opts.transcript
                    } else {
                        &opts.voice_format
                    };
                    return cap
                        .output_formats
                        .into_iter()
                        .find(|s| s == selected)
                        .ok_or_else(|| problem("INVALID"));
                }
                return Ok(cap.output_formats[0].clone());
            }
            _ => return Err(problem("INVALID")),
        };
        Ok(output.into())
    }
}
#[cfg(unix)]
fn launch(exe: &Path, dir: &Path, runtime: &ActiveRuntime) -> DomainResult<()> {
    use std::os::unix::process::CommandExt;
    let start = Instant::now();
    let mut cmd = Command::new(exe);
    cmd.arg("--workspace")
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("HOME", dir)
        .env("LANG", "C.UTF-8")
        .env("TMPDIR", dir)
        .current_dir(dir)
        .process_group(0)
        .stdin(fs::File::open(dir.join("request.jsonl")).map_err(|_| problem("IO"))?)
        .stdout(fs::File::create_new(dir.join("response.jsonl")).map_err(|_| problem("IO"))?)
        .stderr(Stdio::null());
    if let Some(prefix) = tool_prefix() {
        cmd.env("DOCUPILOT_TOOLS", prefix);
    }
    // Only async-signal-safe syscalls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            for (resource, bytes) in [
                (libc::RLIMIT_AS, 2_147_483_648),
                (libc::RLIMIT_FSIZE, 1_073_741_824),
            ] {
                if libc::setrlimit(
                    resource,
                    &libc::rlimit {
                        rlim_cur: bytes,
                        rlim_max: bytes,
                    },
                ) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|_| problem("DEPENDENCY"))?;
    loop {
        if runtime.is_cancelled() || start.elapsed() > Duration::from_secs(130) {
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
            return Err(problem(if runtime.is_cancelled() {
                "CANCELLED"
            } else {
                "TIMEOUT"
            }));
        }
        if let Some(status) = child.try_wait().map_err(|_| problem("IO"))? {
            return if status.success() {
                Ok(())
            } else {
                Err(problem("INVALID"))
            };
        }
        thread::sleep(Duration::from_millis(35));
    }
}
#[cfg(windows)]
fn launch(exe: &Path, dir: &Path, runtime: &ActiveRuntime) -> DomainResult<()> {
    use secure_process::*;
    let output = run(
        SecureProcessRequest {
            application: exe.into(),
            arguments: vec![ClosedArg::new("--workspace").unwrap()],
            private_directory: PrivateDirectory::validate(dir).map_err(|_| problem("IO"))?,
            timeout: Duration::from_secs(130),
            pipes: PipePolicy {
                stdin: StdinPolicy::ReadOnlyFile(dir.join("request.jsonl")),
                stdout: OutputPolicy::CreateNewFile(dir.join("response.jsonl")),
                stderr: OutputPolicy::Null,
                aggregate_read_limit: 0,
            },
            process_memory_limit_bytes: 2 * 1024 * 1024 * 1024,
            active_process_limit: WORKSPACE_PROCESSES,
        },
        || runtime.is_cancelled(),
    )
    .map_err(|e| {
        problem(match e {
            SecureProcessError::TimedOut => "TIMEOUT",
            SecureProcessError::Cancelled => "CANCELLED",
            _ => "INVALID",
        })
    })?;
    if output.exit_code != 0 {
        return Err(problem("INVALID"));
    }
    Ok(())
}
fn read_json(path: &Path, max: u64) -> DomainResult<Value> {
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= max)
    {
        return Err(problem("LIMIT"));
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| problem("IO"))?)
        .map_err(|_| problem("INVALID"))
}
fn publish(file: &Path, dest: &Path, stem: &str, ext: &str, number: bool) -> DomainResult<PathBuf> {
    for n in 0..10000 {
        let target = dest.join(if n == 0 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({n}).{ext}")
        });
        match fs::hard_link(file, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !number {
                    return Err(problem("COLLISION"));
                }
            }
            Err(_) => return Err(problem("IO")),
        }
    }
    Err(problem("COLLISION"))
}
fn execute(
    req: &Request,
    output: &str,
    exe: &Path,
    runtime: &ActiveRuntime,
    number: bool,
) -> DomainResult<Value> {
    let dest = if output.is_empty() {
        std::env::temp_dir()
    } else {
        let d = Path::new(&req.destination);
        if !d.is_absolute() || raw_path_is_rejected(d) || !d.is_dir() {
            return Err(problem("DESTINATION"));
        }
        d.canonicalize().map_err(|_| problem("DESTINATION"))?
    };
    let sandbox = tempfile::Builder::new()
        .prefix(".docupilot-")
        .tempdir_in(&dest)
        .map_err(|_| problem("DESTINATION"))?;
    let dir = sandbox.path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|_| problem("IO"))?;
    }
    let mut proofs = vec![];
    let mut inputs = vec![];
    let mut total = 0u64;
    for (i, asset) in req.assets.iter().enumerate() {
        let path = Path::new(&asset.canonical_path);
        let ext = normalized(&asset.extension);
        if runtime.is_cancelled() {
            return Err(problem("CANCELLED"));
        }
        if !path.is_absolute()
            || raw_path_is_rejected(path)
            || path
                .extension()
                .and_then(|x| x.to_str())
                .is_none_or(|x| !x.eq_ignore_ascii_case(&asset.extension))
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == asset.size)
        {
            return Err(problem("SOURCE_REVALIDATION_FAILED"));
        }
        total = total.saturating_add(asset.size);
        if total > 1024 * 1024 * 1024 {
            return Err(problem("LIMIT"));
        }
        let proof = copy_original_to_sandbox(path, &dir.join(format!("in{i}.{ext}")))?;
        if proof.hash != asset.hash {
            return Err(problem("SOURCE_REVALIDATION_FAILED"));
        }
        proofs.push(proof);
        inputs.push(ext);
    }
    let nonce = worker_nonce();
    let mut options = json!(req.options);
    options["hashes"] = json!(req
        .assets
        .iter()
        .map(|a| a.hash.as_str())
        .collect::<Vec<_>>());
    let task = json!({"op":req.op,"model":req.model,"protocolVersion":2,"nonce":nonce,"inputs":inputs,"output":output,"options":options});
    fs::write(dir.join("request.jsonl"), task.to_string()).map_err(|_| problem("IO"))?;
    launch(exe, dir, runtime)?;
    let response = read_json(&dir.join("response.jsonl"), 4096)?;
    if response["nonce"] != nonce {
        return Err(problem("INVALID"));
    }
    match response["code"].as_str() {
        Some("OK") => (),
        Some(
            code @ ("REQUIRED" | "LIMIT" | "KEY" | "DIMENSIONS" | "OCR" | "RANGE" | "PDF_LOCKED"
            | "DEPENDENCY"),
        ) => return Err(problem(code)),
        _ => return Err(problem("INVALID")),
    }
    let mut data = read_json(&dir.join("data.json"), 12_000_000)?;
    for (a, p) in req.assets.iter().zip(&proofs) {
        verify_source_proof(Path::new(&a.canonical_path), p)?
    }
    if !runtime.begin_commit() {
        return Err(problem("CANCELLED"));
    }
    if !output.is_empty() {
        let ext = data["output"].as_str().ok_or_else(|| problem("INVALID"))?;
        if ext != output
            && !(ext == "zip"
                && matches!(
                    req.op.as_str(),
                    "pdf-to-jpg" | "pdf-to-png" | "pdf-to-svg" | "tiff-to-jpg"
                ))
        {
            return Err(problem("INVALID"));
        }
        let file = dir.join(format!("result.{ext}"));
        reject_reparse_point(&file)?;
        sync_publish_file(&file)?;
        let result = analyze_one(&file)?;
        if result.size == 0 || result.safe_metadata["extensionMismatch"] == true {
            return Err(problem("INVALID"));
        }
        if ext == "docx" {
            validate_docx_output(&file)?;
        }
        let stem = Path::new(&req.assets[0].canonical_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| problem("INVALID"))?;
        let suffix = match req.op.as_str() {
            "merge" => "-merged",
            "extract" => "-pages",
            "rotate" => "-rotated",
            "split" => "-parts",
            "images-pdf" => "-album",
            "fill" => "-filled",
            s if s.starts_with("report-") => "-diff",
            s if s.starts_with("export-") => "-text",
            _ => "",
        };
        let target = publish(&file, &dest, &format!("{stem}{suffix}"), ext, number)?;
        data["path"] = json!(target);
        data["hash"] = json!(result.hash);
    }
    Ok(data)
}
pub(super) fn start(db: &Connection, op: &str) -> DomainResult<String> {
    let db = db.unchecked_transaction().map_err(|_| db_error())?;
    let id = Uuid::new_v4().to_string();
    db.execute(
        "INSERT INTO jobs(id,kind,state,created_at,updated_at) VALUES(?1,?2,'running',?3,?3)",
        params![id, op, now()],
    )
    .map_err(|_| db_error())?;
    insert_job_event(&db, &id, "info", "JOB_RUNNING").map_err(|_| db_error())?;
    db.commit().map_err(|_| db_error())?;
    Ok(id)
}
pub(super) fn finish(db: &Connection, id: &str, result: &DomainResult<Value>) -> DomainResult<Job> {
    let tx = db.unchecked_transaction().map_err(|_| db_error())?;
    let (state, code) = match result {
        Ok(data) => {
            if let (Some(path), Some(hash)) = (data["path"].as_str(), data["hash"].as_str()) {
                tx.execute(
                    "INSERT INTO workspace_outputs VALUES(?1,?2,?3)",
                    params![id, path, hash],
                )
                .map_err(|_| db_error())?;
            }
            ("completed", None)
        }
        Err(e) if e.code == "CANCELLED" => ("cancelled", None),
        Err(e) => ("failed", Some(e.code.as_str())),
    };
    tx.execute("UPDATE jobs SET state=?2,updated_at=?3,progress=CASE WHEN ?2='completed' THEN 1 END,error_code=?4,error_message_key=CASE WHEN ?4 IS NOT NULL THEN 'error.conversion' END WHERE id=?1",params![id,state,now(),code]).map_err(|_|db_error())?;
    insert_job_event(
        &tx,
        id,
        if code.is_some() { "error" } else { "info" },
        code.unwrap_or(state),
    )
    .map_err(|_| db_error())?;
    tx.commit().map_err(|_| db_error())?;
    get_job_from_db(db, id)
}
async fn dispatch(mut req: Request, state: &AppState, number: bool) -> DomainResult<Value> {
    let output = req.contract()?;
    if req.op == "audio-to-text" {
        req.model = Some(model_path(state).ok_or_else(|| problem("DEPENDENCY"))?);
    }
    let exe = worker()?;
    let id = {
        let db = state.db.lock().map_err(|_| db_error())?;
        let id = start(&db, &req.op)?;
        if req.op.contains("-to-")
            || matches!(
                req.op.as_str(),
                "merge" | "extract" | "split" | "rotate" | "images-pdf"
            )
        {
            // Only persist replayable conversion parameters. Never persist reader or form data.
            let mut replay = json!(req);
            replay["options"] = json!({"quality":req.options.quality,"lang":req.options.lang,"speed":req.options.speed,"transcript":req.options.transcript,"voiceFormat":req.options.voice_format,"range":req.options.range,"rotation":req.options.rotation,"blockSize":req.options.block_size});
            db.execute(
                "INSERT INTO repeat_conversions VALUES(?1,?2)",
                params![id, replay.to_string()],
            )
            .map_err(|_| db_error())?;
        }
        id
    };
    let rt = Arc::new(ActiveRuntime::new());
    state
        .runtimes
        .lock()
        .map_err(|_| db_error())?
        .insert(id.clone(), rt.clone());
    let task = rt.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || execute(&req, &output, &exe, &task, number))
            .await
            .unwrap_or_else(|_| Err(problem("INVALID")));
    let job = state
        .db
        .lock()
        .map_err(|_| db_error())
        .and_then(|db| finish(&db, &id, &result));
    rt.finish();
    state.runtimes.lock().map_err(|_| db_error())?.remove(&id);
    let mut data = result?;
    data["job"] = json!(job?);
    Ok(data)
}
pub(super) async fn repeat(id: String, state: &AppState) -> DomainResult<Job> {
    let raw: String = state
        .db
        .lock()
        .map_err(|_| db_error())?
        .query_row(
            "SELECT request FROM repeat_conversions WHERE job_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|_| problem("INVALID"))?;
    let request: Request = serde_json::from_str(&raw).map_err(|_| problem("INVALID"))?;
    if !request.op.contains("-to-")
        && !matches!(
            request.op.as_str(),
            "merge" | "extract" | "split" | "rotate" | "images-pdf"
        )
    {
        return Err(problem("INVALID"));
    }
    let data = dispatch(request, state, true).await?;
    serde_json::from_value(data["job"].clone()).map_err(|_| db_error())
}
#[tauri::command]
pub(crate) async fn run_tool(request: Request, state: State<'_, AppState>) -> DomainResult<Value> {
    let policy = get_settings_from_db(&*state.db.lock().map_err(|_| db_error())?)?.naming_policy;
    let number = policy == "number" || (policy == "ask" && request.options.numbered);
    dispatch(request, &state, number).await
}
#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn create_conversion_job(
    request: TxtToDocxRequest,
    state: State<'_, AppState>,
) -> DomainResult<Job> {
    if request.collision != CollisionPolicy::Fail {
        return Err(problem("COLLISION"));
    }
    let data = dispatch(
        Request {
            op: "txt-to-docx".into(),
            destination: request.output_directory,
            assets: vec![request.asset],
            options: Options::default(),
            model: None,
        },
        &state,
        false,
    )
    .await?;
    serde_json::from_value(data["job"].clone()).map_err(|_| db_error())
}
#[tauri::command]
pub(crate) fn classify_drop(path: String) -> bool {
    Path::new(&path).is_dir()
}
#[tauri::command]
pub(crate) fn forget_job(id: String, state: State<'_, AppState>) -> DomainResult<()> {
    let db = state.db.lock().map_err(|_| db_error())?;
    if db.execute("DELETE FROM jobs WHERE id=?1 AND state IN ('completed','failed','cancelled','rolled_back') AND NOT EXISTS(SELECT 1 FROM rename_batches WHERE id=?1) AND NOT EXISTS(SELECT 1 FROM local_recovery WHERE id=?1) AND NOT EXISTS(SELECT 1 FROM conversion_journal WHERE job_id=?1 AND state!='published')",[id]).map_err(|_|db_error())?!=1{return Err(problem("RECOVERY"))}
    Ok(())
}
#[tauri::command]
pub(crate) fn show_output(
    job_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    let record = state
        .db
        .lock()
        .map_err(|_| db_error())?
        .query_row(
            "SELECT path,hash FROM workspace_outputs WHERE job_id=?1",
            [&job_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|_| db_error())?;
    if let Some((path, hash)) = record {
        let file = Path::new(&path);
        reject_reparse_point(file)?;
        if sha256_path(file)? != hash {
            return Err(problem("INVALID"));
        }
        return app
            .opener()
            .open_path(
                file.parent()
                    .ok_or_else(|| problem("IO"))?
                    .to_string_lossy(),
                None::<&str>,
            )
            .map_err(|_| problem("IO"));
    }
    #[cfg(windows)]
    return super::open_job_output_directory(job_id, app, state);
    #[cfg(not(windows))]
    Err(problem("IO"))
}
#[cfg(not(windows))]
#[tauri::command]
pub(crate) fn open_job_output_directory(
    job_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> DomainResult<()> {
    show_output(job_id, app, state)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_options_use_the_same_wire_format_as_the_ui() {
        let opts: Options =
            serde_json::from_value(json!({"voiceFormat":"mp3","transcript":"vtt","numbered":true}))
                .unwrap();
        assert_eq!(opts.voice_format, "mp3");
        assert_eq!(json!(opts)["voiceFormat"], "mp3");
        assert!(serde_json::from_value::<Options>(json!({"model":"forbidden"})).is_err());
    }
    #[test]
    fn bundled_round_trip_and_collision() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join(if cfg!(windows) {
            "binaries/docupilot-worker-x86_64-pc-windows-msvc.exe"
        } else {
            "binaries/docupilot-worker-x86_64-unknown-linux-gnu"
        });
        let source = dir.path().join("texto ñ.txt");
        fs::write(&source, "¡Hola, mundo!\nUna prueba.").unwrap();
        let mut req = Request {
            op: "txt-to-pdf".into(),
            assets: vec![analyze_one(&source).unwrap()],
            destination: dir.path().display().to_string(),
            options: Options::default(),
            model: None,
        };
        for op in ["txt-to-docx", "txt-to-pdf", "txt-to-pdf"] {
            req.op = op.into();
            let v = execute(
                &req,
                &req.contract().unwrap(),
                &exe,
                &ActiveRuntime::new(),
                true,
            )
            .unwrap();
            assert!(Path::new(v["path"].as_str().unwrap()).exists());
        }
        req.op = "read".into();
        req.assets = vec![analyze_one(&source.with_file_name("texto ñ (1).pdf")).unwrap()];
        let v = execute(
            &req,
            &req.contract().unwrap(),
            &exe,
            &ActiveRuntime::new(),
            true,
        )
        .unwrap();
        assert!(v["pages"][0].as_str().unwrap().contains("¡Hola, mundo!"));
        assert_eq!(
            fs::read_to_string(source).unwrap(),
            "¡Hola, mundo!\nUna prueba."
        );
    }
    #[cfg(windows)]
    #[test]
    fn installed_windows_conversions() {
        // Local developers can run the existing offline tests without the CI fixture tree.
        let Some(root) = std::env::var_os("DOCUPILOT_TEST_WINDOWS_ROOT").map(PathBuf::from) else {
            assert!(
                std::env::var_os("GITHUB_ACTIONS").is_none(),
                "Missing fixture directory"
            );
            return;
        };
        let exe = root.join("app/docupilot-worker.exe");
        let state = AppState::new(Path::new(":memory:")).unwrap();
        let available = available_tools(&state, exe.is_file());
        let caps = capabilities().unwrap();
        assert_eq!(caps.len(), 50);
        assert!(available.iter().any(|id| id == "ocr"));
        let run = |op: &str, source: &Path, options: Options| {
            let request = Request {
                op: op.to_owned(),
                assets: vec![analyze_one(source).unwrap()],
                destination: source.parent().unwrap().display().to_string(),
                options,
                model: if op == "audio-to-text" {
                    model_path(&state)
                } else {
                    None
                },
            };
            let input = fs::read(source).unwrap();
            let result = execute(
                &request,
                &request.contract().unwrap(),
                &exe,
                &ActiveRuntime::new(),
                true,
            )
            .unwrap_or_else(|err| panic!("Windows {op}: {err:?}"));
            assert_eq!(fs::read(source).unwrap(), input);
            if let Some(path) = result["path"].as_str() {
                assert!(fs::metadata(path).unwrap().len() > 0);
            }
            result
        };
        for cap in &caps {
            assert!(available.contains(&cap.id), "Missing {}", cap.id);
            let path = root
                .join(&cap.id)
                .join(format!("Prueba ñ.{}", cap.input_formats[0]));
            let result = run(&cap.id, &path, Options::default());
            let output = result["path"].as_str().unwrap();
            if cap.id == "audio-to-text" {
                assert!(fs::read_to_string(output)
                    .unwrap()
                    .to_lowercase()
                    .contains("test"));
                for ext in ["srt", "vtt"] {
                    let subs = run(
                        &cap.id,
                        &path,
                        Options {
                            transcript: ext.into(),
                            ..Options::default()
                        },
                    );
                    assert!(fs::read_to_string(subs["path"].as_str().unwrap())
                        .unwrap()
                        .contains("-->"));
                }
            }
            println!("Windows OK {}", cap.id);
        }
        for (file, lang) in [("scan.png", "spa"), ("scan.pdf", "spa+eng")] {
            let input = root.join(file);
            let read = run(
                "read",
                &input,
                Options {
                    lang: lang.to_owned(),
                    ..Options::default()
                },
            );
            assert!(read["pages"][0].as_str().unwrap().contains("2026"));
            let scan = run(
                "fields",
                &input,
                Options {
                    suggest: true,
                    ..Options::default()
                },
            );
            assert!(scan["preview"].is_string());
            assert!(!scan["suggestions"].as_array().unwrap().is_empty());
        }
        let text = root.join("text-to-audio/Prueba ñ.txt");
        assert!(run(
            "speak",
            &text,
            Options {
                text: "Hola mundo".into(),
                lang: "spa".into(),
                ..Options::default()
            }
        )["audio"]
            .is_string());
        run(
            "text-to-audio",
            &text,
            Options {
                voice_format: "mp3".into(),
                lang: "spa".into(),
                ..Options::default()
            },
        );
        println!("50 conversions, subtitles, OCR, scanned forms and Spanish voice OK");
    }
}

#[tauri::command]
pub(crate) async fn install_engines(app: AppHandle) -> DomainResult<()> {
    #[cfg(not(windows))]
    {
        let _ = app;
        Err(problem("DEPENDENCY"))
    }
    #[cfg(windows)]
    {
        use std::io::{BufRead, BufReader};
        use std::os::windows::process::CommandExt;
        use tauri::Emitter;
        static INSTALL_LOCK: Mutex<()> = Mutex::new(());
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = INSTALL_LOCK.try_lock().map_err(|_| problem("BUSY"))?;
            let installer = app
                .path()
                .resource_dir()
                .map_err(|_| problem("DEPENDENCY"))?
                .join("docupilot-engines.exe");
            reject_reparse_point(&installer)?;
            let mut child = Command::new(&installer)
                .arg("--install")
                .creation_flags(CREATE_NO_WINDOW)
                .current_dir(installer.parent().unwrap())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| problem("DEPENDENCY"))?;
            for line in BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
            {
                let _ = app.emit("engine-progress", line);
            }
            if !child.wait().map_err(|_| problem("IO"))?.success() || tool_prefix().is_none() {
                return Err(problem("DEPENDENCY"));
            }
            Ok(())
        })
        .await
        .map_err(|_| problem("IO"))?
    }
}
