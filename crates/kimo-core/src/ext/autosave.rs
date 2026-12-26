//! Crash recovery. Legacy periodic .kimo snapshots stay readable by ordinary
//! project loaders. Opt-in journal mode commits one immutable, checksummed
//! generation per successful editing transaction, including undo/redo state.
use super::kit::*;
use crate::model::Project;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const MAGIC: &[u8; 8] = b"KIMOJNL1";
const HEADER: u64 = 80; // magic, payload length, 64 ASCII SHA-256 digits
const MAX_BYTES: u64 = 256 << 20;
const DEFAULT_DISK_BYTES: u64 = 512 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Snapshot,
    Journal,
}
impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
            Self::Journal => "journal",
        }
    }
}
#[derive(Clone)]
pub(crate) struct State {
    on: bool,
    mode: Mode,
    interval: f64,
    keep: usize,
    history: usize,
    disk_limit: u64,
    dir: Option<PathBuf>,
    last: Option<Instant>,
    written: u64,
    stream: String,
    generation: u64,
    last_good: Option<PathBuf>,
    error: Option<String>,
}
impl Default for State {
    fn default() -> Self {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Self {
            on: std::env::var("KIMO_AUTOSAVE").as_deref() == Ok("1"),
            mode: Mode::Snapshot,
            interval: 1.,
            keep: 20,
            history: 20,
            disk_limit: DEFAULT_DISK_BYTES,
            dir: None,
            last: None,
            written: 0,
            stream: format!(
                "{n:032x}-{:08x}-{:016x}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
            generation: 0,
            last_good: None,
            error: None,
        }
    }
}
fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join(".local").join("state"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("kimo").join("autosave")
}
fn dir_of(st: &State) -> PathBuf {
    st.dir.clone().unwrap_or_else(default_dir)
}
#[derive(Clone)]
struct Entry {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    stream: Option<String>,
    generation: Option<u64>,
    mode: Mode,
}
fn entry(path: PathBuf, modified: SystemTime, size: u64) -> Option<Entry> {
    let mode = match path.extension()?.to_str()? {
        "kimo" => Mode::Snapshot,
        "kimojournal" => Mode::Journal,
        _ => return None,
    };
    let stem = path.file_stem()?.to_str()?;
    let (stream, generation) = stem
        .strip_prefix("kimo-autosave-")
        .and_then(|s| s.rsplit_once('-'))
        .and_then(|(s, g)| Some((Some(s.to_owned()), Some(g.parse::<u64>().ok()?))))
        .unwrap_or((None, None));
    if mode == Mode::Journal && stream.is_none() {
        return None;
    }
    Some(Entry {
        path,
        modified,
        size,
        stream,
        generation,
        mode,
    })
}
fn list(dir: &Path) -> Vec<Entry> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    if !meta.is_file() {
                        return None;
                    }
                    entry(e.path(), meta.modified().ok()?, meta.len())
                })
                .collect()
        })
        .unwrap_or_default();
    // Use a total order independent of timestamp resolution. The recovery
    // path selects the highest sequence within the chosen stream separately.
    v.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.path.cmp(&a.path))
    });
    v
}
fn own_entries(dir: &Path, stream: &str) -> Vec<Entry> {
    let mut v: Vec<_> = list(dir)
        .into_iter()
        .filter(|e| e.stream.as_deref() == Some(stream))
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.generation));
    v
}
fn cap(ss: &Session) -> u64 {
    let host = crate::guard::MemProfile::host();
    MAX_BYTES.min(ss.resource_limits.memory_bytes / 8).min(
        (host
            .budget
            .saturating_sub(host.live)
            .min(host.available.unwrap_or(usize::MAX))
            / 8) as u64,
    )
}
fn schema<'a>(projects: impl Iterator<Item = &'a Project>) -> Result<u32, String> {
    let mut v = crate::buildinfo::BASE_SCHEMA_VERSION;
    for p in projects {
        crate::guard::check();
        let required = crate::buildinfo::project_schema_version(p);
        crate::buildinfo::validate_project_schema(p, required)?;
        v = v.max(required);
    }
    Ok(v)
}
#[derive(Serialize)]
struct SnapshotRef<'a> {
    project: &'a Project,
    source_base_dir: PathBuf,
}
impl<'a> SnapshotRef<'a> {
    fn new(p: &'a Project) -> Result<Self, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let base = p.base_dir.as_ref().map_or(cwd.clone(), |base| {
            if base.is_absolute() {
                base.clone()
            } else {
                cwd.join(base)
            }
        });
        Ok(Self {
            project: p,
            source_base_dir: base,
        })
    }
}
#[derive(Deserialize)]
struct Snapshot {
    project: Project,
    source_base_dir: PathBuf,
}
impl Snapshot {
    fn restore(self) -> Result<Project, String> {
        if !self.source_base_dir.is_absolute() {
            return Err("journal source base is not absolute".into());
        }
        let mut p = self.project;
        p.base_dir = Some(self.source_base_dir);
        Ok(p)
    }
}
#[derive(Serialize)]
struct RecoveryRef<'a> {
    version: u32,
    schema_version: u32,
    stream_id: &'a str,
    generation: u64,
    current: SnapshotRef<'a>,
    created_with: &'a Option<Value>,
    undo: Vec<SnapshotRef<'a>>,
    undo_labels: &'a [String],
    redo: Vec<SnapshotRef<'a>>,
    redo_labels: &'a [String],
    checkpoints: Vec<(&'a str, SnapshotRef<'a>, usize)>,
}
#[derive(Deserialize)]
struct Recovery {
    version: u32,
    schema_version: u32,
    stream_id: String,
    generation: u64,
    current: Snapshot,
    created_with: Option<Value>,
    undo: Vec<Snapshot>,
    undo_labels: Vec<String>,
    redo: Vec<Snapshot>,
    redo_labels: Vec<String>,
    checkpoints: Vec<(String, Snapshot, usize)>,
}
struct Staged {
    path: PathBuf,
    published: bool,
}
impl Drop for Staged {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}
struct DigestWriter<W> {
    inner: W,
    sha: crate::deps::Sha256,
    written: u64,
    cap: u64,
}
impl<W: Write> Write for DigestWriter<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        crate::guard::check();
        let next = self
            .written
            .checked_add(b.len() as u64)
            .filter(|v| *v <= self.cap)
            .ok_or_else(|| io::Error::other("recovery generation exceeds journal size budget"))?;
        self.inner.write_all(b)?;
        self.sha.update(b);
        self.written = next;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
