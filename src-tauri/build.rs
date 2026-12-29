fn main() {
    tauri_build::build();
    // Cargo's split build directories can put Tauri's copy under build/ instead
    // of next to the application. Keep the installed sibling layout for dev too.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let target = std::env::var("TARGET").unwrap();
    let suffix = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    if let Some(build) = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
    {
        let source = format!("binaries/docupilot-worker-{target}{suffix}");
        println!("cargo:rerun-if-changed={source}");
        let path = build
            .parent()
            .unwrap()
            .join(format!("docupilot-worker{suffix}"));
        if !path.exists() || std::fs::read(&source).unwrap() != std::fs::read(&path).unwrap() {
            std::fs::copy(source, path).expect("copy DocuPilot worker");
        }
    }
}
