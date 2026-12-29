use std::{env, fs, path::Path, process, thread, time::Duration};

fn main() {
    if env::args().nth(1).as_deref() != Some("--docupilot-provider-handshake") {
        process::exit(64);
    }
    let executable = env::current_exe().expect("fixture executable");
    let name = executable
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if name.contains("nonzero") {
        eprintln!("synthetic failure");
        process::exit(7);
    }
    if name.contains("timeout") {
        thread::sleep(Duration::from_secs(5));
    }
    if name.contains("oversize") {
        println!("{}", "x".repeat(16 * 1024));
        return;
    }
    if name.contains("malformed") {
        println!("{{not json");
        return;
    }
    if name.contains("extra") {
        println!("{{\"protocolVersion\":1,\"providerId\":\"fixture\",\"providerVersion\":\"1.0.0\",\"capabilities\":[\"pdf-to-docx\"],\"licenseBasis\":\"Apache-2.0\",\"extra\":true}}");
        return;
    }
    if name.contains("unsupported") {
        println!("{{\"protocolVersion\":1,\"providerId\":\"fixture\",\"providerVersion\":\"1.0.0\",\"capabilities\":[\"shell\"],\"licenseBasis\":\"Apache-2.0\"}}");
        return;
    }
    if name.contains("empty-license") {
        println!("{{\"protocolVersion\":1,\"providerId\":\"fixture\",\"providerVersion\":\"1.0.0\",\"capabilities\":[\"pdf-to-docx\"],\"licenseBasis\":\"\"}}");
        return;
    }
    let version = if name.contains("mutable") {
        fs::read_to_string(
            executable
                .parent()
                .unwrap_or(Path::new("."))
                .join("fixture-mode"),
        )
        .unwrap_or_else(|_| "1.0.0".into())
        .trim()
        .to_owned()
    } else {
        "1.0.0".into()
    };
    println!("{{\"protocolVersion\":1,\"providerId\":\"fixture\",\"providerVersion\":\"{version}\",\"capabilities\":[\"pdf-to-docx\"],\"licenseBasis\":\"Apache-2.0\"}}");
}