fn sync_directory(dir: &Path) -> Result<bool, String> {
    #[cfg(unix)]
    {
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("sync recovery directory: {e}"))?;
        Ok(true)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(false)
    }
}
// Windows scanners and indexers can briefly hold a newly created file
// with a sharing/lock restriction. Retry only transient storage errors on
// idempotent operations, with a small bounded delay. In particular a
// hard_link never replaces a committed generation, even on retry.
fn transient_recovery_error(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Interrupted
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)))
}
fn recovery_io<T>(mut run: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const DELAYS_MS: [u64; 5] = [5, 10, 20, 40, 80];
    for ms in DELAYS_MS {
        match run() {
            Ok(v) => return Ok(v),
            Err(e) if transient_recovery_error(&e) => {
                crate::guard::check();
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            Err(e) => return Err(e),
        }
    }
    run()
}
fn publish(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), String>,
) -> Result<bool, String> {
    let dir = path.parent().ok_or("missing recovery directory")?;
    let temp = path.with_extension(format!(
        "partial-{:016x}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let f = options
        .open(&temp)
        .map_err(|e| format!("create recovery draft: {e}"))?;
    let mut stage = Staged {
        path: temp,
        published: false,
    };
    let mut writer = BufWriter::with_capacity(65536, f);
    write(&mut writer)?;
    writer.flush().map_err(|e| e.to_string())?;
    recovery_io(|| writer.get_ref().sync_all()).map_err(|e| format!("sync recovery draft: {e}"))?;
    drop(writer);
    crate::guard::check();
    // Unique destination per session generation; never replace a prior
    // committed file even on platforms whose rename would overwrite it.
    recovery_io(|| fs::hard_link(&stage.path, path))
        .map_err(|e| format!("publish recovery generation: {e}"))?;
    // Published record already names the same durable inode. Remove the
    // temporary link only; an abrupt process exit here leaves an ignored
    // draft, never a partially visible generation.
    let _ = recovery_io(|| fs::remove_file(&stage.path));
    stage.published = true;
    sync_directory(dir)
}
fn save(ss: &Session, st: &mut State) -> Result<Value, String> {
    let dir = dir_of(st);
    fs::create_dir_all(&dir).map_err(|e| format!("create recovery directory: {e}"))?;
    let generation = st
        .generation
        .checked_add(1)
        .ok_or("recovery generation exhausted")?;
    // Advance even after failure: a directory-sync failure can leave a
    // completely written but unacknowledged record on disk.
    st.generation = generation;
    let suffix = if st.mode == Mode::Journal {
        "kimojournal"
    } else {
        "kimo"
    };
    let dest = dir.join(format!(
        "kimo-autosave-{}-{generation:020}.{suffix}",
        st.stream
    ));
    let mut nundo = 0;
    let mut nredo = 0;
    let synced = match st.mode {
        Mode::Snapshot => {
            let version = schema(std::iter::once(&ss.project))?;
            publish(&dest, |w| {
                if version > crate::buildinfo::BASE_SCHEMA_VERSION {
                    #[derive(Serialize)]
                    struct Saved<'a> {
                        kimo: Value,
                        #[serde(flatten)]
                        project: &'a Project,
                    }
                    let mut created = ss.created_with.clone();
                    let kimo = crate::buildinfo::saved_block_version(&mut created, version)
                        .ok_or("required schema header")?;
                    serde_json::to_writer(
                        w,
                        &Saved {
                            kimo,
                            project: &ss.project,
                        },
                    )
                    .map_err(|e| e.to_string())?;
                } else {
                    serde_json::to_writer(w, &ss.project).map_err(|e| e.to_string())?;
                }
                Ok(())
            })?
        }
        Mode::Journal => {
            if ss.undo.len() != ss.undo_labels.len() || ss.redo.len() != ss.redo_labels.len() {
                return Err("inconsistent session history".into());
            }
            let u = ss.undo.len().saturating_sub(st.history);
            let r = ss.redo.len().saturating_sub(st.history);
            nundo = ss.undo.len() - u;
            nredo = ss.redo.len() - r;
            let version = schema(
                std::iter::once(&ss.project)
                    .chain(&ss.undo[u..])
                    .chain(&ss.redo[r..])
                    .chain(ss.checkpoints.iter().map(|c| &c.1)),
            )?;
            let record = RecoveryRef {
                version: 1,
                schema_version: version,
                stream_id: &st.stream,
                generation,
                current: SnapshotRef::new(&ss.project)?,
                created_with: &ss.created_with,
                undo: ss.undo[u..]
                    .iter()
                    .map(SnapshotRef::new)
                    .collect::<Result<_, _>>()?,
                undo_labels: &ss.undo_labels[u..],
                redo: ss.redo[r..]
                    .iter()
                    .map(SnapshotRef::new)
                    .collect::<Result<_, _>>()?,
                redo_labels: &ss.redo_labels[r..],
                checkpoints: ss
                    .checkpoints
                    .iter()
                    .map(|(n, p, i)| Ok((n.as_str(), SnapshotRef::new(p)?, i.saturating_sub(u))))
                    .collect::<Result<_, String>>()?,
            };
            publish(&dest, |w| {
                w.write_all(&[0u8; HEADER as usize])
                    .map_err(|e| e.to_string())?;
                let mut writer = DigestWriter {
                    inner: &mut *w,
                    sha: crate::deps::Sha256::new(),
                    written: 0,
                    cap: cap(ss).min(st.disk_limit.saturating_sub(HEADER)),
                };
                {
                    let mut buffered = BufWriter::with_capacity(65536, &mut writer);
                    serde_json::to_writer(&mut buffered, &record).map_err(|e| e.to_string())?;
                    buffered.flush().map_err(|e| e.to_string())?;
                }

                let len = writer.written;
                let hash = writer.sha.finish_hex();
                w.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                w.write_all(MAGIC)
                    .and_then(|_| w.write_all(&len.to_le_bytes()))
                    .and_then(|_| w.write_all(hash.as_bytes()))
                    .map_err(|e| e.to_string())?;
                Ok(())
            })?
        }
    };
    st.last = Some(Instant::now());
    st.written += 1;
    st.last_good = Some(dest.clone());
    st.error = None;
    let mut prune_errors = 0;
    let mut kept = 0usize;
    let mut retained = 0u64;
    for item in own_entries(&dir, &st.stream) {
        let next = retained.saturating_add(item.size);
        let over_disk = st.mode == Mode::Journal && next > st.disk_limit;
        if kept == 0 || (kept < st.keep && !over_disk) {
            kept += 1;
            retained = next;
        } else if recovery_io(|| fs::remove_file(&item.path)).is_err() {
            prune_errors += 1;
            retained = next;
        }
    }
    // Retention is after publication; a failure leaves extra generations,
    // never causes a reported save to disappear.
    Ok(
        json!({"mode":st.mode.name(),"durable":true,"directory_synced":synced,"stream_id":st.stream,
        "path":dest,"generation":generation,"undo_steps":nundo,"redo_steps":nredo,
        "history_truncated":st.mode==Mode::Journal&&(nundo<ss.undo.len()||nredo<ss.redo.len()),"prune_errors":prune_errors,"retained_disk_bytes":retained,"disk_budget_exceeded":st.mode==Mode::Journal&&retained>st.disk_limit}),
    )
}
fn failed(st: &mut State, e: String) -> Value {
    st.error = Some(e.clone());
    json!({"mode":st.mode.name(),"durable":false,"error":e,"last_good":st.last_good,"stream_id":st.stream})
}
fn record(ss: &mut Session) -> Value {
    let mut st = std::mem::take(&mut ss.autosave);
    let report = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| save(ss, &mut st)))
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => failed(&mut st, e),
        Err(_) => failed(
            &mut st,
            "recovery write stopped before durability acknowledgment".into(),
        ),
    };
    ss.autosave = st;
    report
}
pub fn after(ss: &mut Session, tool: &str, result: &mut Value) {
    if !ss.autosave.on
        || result.get("no_history") == Some(&Value::Bool(true))
        || tool == "recover_autosave"
    {
        return;
    }
    if !matches!(tool, "undo" | "redo" | "checkpoint" | "checkpoint_delete")
        && !(tool == "save_project" && ss.autosave.mode == Mode::Journal)
        && !crate::commands::registry_ref()
            .iter()
            .any(|c| c.name == tool && c.mutates)
    {
        return;
    }
    // An observation transaction with an expectation is not committed
    // until the post-call predicate has accepted the edit.
    if crate::observe::defer_autosave(ss, tool) {
        return;
    }
    let journal = ss.autosave.mode == Mode::Journal;
    if !journal
        && ss
            .autosave
            .last
            .is_some_and(|t| t.elapsed().as_secs_f64() < ss.autosave.interval)
    {
        return;
    }
    let status = record(ss);
    // A write failure after an edit is NOT an edit failure (which would
    // cause callers to retry a mutation). Surface durability separately.
    if journal || status["durable"] == false {
        if let Some(o) = result.as_object_mut() {
            o.insert("autosave".into(), status);
        } else {
            *result = json!({"result":std::mem::take(result),"autosave":status});
        }
    }
}
fn set_autosave(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let mut st = ss.autosave.clone();
    if let Some(on) = a.get("enabled") {
        st.on = on.as_bool().ok_or("enabled must be boolean")?;
    }
    if let Some(m) = a.get("mode") {
        st.mode = match m.as_str() {
            Some("snapshot") => Mode::Snapshot,
            Some("journal") => Mode::Journal,
            _ => return Err("mode must be snapshot or journal".into()),
        }
    }
    if let Some(i) = a.get("interval_s") {
        st.interval = i
            .as_f64()
            .filter(|v| (0.0..=3600.).contains(v))
            .ok_or("interval_s must be 0..3600")?;
    }
    if let Some(k) = a.get("keep") {
        st.keep = k
            .as_u64()
            .filter(|v| (1..=1000).contains(v))
            .ok_or("keep must be 1..1000")? as usize;
    }
    if let Some(d) = a.get("disk_limit_mb") {
        st.disk_limit = d
            .as_u64()
            .filter(|v| (1..=65536).contains(v))
            .ok_or("disk_limit_mb must be 1..65536")?
            << 20;
    }
    if let Some(h) = a.get("history_steps") {
        st.history = h
            .as_u64()
            .filter(|v| *v <= 100)
            .ok_or("history_steps must be 0..100")? as usize;
    }
    if let Some(d) = a.get("dir") {
        st.dir = Some(d.as_str().ok_or("dir must be a string")?.into());
    }
    if st.mode != ss.autosave.mode || dir_of(&st) != dir_of(&ss.autosave) {
        st.last = None;
    }
    let changed = st.on
        && st.mode == Mode::Journal
        && (!ss.autosave.on
            || ss.autosave.mode != st.mode
            || dir_of(&ss.autosave) != dir_of(&st)
            || ss.autosave.history != st.history
            || ss.autosave.disk_limit != st.disk_limit);
    // Establish a durable initial generation immediately on journal enable.
    let baseline = if changed {
        match save(ss, &mut st) {
            Ok(v) => Some(v),
            Err(e) => {
                ss.autosave.generation = st.generation;
                return Err(e);
            }
        }
    } else {
        None
    };
    ss.autosave = st;
    Ok(
        json!({"enabled":ss.autosave.on,"mode":ss.autosave.mode.name(),"interval_s":ss.autosave.interval,"keep":ss.autosave.keep,"history_steps":ss.autosave.history,"disk_limit_mb":ss.autosave.disk_limit>>20,
        "dir":dir_of(&ss.autosave),"written":ss.autosave.written,"baseline":baseline,"stream_id":ss.autosave.stream,"last_good":ss.autosave.last_good,"last_error":ss.autosave.error}),
    )
}
fn flush(ss: &mut Session, _: &Value) -> Result<Value, String> {
    if !ss.autosave.on {
        return Err("autosave is disabled".into());
    }
    Ok(record(ss))
}
fn list_autosaves(ss: &mut Session, _: &Value) -> Result<Value, String> {
    let dir = dir_of(&ss.autosave);
    let rows=list(&dir).into_iter().take(100).map(|e|json!({"path":e.path,"age_s":e.modified.elapsed().map_or(0.,|d|d.as_secs_f64().round()),"stream_id":e.stream,"generation":e.generation,"mode":e.mode.name()})).collect::<Vec<_>>();
    Ok(
        json!({"dir":dir,"enabled":ss.autosave.on,"mode":ss.autosave.mode.name(),"autosaves":rows,"last_good":ss.autosave.last_good,"last_error":ss.autosave.error}),
    )
}
struct DigestReader<R> {
    inner: R,
    sha: crate::deps::Sha256,
    count: u64,
}
impl<R: Read> Read for DigestReader<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        crate::guard::check();
        let n = self.inner.read(b)?;
        self.sha.update(&b[..n]);
        self.count += n as u64;
        Ok(n)
    }
}
fn read_journal(
    ss: &Session,
    path: &Path,
    expected: Option<(&str, u64)>,
) -> Result<Recovery, String> {
    let mut file = BufReader::with_capacity(65536, File::open(path).map_err(|e| e.to_string())?);
    let mut header = [0u8; HEADER as usize];
    file.read_exact(&mut header)
        .map_err(|e| format!("incomplete journal header: {e}"))?;
    if &header[..8] != MAGIC {
        return Err("unknown recovery journal format".into());
    }
    let n = u64::from_le_bytes(header[8..16].try_into().unwrap());
    if n == 0
        || n > cap(ss)
        || file.get_ref().metadata().map_err(|e| e.to_string())?.len() != HEADER + n
    {
        return Err("invalid or truncated journal extent (or exceeds memory budget)".into());
    }
    // Verify the identical bytes being deserialized, rather than hashing a
    // file and reopening/rereading a possibly changed payload.
    crate::guard::reserve((n.saturating_mul(3)).min(usize::MAX as u64) as usize);
    let mut reader = DigestReader {
        inner: file.take(n),
        sha: crate::deps::Sha256::new(),
        count: 0,
    };
    let rec: Recovery = serde_json::from_reader(BufReader::with_capacity(65536, &mut reader))
        .map_err(|e| format!("invalid journal payload: {e}"))?;
    if reader.count != n || reader.sha.finish_hex().as_bytes() != &header[16..] {
        return Err("journal SHA-256 mismatch".into());
    }
    if rec.version != 1
        || rec.schema_version < crate::buildinfo::BASE_SCHEMA_VERSION
        || rec.schema_version > crate::buildinfo::SCHEMA_VERSION
    {
        return Err("unsupported recovery/project schema".into());
    }
    if rec.stream_id.is_empty() || rec.stream_id.len() > 128 || rec.generation == 0 {
        return Err("invalid journal stream identity".into());
    }
    if expected
        .is_some_and(|(stream, generation)| stream != rec.stream_id || generation != rec.generation)
    {
        return Err("journal filename/payload identity mismatch".into());
    }
    if rec.undo.len() != rec.undo_labels.len()
        || rec.redo.len() != rec.redo_labels.len()
        || rec.undo.len() > 100
        || rec.redo.len() > 100
        || rec.checkpoints.len() > 24
    {
        return Err("invalid journal history shape".into());
    }
    Ok(rec)
}

