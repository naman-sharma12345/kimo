//! Test-only native process fixture; NOT a speech recognizer. Echoes the
//! exact caller arguments into a log and returns an explicitly configured
//! whisper.cpp-shaped response. Compile with the same native rustc as tests,
//! so the production sidecar spawning path is exercised even on Windows.
use std::{env, fs, io::Write, path::PathBuf};

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let read = |key: &str| args.windows(2).find(|p| p[0] == key).map(|p| p[1].clone());
    let out = PathBuf::from(read("-of").expect("whisper fixture needs output base"));
    let lang = read("-l")
        .expect("whisper fixture needs language")
        .into_string()
        .expect("language is UTF-8");
    let own = env::current_exe().expect("fixture executable");
    let lang = if lang == "auto" {
        fs::read_to_string(own.with_extension("auto-lang"))
            .expect("configured auto language")
            .trim()
            .to_owned()
    } else {
        lang
    };
    assert!(
        !lang.is_empty() && lang.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-'),
        "unsafe fixture language"
    );
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(own.with_extension("args"))
        .expect("fixture argument log");
    let printed = args
        .iter()
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    writeln!(log, "{printed}").expect("write fixture argument log");
    let response =
        fs::read_to_string(own.with_extension("response")).expect("configured whisper response");
    assert!(
        response.contains("__LANG__"),
        "fixture response missing language placeholder"
    );
    fs::write(
        out.with_extension("json"),
        response.replace("__LANG__", &lang),
    )
    .expect("write whisper fixture JSON");
}
