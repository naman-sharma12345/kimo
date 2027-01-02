//! A real named multi-plate contribution handoff: absorption-only plates
//! extinguish the same original joint optical ray, never emit light.
use super::super::chromatic::Optical;
use super::super::chromatic_over::read_single_flat_header;
use super::delivery::{json_file, Stage};
use super::*;
use crate::ext::verified_project_package as publish;

#[path = "chromatic_affine.rs"]
mod affine;
#[path = "chromatic_shutter.rs"]
mod shutter;
pub(super) fn run_shutter(a: &Value) -> Res<Value> {
    shutter::run(a)
}
#[path = "chromatic_spatial.rs"]
mod spatial;
pub(super) fn run_spatial(a:&Value)->Res<Value>{spatial::run(a)}
#[path = "chromatic_volume.rs"]
mod volume;
pub(super) fn run_volume(a: &Value) -> Res<Value> { volume::run(a) }
#[path = "chromatic_multipart_sequence.rs"]
mod multipart;
pub(super) fn run_multipart(a: &Value) -> Res<Value> {
    multipart::run(a)
}
const FIXED: u64 = 96 << 20;
const TOTAL_OUTPUT: u64 = 8 << 30;
const MODEL: &str = "reviewed_chromatic_joint_plate_contributions_v1";
const SCHEMA: &str = "kimo.verified-chromatic-deep-contributions.1";
const GROUP_MODEL: &str = "reviewed_chromatic_joint_id_partition_contributions_v1";
const GROUP_SCHEMA: &str = "kimo.verified-chromatic-deep-group-contributions.1";
const OTHER: &str = "other";
const TAG: &[u8] = b"kimoDeepContributionProfile";
const C: [&str; 4] = ["R", "G", "B", "A"];

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Beauty,
    Holdout,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    name: String,
    role: Role,
    id_channel: Option<String>,
    id_high_channel: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    plate: String,
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
    source_part_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_part_name: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameJob {
    frame: i64,
    sources: Vec<Source>,
    opaque_background: Option<grade::Background>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    output_dir: PathBuf,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    gamut: usize,
    reference_white_nits: f64,
    association: String,
    overlap_model: String,
    coincident_points: String,
    plates: Vec<Layer>,
    frames: Vec<FrameJob>,
}
// Each match is qualified by its original plate namespace. A tuple is exact:
// the shared IDManifest validator resolves every component, not a substring,
// hash-only label, low UINT word or an ID guessed from another plate.
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct GroupMatch {
    plate: String,
    components: BTreeMap<String, String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    matches: Vec<GroupMatch>,
}
struct Partition {
    groups: Vec<Group>,
}
impl Partition {
    fn admit(mut groups: Vec<Group>, q: &Shot) -> Res<Self> {
        if !(1..=7).contains(&groups.len())
            || q.plates.iter().any(|l| l.id_channel.is_none())
            || serde_json::to_vec(&groups)?.len() > 65536
        {
            return err("ID partition requires 1..7 groups, explicit native identity route on every plate and bounded reviewed matches");
        }
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        let mut names = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut per_plate = BTreeMap::<String, usize>::new();
        for g in &mut groups {
            let n = &g.name;
            if n.is_empty()
                || n.len() > 32
                || !n.as_bytes()[0].is_ascii_alphabetic()
                || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || n.eq_ignore_ascii_case(OTHER)
                || !names.insert(n.to_ascii_lowercase())
                || !(1..=MAX_SELECTION).contains(&g.matches.len())
            {
                return err("ID partition requires unique bounded group names excluding reserved other, and 1..64 matches per group");
            }
            g.matches.sort();
            for m in &g.matches {
                if !q.plates.iter().any(|l| l.name == m.plate)
                    || !(1..=16).contains(&m.components.len())
                    || m.components.iter().any(|(k, v)| {
                        k.is_empty()
                            || k.len() > 255
                            || v.len() > 4096
                            || k.contains('\0')
                            || v.contains('\0')
                    })
                {
                    return err("ID partition match requires known plate and bounded complete identity component tuple");
                }
                if !seen.insert(m.clone()) {
                    return err(
                        "ID partition matches must be disjoint; duplicate plate-qualified tuple",
                    );
                }
                let count = per_plate.entry(m.plate.clone()).or_default();
                *count += 1;
                if *count > MAX_SELECTION {
                    return err("ID partition exceeds 64 matches within one original plate");
                }
            }
        }
        Ok(Self { groups })
    }
    fn labels(&self) -> Vec<String> {
        self.groups
            .iter()
            .map(|g| g.name.clone())
            .chain([OTHER.into()])
            .collect()
    }
    fn matches_for(&self, name: &str) -> Vec<(usize, &GroupMatch)> {
        self.groups
            .iter()
            .enumerate()
            .flat_map(|(i, g)| {
                g.matches
                    .iter()
                    .filter(move |m| m.plate == name)
                    .map(move |m| (i, m))
            })
            .collect()
    }
    fn fallback(&self) -> usize {
        self.groups.len()
    }
}
impl Shot {
    fn spec(&self) -> SequencePackageSpec {
        SequencePackageSpec {
            width: self.width,
            height: self.height,
            first_frame: self.first_frame,
            rate_num: self.rate.num,
            rate_den: self.rate.den,
            gamut: self.gamut,
            reference_white_nits: self.reference_white_nits,
            frame_count: self.frames.len(),
        }
    }
    // Share W29 exact registration and standard single-group semantic checks.
    // There is no object selection: every declared original record counts.
    fn view(&self, l: &Layer) -> Request {
        Request {
            output_dir: self.output_dir.clone(),
            width: self.width,
            height: self.height,
            first_frame: self.first_frame,
            rate: Rate {
                num: self.rate.num,
                den: self.rate.den,
            },
            gamut: self.gamut,
            reference_white_nits: self.reference_white_nits,
            association: self.association.clone(),
            overlap_model: self.overlap_model.clone(),
            coincident_points: self.coincident_points.clone(),
            source_part_index: None,
            id_channel: l.id_channel.clone().unwrap_or_default(),
            id_high_channel: l.id_high_channel.clone(),
            selection: vec![],
            frames: vec![],
        }
    }
    fn admit(&mut self, partition_count: Option<usize>) -> Res<()> {
        self.spec().validate()?;
        if self.frames.len() > MAX_FRAMES
            || self.width > 4096
            || self.height > 4096
            || !(2..=8).contains(&self.plates.len())
            || !self.plates.iter().any(|l| l.role == Role::Beauty)
            || self.association != "component_associated_scene_linear"
            || self.overlap_model != "homogeneous_optical_depth"
            || self.coincident_points != "simultaneous_optical_samples"
        {
            return err("joint chromatic contribution requires 2..8 reviewed plates including beauty, component association and exact homogeneous/coincident optical model");
        }
        self.plates.sort_by(|a, b| a.name.cmp(&b.name));
        for l in &self.plates {
            if l.name.is_empty()
                || l.name.len() > 32
                || !l.name.as_bytes()[0].is_ascii_alphabetic()
                || !l
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return err("joint chromatic plate name must be a bounded ASCII identifier");
            }
            if let Some(lo) = &l.id_channel {
                self.view(l)
                    .domain()
                    .validate_route(lo, l.id_high_channel.as_deref())?;
                if l.id_high_channel.as_ref().is_some_and(|h| h <= lo) {
                    return err("noncanonical native id2 channel order");
                }
            } else if l.id_high_channel.is_some() {
                return err("missing reviewed native ID low word");
            }
        }
        let names: BTreeSet<_> = self.plates.iter().map(|l| l.name.as_str()).collect();
        if names.len() != self.plates.len() {
            return err("duplicate joint chromatic plate names");
        }
        let finishing = self.frames[0].opaque_background.is_some();
        let pixels = u64::from(self.width) * u64::from(self.height) * self.frames.len() as u64;
        let bins = partition_count.unwrap_or(self.plates.len());
        let visits = pixels
            .checked_mul(self.plates.len().max(bins) as u64 + u64::from(finishing))
            .ok_or("optical visit overflow")?;
        if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples)
            || pixels
                .checked_mul(((bins * 7 + 7) * 4 + if finishing { 16 } else { 0 }) as u64)
                .is_none_or(|n| n > TOTAL_OUTPUT)
        {
            return err("joint contribution shot raster/output or visit limit exceeded");
        }
        let mut budget = MAX_BYTES;
        let mut paths = BTreeSet::new();
        let admit = |p: &Path, b: u64, h: &str, budget: &mut u64| -> Res<()> {
            if !p.is_absolute()
                || p.to_str().is_none_or(|p| p.len() > 4096)
                || !path_ok(p)
                || !hash_ok(h)
                || b < 8
            {
                return err("joint contribution requires reviewed absolute original EXR path, byte count and SHA256");
            }
            *budget = budget
                .checked_sub(b)
                .ok_or("joint contribution encoded source budget exceeds 4 GiB")?;
            Ok(())
        };
        for (i, f) in self.frames.iter().enumerate() {
            if f.frame != self.first_frame + i as i64
                || f.opaque_background.is_some() != finishing
                || f.sources
                    .iter()
                    .map(|s| s.plate.as_str())
                    .collect::<BTreeSet<_>>()
                    != names
                || f.sources.len() != names.len()
            {
                return err("joint contribution requires exact contiguous frames, original per-plate rows and either all or no reviewed opaque backgrounds");
            }
            let mut same_frame =
                BTreeMap::<&Path, (&Source, BTreeSet<usize>, BTreeSet<&str>)>::new();
            for s in &f.sources {
                if s.source_part_index.is_some_and(|n| n >= 64)
                    || s.source_part_name.as_ref().is_some_and(|n| {
                        n.is_empty() || n.len() > 255 || n.chars().any(char::is_control)
                    })
                {
                    return err("unsupported selected part index or name");
                }
                if let Some((first, indices, names)) = same_frame.get_mut(s.source_path.as_path()) {
                    if first.source_part_index.is_none()
                        || first.source_part_name.is_none()
                        || s.source_part_index.is_none()
                        || s.source_part_name.is_none()
                        || first.bytes != s.bytes
                        || first.sha256 != s.sha256
                        || !indices.insert(s.source_part_index.unwrap())
                        || !names.insert(s.source_part_name.as_deref().unwrap())
                    {
                        return err("duplicate original source path requires same reviewed bytes/SHA and explicit disjoint original part indices and names in one frame");
                    }
                } else {
                    if !paths.insert(&s.source_path) {
                        return err("duplicate original source path reused across frames");
                    }
                    admit(&s.source_path, s.bytes, &s.sha256, &mut budget)?;
                    same_frame.insert(
                        s.source_path.as_path(),
                        (
                            s,
                            s.source_part_index.into_iter().collect(),
                            s.source_part_name.as_deref().into_iter().collect(),
                        ),
                    );
                }
            }
            if let Some(b) = &f.opaque_background {
                admit(&b.path, b.bytes, &b.sha256, &mut budget)?;
            }
        }
        Ok(())
    }
}
struct Route {
    rgba: Option<[usize; 3]>,
    a: [usize; 4],
    z: usize,
    back: usize,
    ids: Option<Slots>,
    map: Option<Mapping>,
    // Only explicitly resolved exact native IDs map to the named bins.
    // All other declared IDs still enter the identical optical solve.
    partition: BTreeMap<u64, usize>,
    fallback: usize,
}
impl Route {
    fn new(
        r: &RawReader,
        q: &Request,
        l: &Layer,
        targets: &[(usize, &GroupMatch)],
        fallback: usize,
    ) -> Res<Self> {
        Self::new_with_extra(r,q,l,targets,fallback,0)
    }
    fn new_with_extra(r:&RawReader,q:&Request,l:&Layer,targets:&[(usize,&GroupMatch)],fallback:usize,extra:usize)->Res<Self> {
        let ch = &r.output_channels;
        let slot = |n: &[u8]| ch.iter().position(|c| c.name.as_slice() == n);
        let get = |n: &[u8]| -> Res<usize> {
            let i = slot(n).ok_or("missing required original chromatic/depth channel")?;
            if !matches!(ch[i].kind, 1 | 2) {
                return err("original optical channels require native HALF or FLOAT");
            }
            Ok(i)
        };
        let ids = if l.id_channel.is_some() {
            Some(
                q.domain()
                    .bind(ch, &q.id_channel, q.id_high_channel.as_deref())?,
            )
        } else {
            None
        };
        let map = if ids.is_some() {
            Some(mapping(r, q)?)
        } else {
            if r.attrs.contains_key(b"idManifest".as_slice()) {
                return err("undeclared original IDManifest; explicitly bind native ID route");
            }
            None
        };
        let mut partition = BTreeMap::new();
        if !targets.is_empty() {
            let map = map.as_ref().ok_or("missing namespace identity manifest")?;
            if map.rows.len() != targets.len() {
                return err("resolved partition identity count differs from reviewed matches");
            }
            for (row, (bin, m)) in map.rows.iter().zip(targets) {
                let id = u64::from_str_radix(
                    row.id
                        .strip_prefix("0x")
                        .ok_or("invalid canonical ID format")?,
                    16,
                )?;
                if row.components != m.components
                    || !map.selected.contains(&id)
                    || partition.insert(id, *bin).is_some()
                {
                    return err("partition does not resolve to disjoint exact native IDs");
                }
            }
        }
        let rgba = if C[..3].iter().any(|n| slot(n.as_bytes()).is_some()) || l.role == Role::Beauty
        {
            Some([get(b"R")?, get(b"G")?, get(b"B")?])
        } else {
            None
        };
        let a = [get(b"AR")?, get(b"AG")?, get(b"AB")?, get(b"A")?];
        let z = get(b"Z")?;
        let back = get(b"ZBack")?;
        let declared: Vec<_> = a
            .into_iter()
            .chain([z, back])
            .chain(rgba.into_iter().flatten())
            .collect();
        if ch.len() != declared.len() + ids.map_or(0, Slots::word_count) + extra
            || declared.iter().any(|&i| ids.is_some_and(|x| x.contains(i)))
        {
            return err("joint contribution requires only explicit original component opacity, RGB (beauty or explicit-zero holdout), Z/ZBack and reviewed UINT identity words");
        }
        Ok(Self {
            rgba,
            a,
            z,
            back,
            ids,
            map,
            partition,
            fallback,
        })
    }
    fn record(&self, ch: &[Channel], row: &RawRow, j: usize, role: Role) -> Res<Record> {
        let mut layer = self.fallback;
        if let (Some(ids), Some(m)) = (self.ids, &self.map) {
            let id = ids.read(row, j)?;
            if m.known.binary_search(&id).is_err() {
                return err("undeclared original native ID word in contribution plate");
            }
            if let Some(bin) = self.partition.get(&id) {
                layer = *bin;
            }
        }
        let get = |i| Optical::value(ch, row, i, j);
        let z = get(self.z)?;
        let back = get(self.back)?;
        if z < 0. || back < z {
            return err("contribution original depth requires nonnegative Z and ZBack>=Z");
        }
        let a = [
            get(self.a[0])?,
            get(self.a[1])?,
            get(self.a[2])?,
            get(self.a[3])?,
        ];
        if a.iter().any(|a| !(0. ..=1.).contains(a)) {
            return err("original contribution component/general opacity outside [0,1]");
        }
        let rgb = if let Some(rgb) = self.rgba {
            [get(rgb[0])?, get(rgb[1])?, get(rgb[2])?]
        } else {
            [0.; 3]
        };
        if role == Role::Holdout && rgb.iter().any(|v| *v != 0.) {
            return err("absorption-only holdout may omit RGB or carry exactly zero original RGB; nonzero emission refused");
        }
        Ok(Record {
            layer,
            z,
            back,
            a,
            rgb: if role == Role::Holdout { [0.; 3] } else { rgb },
        })
    }
}
struct RawAudit {
    counts: Sha256,
    planes: Vec<Sha256>,
    samples: u64,
}
impl RawAudit {
    fn new(ch: &[Channel]) -> Self {
        Self {
            counts: Sha256::new(),
            planes: ch.iter().map(|_| Sha256::new()).collect(),
            samples: 0,
        }
    }
    fn row(&mut self, row: &RawRow) -> Res<()> {
        let mut at = 0;
        for &to in &row.ends {
            let n = to
                .checked_sub(at)
                .filter(|n| *n <= PER_PIXEL)
                .ok_or("original per-pixel deep sample limit")?;
            self.counts.update(&u32::try_from(n)?.to_le_bytes());
            at = to;
        }
        for (h, b) in self.planes.iter_mut().zip(&row.planes) {
            h.update(b);
        }
        self.samples += row.n() as u64;
        Ok(())
    }
    fn finish(self, ch: &[Channel]) -> Value {
        json!({"sample_count_u32le_sha256":self.counts.finish_hex(),"native_planes_sha256":ch.iter().zip(self.planes).map(|(c,h)|(String::from_utf8_lossy(&c.name).to_string(),h.finish_hex())).collect::<BTreeMap<_,_>>(),"samples":self.samples})
    }
}
/// One physical source file is snapshotted and pinned once. Distinct
/// original multipart readers own independent descriptors into that same
/// immutable staged file, never duplicate the reviewed encoded payload.
struct SharedSource {
    plate: Plate,
    snapshot: Snapshot,
    requested: PathBuf,
    indices: BTreeSet<usize>,
    names: BTreeSet<String>,
    first_index: Option<usize>,
    first_name: Option<String>,
    shared: bool,
}
struct FrameSnapshots {
    original: BTreeMap<PathBuf, SharedSource>,
}
impl FrameSnapshots {
    fn new() -> Self {
        Self {
            original: BTreeMap::new(),
        }
    }
    fn get(
        &mut self,
        src: &Source,
        stage: &Stage,
        unique: &mut BTreeSet<PathBuf>,
        source_bytes: &mut u64,
    ) -> Res<&SharedSource> {
        self.get_in(src, &stage.dir, unique, source_bytes)
    }
    fn get_in(
        &mut self,
        src: &Source,
        snapshot_dir: &Path,
        unique: &mut BTreeSet<PathBuf>,
        source_bytes: &mut u64,
    ) -> Res<&SharedSource> {
        self.get_in_checked(src, snapshot_dir, unique, source_bytes, |_| Ok(()))
    }
    fn get_checked(
        &mut self,
        src: &Source,
        stage: &Stage,
        unique: &mut BTreeSet<PathBuf>,
        source_bytes: &mut u64,
        check_handle: impl FnOnce(&File) -> Res<()>,
    ) -> Res<&SharedSource> {
        self.get_in_checked(src, &stage.dir, unique, source_bytes, check_handle)
    }
    fn get_in_checked(
        &mut self,
        src: &Source,
        snapshot_dir: &Path,
        unique: &mut BTreeSet<PathBuf>,
        source_bytes: &mut u64,
        check_handle: impl FnOnce(&File) -> Res<()>,
    ) -> Res<&SharedSource> {
        let canonical = canonical_regular(&src.source_path)?;
        if let Some(old) = self.original.get_mut(&canonical) {
            if old.requested != src.source_path
                || old.first_index.is_none()
                || old.first_name.is_none()
                || src.source_part_index.is_none()
                || src.source_part_name.is_none()
                || old.snapshot.stamp.len() != src.bytes
                || old.plate.sha256 != src.sha256
                || !old.indices.insert(src.source_part_index.unwrap())
                || !old.names.insert(src.source_part_name.clone().unwrap())
            {
                return err("duplicate canonical original requires one identical reviewed path and disjoint explicitly named multipart parts");
            }
            old.shared = true;
        } else {
            if !unique.insert(canonical.clone()) {
                return err("joint contribution reuses a canonical original source across frames");
            }
            let plate = Plate {
                source_path: canonical.clone(),
                sha256: src.sha256.clone(),
            };
            let mut budget = src.bytes.min(*source_bytes);
            let snapshot = Snapshot::copy_checked(
                &plate,
                snapshot_dir.join(format!("reviewed-original-{}.exr", self.original.len())),
                &mut budget,
                check_handle,
            )?;
            if budget != 0 || snapshot.stamp.len() != src.bytes {
                return err("joint contribution original byte count changed");
            }
            *source_bytes = source_bytes
                .checked_sub(src.bytes)
                .ok_or("joint contribution encoded input bound")?;
            self.original.insert(
                canonical.clone(),
                SharedSource {
                    plate,
                    snapshot,
                    requested: src.source_path.clone(),
                    indices: src.source_part_index.into_iter().collect(),
                    names: src.source_part_name.clone().into_iter().collect(),
                    first_index: src.source_part_index,
                    first_name: src.source_part_name.clone(),
                    shared: false,
                },
            );
        }
        self.original
            .get(&canonical)
            .ok_or_else(|| "missing original snapshot".into())
    }
    fn finish(self, pins: &mut Vec<Pin>) -> Res<(usize, usize)> {
        let count = self.original.len();
        let mut shared = 0;
        for (_, s) in self.original {
            if s.shared {
                shared += 1;
            }
            s.snapshot.verify(&s.plate)?;
            if canonical_regular(&s.requested)? != s.plate.source_path {
                return err("joint contribution original alias changed");
            }
            std::fs::remove_file(&s.snapshot.path)?;
            pins.push(Pin {
                requested: s.requested,
                canonical: s.plate.source_path,
                bytes: s.snapshot.stamp.len(),
                sha256: s.plate.sha256,
                stamp: s.snapshot.stamp,
            });
        }
        Ok((count, shared))
    }
}
fn verify_part_identity(reader: &RawReader, src: &Source, shared: bool) -> Res<()> {
    if src
        .source_part_name
        .as_ref()
        .is_some_and(|n| Some(n) != reader.source.part_name.as_ref())
    {
        return err("reviewed original multipart part name does not match selected part index");
    }
    // Explicit name/index selections cannot inherit a missing physical
    // per-part chromaticity declaration in this strict source profile.
    if (shared || src.source_part_name.is_some())
        && (!reader.source.multipart || !reader.source.explicit_chromaticities)
    {
        return err(
            "reviewed named original multipart part requires physically declared chromaticities",
        );
    }
    if shared || src.source_part_name.is_some() {
        if reader.attrs.contains_key(b"multiView".as_slice()) {
            return err(
                "reviewed named original multipart part cannot carry ambiguous multi-view metadata",
            );
        }
        if let Some((kind, raw)) = reader.attrs.get(b"deepImageState".as_slice()) {
            if kind != b"deepImageState" || raw.len() != 1 || raw[0] > 3 {
                return err("unsupported original multipart deepImageState");
            }
        }
    }
    Ok(())
}
struct Reviewed {
    reader: RawReader,
    route: Route,
    audit: RawAudit,
    report: Value,
}
#[derive(Clone, Copy)]
struct Record {
    layer: usize,
    z: f32,
    back: f32,
    a: [f32; 4],
    rgb: [f32; 3],
}
#[derive(Clone, Copy)]
enum Kind {
    Rad(usize, usize),
    Abs(usize, usize),
    Joint(usize),
    Trans(usize),
    Affine(usize),
}
struct Field {
    ch: FlatAovChannel,
    kind: Kind,
}
fn fields(layers: &[String]) -> Vec<Field> {
    let mut fields = Vec::new();
    let mut add = |n: String, k: Kind, p_linear: bool| {
        fields.push(Field {
            ch: FlatAovChannel { name: n, p_linear },
            kind: k,
        })
    };
    for (i, l) in layers.iter().enumerate() {
        for k in 0..4 {
            add(format!("abs.{}.{}", l, C[k]), Kind::Abs(i, k), true);
            if k < 3 {
                add(format!("rad.{}.{}", l, C[k]), Kind::Rad(i, k), false);
            }
        }
    }
    for k in 0..4 {
        add(format!("ray.T{}", C[k]), Kind::Trans(k), true);
        if k < 3 {
            add(format!("joint.{}", C[k]), Kind::Joint(k), false);
        }
    }
    fields.sort_by(|a, b| a.ch.name.cmp(&b.ch.name));
    fields
}
#[derive(Default, Serialize)]
struct Stats {
    points: u64,
    volumes: u64,
    max_combined_samples: usize,
    max_f64_absorption_conservation_error: f64,
    max_float32_absorption_conservation_error: f64,
}
struct Pixel {
    rad: [[f32; 3]; 8],
    abs: [[f32; 4]; 8],
    joint: [f32; 3],
    trans: [f32; 4],
    beauty: [f32; 4],
}
fn pixel(
    records: &[Record],
    plates: usize,
    background: Option<&[f32]>,
    work: &mut usize,
    stats: &mut Stats,
    samples: &mut Vec<Sample>,
    weights: &mut Vec<f64>,
) -> Res<Pixel> {
    if records.len() > PER_PIXEL {
        return err("joint chromatic combined pixel exceeds 4096 original samples");
    }
    let n = records.len();
    let log = (usize::BITS - (2 * n).leading_zeros()) as usize;
    charge(work, plates + 1 + n * (24 + 4 * log))?;
    stats.max_combined_samples = stats.max_combined_samples.max(n);
    for r in records {
        if r.z == r.back {
            stats.points += 1;
        } else {
            stats.volumes += 1;
        }
    }
    if background
        .is_some_and(|b| b.len() != 4 || b[3] != 1. || b[..3].iter().any(|v| !v.is_finite()))
    {
        return err("optional joint finish backdrop must be finite RGB and exact opaque A");
    }
    let mut p = Pixel {
        rad: [[0.; 3]; 8],
        abs: [[0.; 4]; 8],
        joint: [0.; 3],
        trans: [0.; 4],
        beauty: [0., 0., 0., 1.],
    };
    for k in 0..4 {
        samples.clear();
        for r in records {
            samples.push(Sample {
                rgba: [0., 0., 0., r.a[k]],
                z: r.z,
                back: r.back,
            });
        }
        let t = math::visibility_weights_and_transmission(samples, &[], work, weights)?;
        if !t.is_finite() || !(0. ..=1.).contains(&t) {
            return err("invalid joint chromatic remaining transmission");
        }
        let mut absorbed = [Sum::default(); 8];
        let mut light = [Sum::default(); 8];
        let mut joint = Sum::default();
        for (r, &w) in records.iter().zip(weights.iter()) {
            absorbed[r.layer].product(w, r.a[k], work)?;
            if k < 3 {
                light[r.layer].product(w, r.rgb[k], work)?;
                joint.product(w, r.rgb[k], work)?;
            }
        }
        let mut total = Sum::default();
        // The numerical optical solve has f64 weights; original binary32
        // products are accumulated exactly without per-bin/plate rounding.
        total.weighted(1., t, work)?;
        for i in 0..plates {
            let v = absorbed[i].value();
            if !v.is_finite() || !(-1e-12..=1. + 1e-12).contains(&v) {
                return err("invalid plate absorbed coverage");
            }
            total.weighted(1., v, work)?;
            p.abs[i][k] = absorbed[i].f32(work)?.clamp(0., 1.);
            if k < 3 {
                p.rad[i][k] = light[i].f32(work)?;
            }
        }
        let error = (total.value() - 1.).abs();
        if error > 1e-10 {
            return err("joint component absorbed fractions and residual fail conservation");
        }
        stats.max_f64_absorption_conservation_error =
            stats.max_f64_absorption_conservation_error.max(error);
        p.trans[k] = t as f32;
        let storage = (f64::from(p.trans[k])
            + p.abs[..plates].iter().map(|a| f64::from(a[k])).sum::<f64>()
            - 1.)
            .abs();
        if storage > 2e-7 {
            return err("stored FLOAT absorbed fractions and residual fail conservation");
        }
        stats.max_float32_absorption_conservation_error =
            stats.max_float32_absorption_conservation_error.max(storage);
        if k < 3 {
            p.joint[k] = joint.f32(work)?;
            if let Some(b) = background {
                joint.product(t, b[k], work)?;
                p.beauty[k] = joint.f32(work)?;
            }
        }
    }
    Ok(p)
}
fn hash_row(h: &mut Sha256, planes: &[Vec<f32>]) {
    for p in planes {
        let mut b = Vec::with_capacity(p.len() * 4);
        for v in p {
            b.extend_from_slice(&v.to_le_bytes());
        }
        h.update(&b);
    }
}
/// Reopen the exact native uncompressed AOV layout and every FLOAT word
/// independently of the writer. This is a utility EXR, NOT ordinary RGBA.
fn verify_aov(
    path: &Path,
    layout: &Layout,
    fields: &[FlatAovChannel],
    expected_attrs: &Attrs,
    expected: &str,
) -> Res<()> {
    let mut f = BufReader::new(File::open(path)?);
    let a = read_single_flat_header(&mut f, false)?;
    if expected_attrs.iter().any(|(k, v)| a.get(k) != Some(v))
        || fixed(&a, b"compression", b"compression", 1)? != [0]
        || fixed(&a, b"lineOrder", b"lineOrder", 1)? != [0]
    {
        return err("joint native AOV metadata changed on reopen");
    }
    for (key, window) in [
        (b"dataWindow".as_slice(), layout.data),
        (b"displayWindow".as_slice(), layout.display),
    ] {
        if fixed(&a, key, b"box2i", 16)?
            != window
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect::<Vec<_>>()
        {
            return err("joint AOV raster changed on reopen");
        }
    }
    let (kind, ch) = a
        .get(b"channels".as_slice())
        .ok_or("missing native AOV channel declaration")?;
    let mut names = Vec::new();
    for c in fields {
        names.extend(c.name.as_bytes());
        names.push(0);
        names.extend(2i32.to_le_bytes());
        names.extend([u8::from(c.p_linear), 0, 0, 0]);
        names.extend(1i32.to_le_bytes());
        names.extend(1i32.to_le_bytes());
    }
    names.push(0);
    if kind != b"chlist" || *ch != names {
        return err("joint AOV channel words differ from exact profile");
    }
    if a.len() != expected_attrs.len() + 5 {
        return err("unexpected native AOV header metadata");
    }
    let offsets: Vec<u64> = (0..layout.h)
        .map(|_| Ok(u64::from_le_bytes(bytes(&mut f)?)))
        .collect::<Res<_>>()?;
    let mut h = Sha256::new();
    let mut row = vec![0u8; layout.w * fields.len() * 4];
    for (y, &offset) in offsets.iter().enumerate() {
        crate::guard::check();
        if f.stream_position()? != offset
            || i32::from_le_bytes(bytes(&mut f)?) != y as i32
            || u32::from_le_bytes(bytes(&mut f)?) as usize != row.len()
        {
            return err("joint AOV invalid scanline offset or size");
        }
        f.read_exact(&mut row)?;
        if row
            .chunks_exact(4)
            .any(|b| !f32::from_le_bytes(b.try_into().unwrap()).is_finite())
        {
            return err("nonfinite staged AOV value");
        }
        h.update(&row);
    }
    if f.read(&mut [0u8; 1])? != 0 || h.finish_hex() != expected {
        return err("joint AOV decoded FLOAT words or exact file extent disagree with producer");
    }
    Ok(())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    execute(a, false, false)
}
pub(super) fn run_groups(a: &Value) -> Res<Value> {
    execute(a, true, false)
}
pub(super) fn run_affine(a: &Value) -> Res<Value> {
    execute(a, false, true)
}
pub(super) fn apply_affine(a: &Value) -> Res<Value> {
    affine::apply(a)
}
fn execute(a: &Value, by_group: bool, affine_mode: bool) -> Res<Value> {
    let mut args = a.clone();
    let partition_input = if by_group {
        Some(serde_json::from_value(
            args.as_object_mut()
                .ok_or("expected contribution object")?
                .remove("groups")
                .ok_or("missing reviewed ID partition groups")?,
        )?)
    } else {
        None
    };
    let basis = if affine_mode {
        let o = args.as_object_mut().ok_or("expected affine shot object")?;
        let from: usize =
            serde_json::from_value(o.get("gamut").cloned().ok_or("missing source gamut")?)?;
        let to: usize =
            serde_json::from_value(o.remove("target_gamut").ok_or("missing target gamut")?)?;
        let adaptation: String = serde_json::from_value(
            o.remove("adaptation")
                .ok_or("missing explicit adaptation")?,
        )?;
        Some(affine::Basis::new(from, to, &adaptation)?)
    } else {
        None
    };
    let mut q: Shot = serde_json::from_value(args)?;
    let partition = partition_input
        .map(|g| Partition::admit(g, &q))
        .transpose()?;
    q.admit(partition.as_ref().map(|p| p.groups.len() + 1))?;
    let labels = partition
        .as_ref()
        .map(Partition::labels)
        .unwrap_or_else(|| q.plates.iter().map(|l| l.name.clone()).collect());
    let model = if affine_mode {
        affine::MODEL
    } else if by_group {
        GROUP_MODEL
    } else {
        MODEL
    };
    let schema = if affine_mode {
        affine::SCHEMA
    } else if by_group {
        GROUP_SCHEMA
    } else {
        SCHEMA
    };
    let mut spec = q.spec();
    if let Some(b) = &basis {
        spec.gamut = b.to;
    }
    spec.validate()?;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient joint contribution memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&q.output_dir)?;
    let mut beauty = if q.frames[0].opaque_background.is_some() {
        Some(OutputSequence::new(&stage.dir.join("beauty"), spec)?)
    } else {
        None
    };
    let mut pins = Vec::new();
    let mut unique = BTreeSet::new();
    let mut reg = None::<Layout>;
    let mut maps = vec![None::<Option<String>>; q.plates.len()];
    let mut source_bytes = MAX_BYTES;
    let mut decoded = MAX_BYTES;
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut output_bytes = TOTAL_OUTPUT;
    let mut work = MAX_WORK;
    let fields = if affine_mode {
        affine::fields()
    } else {
        fields(&labels)
    };
    let chans = fields.iter().map(|f| f.ch.clone()).collect::<Vec<_>>();
    let beauty_channels = ["A", "B", "G", "R"]
        .into_iter()
        .map(|n| FlatAovChannel {
            name: n.into(),
            p_linear: n == "A",
        })
        .collect::<Vec<_>>();
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for job in &q.frames {
        crate::guard::check();
        let mut input = Vec::<Reviewed>::new();
        let mut snapshots = FrameSnapshots::new();
        let mut retained = 0u64;
        let mut beauty_meta = None;
        for (i, l) in q.plates.iter().enumerate() {
            let src = job
                .sources
                .iter()
                .find(|s| s.plate == l.name)
                .ok_or("missing plate frame")?;
            let shared = snapshots.get(src, &stage, &mut unique, &mut source_bytes)?;
            let snapshot_path = shared.snapshot.path.clone();
            let shared_file = shared.shared;
            let free = available
                .checked_sub(retained)
                .filter(|v| *v > 0)
                .ok_or("joint contribution aggregate retained reader memory")?;
            let mut admission = limits;
            admission.memory_bytes = free;
            let restore = crate::resource_limits::install(admission);
            let reader = Reader::open_impl(
                &snapshot_path,
                src.source_part_index,
                false,
                None,
                limits.max_pixels,
                usize::try_from(sample_budget)?,
                (free / 256).min(524288) as usize,
                (free / 192).min(4194304) as usize,
                (free / 4).min(128 << 20) as usize,
                true,
            )?;
            drop(restore);
            let reader = RawReader::new(reader, None)?;
            verify_part_identity(&reader, src, shared_file)?;
            if let Some(b) = &basis {
                b.source(&reader)?;
            }
            let n = reader.source.declared_samples();
            sample_budget = sample_budget
                .checked_sub(n)
                .ok_or("joint contribution aggregate sample bound")?;
            decoded = decoded
                .checked_sub(reader.source.declared_bytes())
                .ok_or("joint contribution aggregate raw source byte bound")?;
            retained = retained
                .checked_add(reader.source.retained_chunks_bytes() as u64)
                .filter(|n| *n <= available)
                .ok_or("joint contribution retained reader bound")?;
            crate::resource_limits::reserve(usize::try_from(FIXED + retained)?)?;
            let mut view = q.view(l);
            let targets = partition
                .as_ref()
                .map_or_else(Vec::new, |p| p.matches_for(&l.name));
            view.selection = targets.iter().map(|(_, m)| m.components.clone()).collect();
            let fallback = partition.as_ref().map_or(i, Partition::fallback);
            let meta = attrs(&reader, &view, job.frame, true)?;
            if beauty_meta.is_none() {
                beauty_meta = Some(meta);
            }
            let layout = &reader.source.lay;
            if reg.as_ref().is_some_and(|o| o != layout) {
                return err(
                    "joint contribution color/raster registration differs across plates or frames",
                );
            }
            if reg.is_none() {
                reg = Some(layout.clone());
            }
            let route = Route::new(&reader, &view, l, &targets, fallback)?;
            let semantic = route.map.as_ref().map(|m| m.semantic_sha256.clone());
            if maps[i].as_ref().is_some_and(|s| s != &semantic) {
                return err("joint original plate IDManifest semantics changed across frames");
            }
            maps[i] = Some(semantic.clone());
            let audit = RawAudit::new(&reader.output_channels);
            let mut report = json!({"source":src,"declared_original_samples":n,"source_part_index":reader.source.part_index,"native_id_manifest_semantic_sha256":semantic,
                "original_compressed_id_manifest_sha256":reader.attrs.get(b"idManifest".as_slice()).map(|(_,b)|sha256_hex(b))});
            if src.source_part_name.is_some() {
                report["source_part_name"] = json!(reader.source.part_name);
            }
            if by_group {
                let map = route
                    .map
                    .as_ref()
                    .ok_or("missing original partition identity manifest")?;
                report["resolved_id_partitions"] = json!(map.rows.iter().zip(&targets).map(|(row,(bin,_))|
                    json!({"group":labels[*bin],"id":row.id,"components":row.components})).collect::<Vec<_>>());
            }
            input.push(Reviewed {
                reader,
                route,
                audit,
                report,
            });
        }
        let original_layout = reg.as_ref().ok_or("empty contribution raster")?;
        let target_layout = basis
            .as_ref()
            .map(|b| b.layout(original_layout))
            .transpose()?;
        let layout = target_layout.as_ref().unwrap_or(original_layout);
        let mut aov_meta = layout.meta.clone();
        let mut beauty_meta = beauty_meta.ok_or("missing contribution registration")?;
        if affine_mode {
            for k in original_layout.meta.keys() {
                beauty_meta.remove(k);
            }
            beauty_meta.extend(layout.meta.clone());
        }
        for key in [
            b"kimoPlateFrame".as_slice(),
            b"kimoPlateRateNum",
            b"kimoPlateRateDen",
        ] {
            aov_meta.insert(key.to_vec(), beauty_meta[key].clone());
        }
        if let Some(b) = &basis {
            b.tags(&mut aov_meta);
        } else {
            aov_meta.insert(
                TAG.to_vec(),
                (b"string".to_vec(), model.as_bytes().to_vec()),
            );
        }
        let path = stage.dir.join(format!("frame_{:08}.exr", job.frame));
        let picture = job
            .opaque_background
            .as_ref()
            .map(|b| {
                grade::background(
                    b,
                    layout,
                    spec,
                    job.frame,
                    &stage.dir.join("reviewed-background.exr"),
                    available.saturating_sub(retained),
                    &mut source_bytes,
                    &mut pins,
                )
            })
            .transpose()?;
        let bg_bytes = picture.as_ref().map_or(0, |p| p.d.len() as u64 * 4);
        let mut writer = FlatAovWriter::create(
            path.to_str().ok_or("invalid joint AOV path")?,
            layout,
            &chans,
            aov_meta.clone(),
        )?;
        let mut bw = beauty
            .as_ref()
            .map(|b| -> Res<_> {
                let path = b.frame_path(job.frame)?;
                FlatAovWriter::create(
                    path.to_str().ok_or("invalid joint beauty path")?,
                    layout,
                    &beauty_channels,
                    std::mem::take(&mut beauty_meta),
                )
            })
            .transpose()?;
        let mut stats = Stats::default();
        let mut errors = affine::ErrorReport::default();
        let mut membership = [0u64; 8];
        let mut h = Sha256::new();
        let mut bh = Sha256::new();
        let mut records = Vec::new();
        let mut samples = Vec::new();
        let mut weights = Vec::new();
        for y in 0..layout.h {
            crate::guard::check();
            let plan = input.iter().try_fold(
                retained
                    + bg_bytes
                    + writer.retained()
                    + bw.as_ref().map_or(0, FlatAovWriter::retained)
                    + (4 << 20)
                    + layout.w as u64 * chans.len() as u64 * 8,
                |n, x| {
                    n.checked_add(x.reader.plan(y))
                        .ok_or("joint contribution row memory overflow")
                },
            )?;
            if plan > available {
                return err("joint contribution aggregate native row/strip memory limit");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
            let mut rows = Vec::with_capacity(input.len());
            for i in &mut input {
                let row = i.reader.row(y)?;
                if let Some(ids) = i.route.ids {
                    ids.validate_row(&row)?;
                }
                i.audit.row(&row)?;
                rows.push(row);
            }
            let mut planes = vec![vec![0.; layout.w]; fields.len()];
            let mut bp = vec![vec![0.; layout.w]; 4];
            for x in 0..layout.w {
                if x % 256 == 0 {
                    crate::guard::check();
                }
                records.clear();
                for (i, row) in rows.iter().enumerate() {
                    let (lo, hi) = row.from_to(x, 1);
                    if records.len() + hi - lo > PER_PIXEL {
                        return err("joint contribution pixel sample limit exceeded");
                    }
                    for j in lo..hi {
                        let original = input[i].route.record(
                            &input[i].reader.output_channels,
                            row,
                            j,
                            q.plates[i].role,
                        )?;
                        if by_group {
                            charge(&mut work, 8)?;
                            membership[original.layer] += 1;
                        }
                        records.push(original);
                    }
                }
                let backing = picture.as_ref().map(|f| {
                    let at = (y * layout.w + x) * 4;
                    &f.d[at..at + 4]
                });
                if let Some(b) = &basis {
                    let p = affine::solve(
                        &records,
                        backing,
                        b,
                        &mut work,
                        &mut stats,
                        &mut samples,
                        &mut weights,
                        &mut errors,
                    )?;
                    for (f, plane) in fields.iter().zip(&mut planes) {
                        if let Kind::Affine(i) = f.kind {
                            plane[x] = p.values[i];
                        } else {
                            return err("invalid affine field route");
                        }
                    }
                    if bw.is_some() {
                        for v in p.beauty {
                            bh.update(&v.to_le_bytes());
                        }
                        for (j, v) in [p.beauty[3], p.beauty[2], p.beauty[1], p.beauty[0]]
                            .into_iter()
                            .enumerate()
                        {
                            bp[j][x] = v;
                        }
                    }
                    continue;
                }
                let p = pixel(
                    &records,
                    labels.len(),
                    backing,
                    &mut work,
                    &mut stats,
                    &mut samples,
                    &mut weights,
                )?;
                for (f, plane) in fields.iter().zip(&mut planes) {
                    plane[x] = match f.kind {
                        Kind::Rad(i, k) => p.rad[i][k],
                        Kind::Abs(i, k) => p.abs[i][k],
                        Kind::Joint(k) => p.joint[k],
                        Kind::Trans(k) => p.trans[k],
                        Kind::Affine(_) => return err("invalid legacy contribution field"),
                    };
                }
                if bw.is_some() {
                    for v in p.beauty {
                        bh.update(&v.to_le_bytes());
                    }
                    for (j, v) in [p.beauty[3], p.beauty[2], p.beauty[1], p.beauty[0]]
                        .into_iter()
                        .enumerate()
                    {
                        bp[j][x] = v;
                    }
                }
            }
            hash_row(&mut h, &planes);
            writer.row(&planes)?;
            if let Some(b) = bw.as_mut() {
                b.row(&bp)?;
            }
        }
        let mut per_plate = Vec::new();
        let mut total = 0u64;
        for i in input {
            let Reviewed {
                reader,
                route: _,
                audit,
                mut report,
            } = i;
            let n = reader.source.declared_samples();
            if reader.source.samples as u64 != n || audit.samples != n {
                return err("joint contribution did not consume every original record");
            }
            reader.source.unchanged()?;
            total += n;
            report["consumed_original_raw"] = audit.finish(&reader.output_channels);
            drop(reader);
            per_plate.push(report);
        }
        let (unique_snapshots, shared_snapshots) = snapshots.finish(&mut pins)?;
        drop(picture);
        if stats.points + stats.volumes != total {
            return err("joint contribution optical sample count differs from originals");
        }
        writer.finish()?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&path, None)?;
        let words = h.finish_hex();
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("joint contribution aggregate output size limit")?;
        verify_aov(&path, layout, &chans, &aov_meta, &words)?;
        let (now, after) = digest_file(&path, Some(stamp.len()))?;
        if !same_stamp(&stamp, &now) || after != sha {
            return err("joint contribution AOV changed on native reopen");
        }
        let file = path
            .file_name()
            .ok_or("missing native AOV filename")?
            .to_str()
            .ok_or("invalid AOV filename")?;
        frame_rows.push(json!({"frame":job.frame,"file":file,"bytes":stamp.len(),"sha256":sha}));
        let mut rep = json!({"frame":job.frame,"sources":per_plate,"stats":stats,"native_float_scanline_planes_f32le_sha256":words,"opaque_background":job.opaque_background});
        if affine_mode {
            rep["stored_affine_precision"] = serde_json::to_value(&errors)?;
        }
        if shared_snapshots > 0 {
            rep["unique_reviewed_deep_file_snapshots"] = json!(unique_snapshots);
            rep["shared_multipart_file_snapshots"] = json!(shared_snapshots);
        }
        if by_group {
            if membership.iter().sum::<u64>() != total {
                return err("ID partition original record count is not exhaustive");
            }
            rep["partition_sample_counts"] =
                json!(labels.iter().zip(membership).collect::<BTreeMap<_, _>>());
        }
        if let Some(b) = bw {
            b.finish()?;
            let row = beauty
                .as_mut()
                .ok_or("missing beauty package")?
                .record_frame(job.frame, Some(&bh.finish_hex()))?;
            rep["ordinary_beauty"] = serde_json::to_value(row)?;
        }
        reports.push(rep);
        files.push((path, stamp.len(), sha));
    }
    let finished=beauty.map(|b|b.finish(json!({"model":model,"profile":"ordinary_opaque_scene_linear_from_joint_original_samples_and_full_rgb_residual","parent_manifest":"../manifest.json"}))).transpose()?;
    let beauty_manifest = if let Some(b) = finished {
        let dir = stage.dir.join("beauty");
        for row in b.frames {
            output_bytes = output_bytes
                .checked_sub(row.bytes)
                .ok_or("joint package beauty bytes exceed bound")?;
            files.push((dir.join(row.file), row.bytes, row.sha256));
        }
        for (name, sha) in [
            ("manifest.json", b.manifest_sha256.clone()),
            ("provenance.json", b.provenance_sha256.clone()),
        ] {
            let p = dir.join(name);
            let (stamp, h) = digest_file(&p, None)?;
            if h != sha {
                return err("nested joint beauty manifest changed");
            }
            files.push((p, stamp.len(), sha));
        }
        Some(
            json!({"directory":"beauty","manifest_sha256":b.manifest_sha256,"provenance_sha256":b.provenance_sha256}),
        )
    } else {
        None
    };
    let mut m = json!({"schema":schema,"width":q.width,"height":q.height,"first_frame":q.first_frame,"rate":{"num":q.rate.num,"den":q.rate.den},
        "gamut":q.gamut,"reference_white_nits":q.reference_white_nits,"plates":q.plates,"frames":frame_rows,"beauty":beauty_manifest,"storage":"float32","profile":"named_additive_radiance_absorbed_fractions_and_full_transmission_not_over"});
    let mut p = json!({"model":model,"scope":"all original depth events participate together per R/G/B/general A; named rad layers additive only, abs layers absorbed ray fractions (not compositing alpha); holdout emits zero; ray.T* full remaining transmission",
        "joint_radiance":"direct original-weighted accumulation; never sum rounded plate FLOAT words to reconstruct HDR joint result",
        "identity_policy":"every explicitly declared native ID word checked against original stable manifest; derived AOV contains no object-ID or scalar alpha proxy",
        "source_snapshot_and_final_rehash_verified":true,"aggregate_original_samples":limits.max_samples.min(MAX_SAMPLES)-sample_budget,"aggregate_source_decoded_bytes":MAX_BYTES-decoded,"aggregate_work":MAX_WORK-work,"frames":reports});
    if let Some(b) = &basis {
        m["profile"] = json!("full_signed_affine_target_transport_not_picture_or_alpha");
        m["target_gamut"] = json!(b.to);
        m["adaptation"] = json!("bradford");
        p["scope"]=json!("original joint point/volume optics only in one reviewed renderer basis, full target RGB affine transport; general A separate, not OVER");
        p["basis"] = b.provenance();
        p["joint_radiance"]=json!("target radiance and direct opaque beauty use original binary64 weights and unrounded expansion products; utility stores independently rounded finite FLOAT coefficients; reapply precision is explicitly bounded, not exact original solve");
        p["precision_scope"]=json!("conservative coefficient FLOAT storage and output rounding bound relative to the internal finite binary64 optical/matrix model, not a physical measurement or spectral error guarantee");
    }
    if let Some(partition) = partition {
        m["groups"] = serde_json::to_value(&partition.groups)?;
        m["partition_labels"] = json!(labels);
        p["joint_radiance"] = json!("direct original-weighted accumulation; never sum rounded group FLOAT words to reconstruct HDR joint result");
        p["partition_policy"] = json!("exact complete stable IDManifest tuple, scoped to its reviewed original plate; disjoint named bins plus exhaustive other; all original samples participate in a single shared optical solve");
    }
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    let expected_top = q.frames.len() + 2 + usize::from(beauty_manifest.is_some());
    if std::fs::read_dir(&stage.dir)?.count() != expected_top {
        return err("unexpected joint contribution package stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("joint contribution staged member SHA changed before publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_originals(&pins)?;
    let dest = stage.dest.clone();
    let synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":files[files.len()-2].2,"provenance_sha256":files[files.len()-1].2,"parent_directory_synced":synced,"manifest":m},"proof":p}),
    )
}