struct Decoded {
    project: Project,
    created_with: Option<Value>,
    undo: Vec<Project>,
    undo_labels: Vec<String>,
    redo: Vec<Project>,
    redo_labels: Vec<String>,
    checkpoints: Vec<(String, Project, usize)>,
    stream_id: String,
    generation: u64,
}
fn validate_record(rec: Recovery) -> Result<Decoded, String> {
    let v = rec.schema_version;
    let check = |s: Snapshot| -> Result<Project, String> {
        let p = s.restore()?;
        crate::buildinfo::validate_project_schema(&p, v)?;
        crate::guard::check_project(&p, crate::guard::limits())?;
        Ok(p)
    };
    let project = check(rec.current)?;
    let undo = rec
        .undo
        .into_iter()
        .map(check)
        .collect::<Result<Vec<_>, _>>()?;
    let redo = rec
        .redo
        .into_iter()
        .map(check)
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = std::collections::HashSet::new();
    let checkpoints = rec
        .checkpoints
        .into_iter()
        .map(|(n, s, i)| {
            if n.is_empty() || !seen.insert(n.clone()) {
                return Err("ambiguous journal checkpoint name".into());
            }
            Ok((n, check(s)?, i))
        })
        .collect::<Result<_, String>>()?;
    Ok(Decoded {
        project,
        undo,
        redo,
        checkpoints,
        created_with: rec.created_with,
        undo_labels: rec.undo_labels,
        redo_labels: rec.redo_labels,
        stream_id: rec.stream_id,
        generation: rec.generation,
    })
}
fn install(ss: &mut Session, q: Decoded, path: &Path) -> Value {
    let Decoded {
        mut project,
        created_with,
        undo,
        undo_labels,
        redo,
        redo_labels,
        checkpoints,
        stream_id,
        generation,
    } = q;
    // Resume the same identity space, including IDs still present in redo.
    let others = undo
        .iter()
        .chain(&redo)
        .chain(checkpoints.iter().map(|c| &c.1))
        .collect::<Vec<_>>();
    let saved_next = project.next_id;
    project.continue_ids_after_load(&others);
    project.next_id = project.next_id.max(saved_next);
    ss.project = project;
    ss.created_with = created_with;
    ss.undo = undo;
    ss.undo_labels = undo_labels;
    ss.redo = redo;
    ss.redo_labels = redo_labels;
    ss.checkpoints = checkpoints;
    ss.source_marks.clear();
    ss.audio_decode_cache.clear();
    ss.cache = crate::render::Cache::new();
    ss.fcache.clear();
    ss.snap_n = 0;
    ss.snap_clips = 0;
    crate::deps::set_base_dir(ss.project.base_dir.clone());
    crate::auto_proxy::on_project_loaded(&ss.project);
    json!({"recovered":path,"mode":"journal","stream_id":stream_id,"generation":generation,"undo_steps":ss.undo.len(),"redo_steps":ss.redo.len(),"checkpoints":ss.checkpoints.len(),"no_history":true})
}
fn recover_autosave(ss: &mut Session, a: &Value) -> Result<Value, String> {
    if let Some(path) = a.get("path") {
        let p = PathBuf::from(path.as_str().ok_or("path must be a string")?);
        if p.extension().is_some_and(|e| e == "kimojournal") {
            let q = validate_record(read_journal(ss, &p, None)?)?;
            return Ok(install(ss, q, &p));
        }
        let r = crate::commands::dispatch_nested(ss, "load_project", &json!({"path":p}))?;
        return Ok(json!({"recovered":p,"load":r}));
    }
    let rows = list(&dir_of(&ss.autosave));
    let selected = a
        .get("stream_id")
        .map(|v| v.as_str().ok_or("stream_id must be a string"))
        .transpose()?;
    // Choose the latest stream by its most recent publication. Within that
    // stream prefer its generation number to mtime; never fall back from
    // one editor's damaged record into another editor's project.
    let first = rows
        .iter()
        .find(|e| selected.is_none_or(|s| e.stream.as_deref() == Some(s)))
        .ok_or("no autosaves to recover")?;
    let stream = first.stream.clone();
    let mut candidates: Vec<_> = if stream.is_some() {
        rows.iter()
            .filter(|e| e.stream == stream && e.mode == first.mode)
            .collect()
    } else {
        vec![first]
    };
    candidates.sort_by_key(|e| std::cmp::Reverse(e.generation));
    if first.mode == Mode::Snapshot {
        let e = candidates[0];
        let r = crate::commands::dispatch_nested(ss, "load_project", &json!({"path":e.path}))?;
        return Ok(json!({"recovered":e.path,"load":r}));
    }
    let mut skipped = vec![];
    for e in candidates {
        match read_journal(ss, &e.path, e.stream.as_deref().zip(e.generation))
            .and_then(validate_record)
        {
            Ok(q) => {
                let mut r = install(ss, q, &e.path);
                r["skipped"] = json!(skipped);
                return Ok(r);
            }
            Err(err) => skipped.push(json!({"path":e.path,"reason":err})),
        }
    }
    Err(format!(
        "no valid recovery generation in selected stream: {}",
        serde_json::to_string(&skipped).unwrap_or_default()
    ))
}
pub fn commands() -> Vec<Command> {
    vec![
    Command{name:"set_autosave",description:"Configure periodic snapshots or per-edit durable recovery journaling. Journal mode commits project, bounded undo/redo, checkpoints and original media-base paths with an integrity hash; interval_s applies to snapshots only.",mutates:false,schema:obj(vec![("enabled",json!({"type":"boolean"})),("mode",json!({"type":"string","enum":["snapshot","journal"]})),("interval_s",n("seconds between periodic snapshots")),("keep",n("generations kept per session stream, default 20")),("history_steps",n("undo and redo entries each in journal, default 20")),("disk_limit_mb",n("retained journal budget per stream; default 512 MiB")),("dir",s("recovery folder"))],&[]),run:set_autosave},
    Command{name:"flush_autosave",description:"Immediately commit a recovery generation and report durable status, including after an earlier storage error.",mutates:false,schema:obj(vec![],&[]),run:flush},
    Command{name:"list_autosaves",description:"List autosave generations and session streams, newest first, with mode, age and last write error.",mutates:false,schema:obj(vec![],&[]),run:list_autosaves},
    Command{name:"recover_autosave",description:"Restore a selected snapshot or verified recovery journal, including its saved undo/redo and checkpoints. Automatic journal fallback stays within the selected session stream; an explicit corrupt file fails.",mutates:true,schema:obj(vec![("path",s("exact autosave file")),("stream_id",s("optional session stream when selecting the newest generation"))],&[]),run:recover_autosave},
]
}

#[cfg(test)]
mod recovery_retry_tests {
    use super::*;
    #[test]
    fn transient_recovery_operations_retry_but_never_replace_a_commit() {
        let mut attempts = 0;
        let r = recovery_io(|| {
            attempts += 1;
            if attempts < 3 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(42)
            }
        })
        .unwrap();
        assert_eq!((r, attempts), (42, 3));
        let mut attempts = 0;
        let e = recovery_io::<()>(|| {
            attempts += 1;
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        })
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(attempts, 1);
        let mut attempts = 0;
        let e = recovery_io::<()>(|| {
            attempts += 1;
            Err(io::Error::from(io::ErrorKind::Interrupted))
        })
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert_eq!(attempts, 6);
    }
    #[cfg(windows)]
    #[test]
    fn windows_sharing_lock_and_access_denied_retryable_not_existing_destination() {
        for code in [5, 32, 33] {
            assert!(transient_recovery_error(&io::Error::from_raw_os_error(
                code
            )));
        }
        for code in [80, 183] {
            assert!(!transient_recovery_error(&io::Error::from_raw_os_error(
                code
            )));
        }
    }
}
