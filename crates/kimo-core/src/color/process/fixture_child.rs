//! Standalone, std-only process test fixture. Compiled once per test binary,
//! not part of the production engine. Writes binary pipes without shell
//! translation and can deliberately retain them in a real descendant.
use std::{
    io::{self, Read, Write},
    path::Path,
    process::{self, Command, Stdio},
    thread,
    time::Duration,
};
fn mark(path: &Path, pid: u32) {
    std::fs::write(path, pid.to_string()).unwrap();
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next().unwrap();
    match mode.to_str().unwrap() {
        "print" => {
            let text = args.next().unwrap();
            io::stdout()
                .write_all(text.to_str().unwrap().as_bytes())
                .unwrap();
        }
        "success" => {}
        "fail" => process::exit(7),
        "sleep" => {
            if let Some(p) = args.next() {
                mark(Path::new(&p), process::id());
            }
            thread::sleep(Duration::from_secs(30));
        }
        "print-sleep" => {
            io::stdout().write_all(b"abcd").unwrap();
            io::stdout().flush().unwrap();
            thread::sleep(Duration::from_secs(30));
        }
        "print-fail" => {
            io::stdout().write_all(b"abcd").unwrap();
            io::stdout().flush().unwrap();
            process::exit(7);
        }
        "diagnostic" => {
            io::stderr()
                .write_all(args.next().unwrap().to_str().unwrap().as_bytes())
                .unwrap();
            process::exit(7);
        }
        "blocked-exit" => {
            thread::sleep(Duration::from_millis(60));
            io::stderr().write_all(b"blocked writer exit").unwrap();
            process::exit(9);
        }
        "tail" => {
            io::stderr().write_all(&[0; 20000]).unwrap();
            io::stderr()
                .write_all(args.next().unwrap().to_str().unwrap().as_bytes())
                .unwrap();
            process::exit(7);
        }
        "copy" => {
            let p = args.next().unwrap();
            let mut out = std::fs::File::create(p).unwrap();
            io::copy(&mut io::stdin().lock(), &mut out).unwrap();
        }
        "drain-fail" => {
            let mut data = vec![];
            io::stdin().read_to_end(&mut data).unwrap();
            io::stderr()
                .write_all(args.next().unwrap().to_str().unwrap().as_bytes())
                .unwrap();
            process::exit(7);
        }
        "tree" | "tree-exit" => {
            let pid_path = args.next().unwrap();
            let child_path = args.next().unwrap();
            mark(Path::new(&pid_path), process::id());
            // Inherit the caller's stdout and stderr. The direct child exit
            // by itself does NOT close those pipes while its descendant runs.
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("sleep")
                .arg(&child_path)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
            if mode == "tree-exit" {
                while !std::fs::read_to_string(&child_path)
                    .is_ok_and(|s| s.trim().parse::<u32>().is_ok())
                {
                    thread::sleep(Duration::from_millis(5));
                }
                io::stderr()
                    .write_all(b"wrapper failure with descendant")
                    .unwrap();
                process::exit(7);
            }
            let _ = child.wait();
        }
        _ => panic!("bad fixture mode: {mode:?}"),
    }
}
