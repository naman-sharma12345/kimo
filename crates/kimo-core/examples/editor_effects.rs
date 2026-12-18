//! Standalone bridge for releases that have add_vfx_graph but predate these
//! presets. Only serde_json is required to compile this example.
#[path = "../src/editor_effects.rs"]
mod pack;
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn prompt(msg: &str) -> Result<String> {
    print!("{msg} ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().trim_matches('"').to_owned())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--graph") {
        let data: Value = serde_json::from_reader(io::stdin())?;
        let duration = data["duration"].as_f64().ok_or("duration required")?;
        let h = data["height"].as_u64().ok_or("height required")? as u32;
        println!("{}", pack::build(&data, duration, h)?);
        return Ok(());
    }
    if first.as_deref() == Some("--list") {
        for name in pack::NAMES {
            println!("{name}  {}", pack::controls(name).join(" "));
        }
        return Ok(());
    }
    let input = PathBuf::from(match first {
        Some(path) => path,
        None => prompt("Drop your .kimo project here and press Enter")?,
    });
    let project: Value = serde_json::from_reader(fs::File::open(&input)?)?;
    let tracks = project["tracks"]
        .as_array()
        .ok_or("Expected a KIMO project")?;
    let clips: Vec<_> = tracks
        .iter()
        .flat_map(|track| track["clips"].as_array().into_iter().flatten())
        .collect();
    let id = match args.next() {
        Some(id) => id,
        None => {
            for c in &clips {
                println!(
                    "{:10}  {:6.2}s   {}",
                    c["id"].as_str().unwrap_or("?"),
                    c["start"].as_f64().unwrap_or(0.),
                    c["name"]
                        .as_str()
                        .or(c["source"]["type"].as_str())
                        .unwrap_or("clip")
                );
            }
            prompt("Clip ID")?
        }
    };
    let clip = clips
        .iter()
        .find(|c| c["id"] == id)
        .ok_or("Unknown clip ID")?;
    let (name, options) = match args.next() {
        Some(name) => (name, args.collect::<Vec<_>>()),
        None => {
            for (i, n) in pack::NAMES.iter().enumerate() {
                println!("{:2}  {}", i + 1, n)
            }
            let n = prompt("Effect number")?.parse::<usize>()?;
            let name = *pack::NAMES
                .get(n.checked_sub(1).ok_or("Enter 1 to 10")?)
                .ok_or("Enter 1 to 10")?;
            println!(
                "Optional settings  intensity start_time end_time {}",
                pack::controls(name).join(" ")
            );
            let opts = prompt("Space-separated key=value pairs, or Enter for defaults")?;
            (
                name.into(),
                opts.split_whitespace().map(String::from).collect(),
            )
        }
    };
    let mut request = json!({"clip_id":id,"preset":name,"controls":{}});
    for option in options {
        let (k, v) = option.split_once('=').ok_or("Use key=value")?;
        let number = v.parse::<f64>()?;
        if !number.is_finite() {
            return Err("Number must be finite".into());
        }
        if matches!(k, "intensity" | "start_time" | "end_time") {
            request[k] = json!(number)
        } else {
            request["controls"][k] = json!(number)
        }
    }
    let mut graph = pack::build(
        &request,
        clip["duration"].as_f64().ok_or("Missing duration")?,
        project["height"].as_u64().ok_or("Missing height")? as u32,
    )?;
    // Older add_vfx_graph updates the first graph unless given an explicit
    // target. Allocate a new slot in the same atomic batch for stacking.
    graph["effect_id"] = json!("$slot.effect_id");
    let batch = json!({"ops":[
        {"tool":"add_effect","id":"slot","args":{"clip_id":id,"kind":"vfx_graph"}},
        {"tool":"add_vfx_graph","args":graph}
    ]});
    let exe = env::current_exe()?.with_file_name(if cfg!(windows) { "kimo.exe" } else { "kimo" });
    if !exe.is_file() {
        return Err("Place this tool beside the KIMO CLI".into());
    }
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Expected a project file")?;
    let dest = input.with_file_name(format!("{stem} - {name}.kimo"));
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&dest)?;
    let result = (|| -> Result<()> {
        io::copy(&mut fs::File::open(&input)?, &mut f)?;
        drop(f);
        let mut child = Command::new(exe)
            .args(["--json", "call", "batch", "--args", "-", "--project"])
            .arg(&dest)
            .env("KIMO_HWACCEL", "off")
            .env("KIMO_THREADS", "1")
            .env("KIMO_MEM_MB", "350")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let sent = child
            .stdin
            .take()
            .unwrap()
            .write_all(batch.to_string().as_bytes());
        let status = child.wait()?;
        sent?;
        if !status.success() {
            return Err("KIMO rejected the graph".into());
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&dest);
        return Err(err);
    }
    println!("Saved {}", dest.display());
    Ok(())
}
