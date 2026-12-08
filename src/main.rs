//! printer-sharing — multicall CLI over system backend(s).
use std::env;
use std::ffi::OsString;
use std::process::ExitCode;

const B0: &[&str] = &["lpadmin"];
const B1: &[&str] = &["lpinfo"];
const B2: &[&str] = &["cupsaccept"];
const B3: &[&str] = &["cupsenable"];
const B4: &[&str] = &["lpadmin", "lpinfo", "cupsaccept", "cupsenable"];
const MAP: &[(&str, &[&str])] = &[
    ("admin", B0),
    ("info", B1),
    ("accept", B2),
    ("enable", B3),
    ("*", B4),
];

fn try_run(backends: &[&str], args: &[OsString]) -> ExitCode {
    for b in backends {
        match printer_sharing::run_backend(b, args) {
            Ok(Some(st)) => return ExitCode::from(if st.success() { 0 } else { 1 }),
            Ok(None) => continue,
            Err(e) => {
                eprintln!("printer-sharing: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    eprintln!(
        "printer-sharing: no backend found (tried: {})",
        backends.join(", ")
    );
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let argv0 = env::args().next().unwrap_or_default();
    let base = std::path::Path::new(&argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut args: Vec<OsString> = env::args_os().skip(1).collect();
    if MAP.iter().any(|(c, _)| *c == base) {
        let backends: &[&str] = MAP
            .iter()
            .find(|(c, _)| *c == base)
            .map(|(_, b)| *b)
            .unwrap_or(&[]);
        return try_run(backends, &args);
    }
    if !args.is_empty() {
        let first = args[0].to_string_lossy().to_string();
        if let Some((_, backends)) = MAP.iter().find(|(c, _)| *c == first) {
            args.remove(0);
            return try_run(backends, &args);
        }
    }
    let backends: &[&str] = MAP
        .iter()
        .find(|(c, _)| *c == "*")
        .map(|(_, b)| *b)
        .unwrap_or(&[]);
    if backends.is_empty() {
        eprintln!("usage: printer-sharing <command> [args]");
        return ExitCode::from(2);
    }
    try_run(backends, &args)
}
