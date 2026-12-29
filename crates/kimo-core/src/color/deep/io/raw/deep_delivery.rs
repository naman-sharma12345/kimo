//! Native downstream deep shot delivery. Do not bake visibility into sample
//! color, sort/tidy samples, or substitute the ordinary sequence manifest.
use super::super::chromatic::{Optical, PROFILE, TAG};
use super::*;
use crate::ext::verified_project_package as publish;
use std::io;
use std::sync::atomic::AtomicU64;

#[path = "chromatic_depth_bands.rs"]
mod depth_bands;
pub(super) fn run_bands(a: &Value) -> Res<Value> {
    depth_bands::run(a)
}
#[path = "light_space_shadow.rs"]
mod light_space_shadow;
pub(super) fn run_light_space_shadow(a: &Value) -> Res<Value> {
    light_space_shadow::run(a)
}
#[path = "asset_patch.rs"]
mod asset_patch;
pub(super) fn run_asset_patch(a: &Value) -> Res<Value> { asset_patch::run(a) }
#[path = "diffuse_texture.rs"]
mod diffuse_texture;
pub(super) fn run_diffuse_texture(a: &Value) -> Res<Value> { diffuse_texture::run(a) }
const MODEL: &str = "reviewed_native_chromatic_deep_delivery_v1";
const SCHEMA: &str = "kimo.verified-deep-exr-sequence.1";
const MAX_JSON: u64 = 8 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) struct Stage {
    pub(super) dir: PathBuf,
    pub(super) dest: PathBuf,
    published: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
impl Stage {
    pub(super) fn new(dest: &Path) -> Res<Self> {
        if !cfg!(any(target_os = "linux", windows))
            || !dest.is_absolute()
            || dest.to_str().is_none_or(|s| s.len() > 4096)
        {
            return err("native deep delivery requires an absolute Windows/Linux destination");
        }
        let parent = dest.parent().ok_or("missing deep delivery parent")?;
        if !std::fs::symlink_metadata(parent)?.file_type().is_dir() {
            return err("deep delivery requires a real directory parent");
        }
        let parent = parent.canonicalize()?;
        let dest = parent.join(
            dest.file_name()
                .ok_or("missing delivery directory filename")?,
        );
        match std::fs::symlink_metadata(&dest) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return err("deep delivery destination exists; never overwrite"),
            Err(e) => return Err(e.into()),
        }
        for _ in 0..64 {
            let dir = parent.join(format!(
                ".kimo-deep-delivery-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        dir,
                        dest,
                        published: false,
                    })
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        err("could not allocate native deep delivery staging directory")
    }
    pub(super) fn commit(mut self) -> Res<bool> {
        crate::guard::check();
        publish::publish(&self.dir, &self.dest)?;
        self.published = true;
        Ok(cfg!(unix)
            && self
                .dest
                .parent()
                .is_some_and(|p| publish::sync_dir(p).is_ok()))
    }
}
#[derive(Clone, Copy)]
enum Edit {
    Radiance([f32; 3]),
    Density(f32),
    LightGroups,
}
impl Edit {
    fn density(self) -> bool {
        matches!(self, Self::Density(_))
    }
}
struct Config {
    shot: Request,
    edit: Edit,
    tile: Option<[usize; 2]>,
    compression: OutputCompression,
    groups: Vec<LightGroup>,
}
const GROUP_CONTRACT: &str = "reviewed_disjoint_component_associated_contributions_in_beauty";
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LightGroup {
    name: String,
    gain_rgb: [f64; 3],
}
struct GroupRoute {
    slots: [usize; 3],
    gain: [f64; 3],
}
fn bind_groups(reader: &RawReader, route: &Routes, groups: &[LightGroup]) -> Res<Vec<GroupRoute>> {
    if groups.is_empty() {
        return Ok(vec![]);
    }
    let ch = &reader.output_channels;
    if route.rgba[..3]
        .iter()
        .any(|&i| ch[i].kind != 2 || ch[i].p_linear != 0)
    {
        return err("chromatic recorded light groups require original FLOAT color beauty");
    }
    let mut claimed = BTreeSet::new();
    let mut bound = Vec::with_capacity(groups.len());
    for g in groups {
        let mut slots = [0; 3];
        for (i, c) in ["R", "G", "B"].into_iter().enumerate() {
            let n = format!("{}.{c}", g.name);
            let slot = ch
                .iter()
                .position(|c| c.name == n.as_bytes())
                .ok_or("missing complete reviewed original light-group RGB triple")?;
            if ch[slot].kind != 2
                || ch[slot].p_linear != 0
                || route.ids.contains(slot)
                || !claimed.insert(slot)
            {
                return err(
                    "recorded light groups require distinct native FLOAT RGB color channels",
                );
            }
            slots[i] = slot;
        }
        bound.push(GroupRoute {
            slots,
            gain: g.gain_rgb,
        });
    }
    Ok(bound)
}
fn config(a: &Value, density: bool, light: bool) -> Res<Config> {
    let mut v = a.clone();
    let obj = v.as_object_mut().ok_or("expected delivery arguments")?;
    let tile: Option<[usize; 2]> = obj
        .remove("tile_size")
        .map(serde_json::from_value)
        .transpose()?;
    if tile.is_some_and(|t| t.iter().any(|n| !(1..=1024).contains(n))) {
        return err("invalid native deep tile size");
    }
    let compression = obj
        .remove("compression")
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or(OutputCompression::Zips);
    let mut groups = if light {
        if obj.contains_key("gain_rgb")
            || obj.contains_key("density_scale")
            || obj
                .remove("additive_group_contract")
                .and_then(|x| x.as_str().map(str::to_owned))
                .as_deref()
                != Some(GROUP_CONTRACT)
        {
            return err("recorded light-group delivery requires explicit reviewed disjoint additive component association, not beauty gain or density");
        }
        let mut groups: Vec<LightGroup> = serde_json::from_value(
            obj.remove("groups")
                .ok_or("missing original recorded light groups")?,
        )?;
        if !(1..=8).contains(&groups.len()) {
            return err("requires 1..8 complete reviewed original light groups");
        }
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        let mut seen = BTreeSet::new();
        for g in &groups {
            let n = &g.name;
            if n.is_empty()
                || n.len() > 32
                || !n.as_bytes()[0].is_ascii_alphabetic()
                || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || !seen.insert(n.to_ascii_lowercase())
                || g.gain_rgb.iter().any(|v| !(0. ..=64.).contains(v))
            {
                return err("requires uniquely named bounded original light groups and finite RGB gains in [0,64]");
            }
        }
        obj.insert("gain_rgb".into(), json!([1., 1., 1.]));
        groups
    } else {
        vec![]
    };
    // Canonicalize a reviewed negative zero gain to +0.
    for g in &mut groups {
        for v in &mut g.gain_rgb {
            if *v == 0. {
                *v = 0.;
            }
        }
    }
    let density_scale = if density {
        if obj.contains_key("gain_rgb")
            || obj
                .remove("density_contract")
                .and_then(|v| v.as_str().map(str::to_owned))
                .as_deref()
                != Some("scale_homogeneous_interval_extinction_and_emission_density")
        {
            return err("density delivery requires explicit homogeneous interval extinction/emission-density contract, not RGB gains or point coverage");
        }
        let d = obj
            .remove("density_scale")
            .and_then(|v| v.as_f64())
            .ok_or("missing finite density scale")?;
        if !(0. ..=64.).contains(&d) || (d > 0. && d as f32 == 0.) {
            return err("density scale must be representable positive binary32 or zero in [0,64]");
        }
        obj.insert("gain_rgb".into(), json!([1., 1., 1.]));
        Some(if d == 0. { 0. } else { d as f32 })
    } else {
        None
    };
    let (shot, gs) = grade::request(&v)?;
    if gs.backings.iter().any(Option::is_some) {
        return err("native deep delivery never accepts backdrop or flattens optical transport");
    }
    if v["frames"]
        .as_array()
        .is_some_and(|f| f.iter().any(|r| r.get("opaque_background").is_some()))
    {
        return err("native deep delivery rejects any backing field");
    }
    shot.admit(true)?;
    let gain = gs.gain.map(|v| if v == 0. { 0. } else { v });
    Ok(Config {
        shot,
        edit: if light {
            Edit::LightGroups
        } else {
            density_scale
                .map(Edit::Density)
                .unwrap_or(Edit::Radiance(gain))
        },
        tile,
        compression,
        groups,
    })
}
fn delivery_metadata(reader: &RawReader, req: &Request, frame: i64) -> Res<Attrs> {
    let mut out = attrs(reader, req, frame, true)?;
    // Preserve actual original manifest compressed attribute, not newly
    // encoded equivalent semantic metadata. Mapping has already parsed it.
    out.insert(
        b"idManifest".to_vec(),
        reader
            .attrs
            .get(b"idManifest".as_slice())
            .ok_or("missing original standard manifest")?
            .clone(),
    );
    out.insert(TAG.to_vec(), (b"string".to_vec(), PROFILE.to_vec()));
    out.insert(
        b"kimoAlphaMode".to_vec(),
        (b"string".to_vec(), b"component_associated".to_vec()),
    );
    if let Some(rate) = reader.attrs.get(b"framesPerSecond".as_slice()) {
        out.insert(b"framesPerSecond".to_vec(), rate.clone());
    }
    // A declared deep state must be a valid standard enum. No state inferred
    // from sample order, which is never changed by this RGB-only edit.
    if let Some((kind, raw)) = reader.attrs.get(b"deepImageState".as_slice()) {
        if kind != b"deepImageState" || raw.len() != 1 || raw[0] > 3 {
            return err("invalid original deepImageState");
        }
        out.insert(b"deepImageState".to_vec(), (kind.clone(), raw.clone()));
    }
    Ok(out)
}
fn same_channels(a: &[Channel], b: &[Channel]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name && x.kind == y.kind && x.size == y.size && x.p_linear == y.p_linear
        })
}
fn rgba_float(reader: &RawReader, route: &Routes, density: bool) -> Res<()> {
    if route.rgba[..3]
        .iter()
        .any(|&i| reader.output_channels[i].kind != 2)
    {
        return err("native deep delivery requires original FLOAT RGB; no HALF promotion or implicit quantization");
    }
    if density
        && route
            .component_a
            .ok_or("missing component opacity")?
            .into_iter()
            .chain([route.rgba[3]])
            .any(|i| reader.output_channels[i].kind != 2)
    {
        return err("chromatic density delivery requires original FLOAT A/AR/AG/AB; no implicit HALF promotion");
    }
    Ok(())
}
/// Scale the homogeneous optical density and emitted source term together;
/// never infer coverage reduction for a point. Extinction uses expm1/log1p
/// so low optical thickness remains accurate. A finite original tau must
/// remain representable as a finite positive native FLOAT opacity when
/// the multiplier is positive; don't silently turn extinction into exact
/// transparency or infinite optical depth at a binary32 endpoint.
fn density_component(a: f32, source: f32, scale: f32) -> Res<(f32, f32)> {
    if scale == 1. {
        return Ok((a, source));
    }
    if a == 1. {
        return if scale == 0. {
            err("zero times infinite original optical density is ambiguous")
        } else {
            Ok((a, source))
        };
    }
    if a == 0. {
        let v = (f64::from(source) * f64::from(scale)) as f32;
        return if v.is_finite() {
            Ok((a, v))
        } else {
            err("chromatic zero-extinction emission density exceeds finite FLOAT storage")
        };
    }
    if scale == 0. {
        return Ok((0., source * 0.));
    }
    let a64 = f64::from(a);
    let scaled = -((f64::from(scale) * (-a64).ln_1p()).exp_m1());
    let native = scaled as f32;
    if !scaled.is_finite() || !(0. < native && native < 1.) {
        return err("finite positive homogeneous extinction rounds to a transparent or infinitely opaque FLOAT endpoint");
    }
    let v = (f64::from(source) * (scaled / a64)) as f32;
    if !v.is_finite() {
        return err("chromatic associated density radiance exceeds finite FLOAT storage");
    }
    Ok((native, v))
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct RawProof {
    pixel_sample_counts_u32le_sha256: String,
    native_planes_sha256: BTreeMap<String, String>,
    selected_rgb_bytes_sha256: String,
    unselected_rgb_bytes_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opacity_bytes_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unselected_opacity_bytes_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_group_rgb_bytes_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unselected_group_rgb_bytes_sha256: Option<String>,
    sample_records: u64,
    selected_records: u64,
}
struct Audit {
    counts: Sha256,
    channels: Vec<Sha256>,
    selected: Sha256,
    other: Sha256,
    selected_a: Option<Sha256>,
    other_a: Option<Sha256>,
    selected_groups: Option<Sha256>,
    other_groups: Option<Sha256>,
    n: u64,
    picks: u64,
}
impl Audit {
    fn new(ch: &[Channel], density: bool, light: bool) -> Self {
        Self {
            counts: Sha256::new(),
            channels: ch.iter().map(|_| Sha256::new()).collect(),
            selected: Sha256::new(),
            other: Sha256::new(),
            selected_a: density.then(Sha256::new),
            other_a: density.then(Sha256::new),
            selected_groups: light.then(Sha256::new),
            other_groups: light.then(Sha256::new),
            n: 0,
            picks: 0,
        }
    }
    fn native(&mut self, row: &RawRow) -> Res<()> {
        let mut lo = 0;
        for &hi in &row.ends {
            let n = hi
                .checked_sub(lo)
                .filter(|n| *n <= PER_PIXEL)
                .ok_or("deep delivery pixel sample bound exceeded")?;
            self.counts.update(&u32::try_from(n)?.to_le_bytes());
            lo = hi;
        }
        self.n += row.n() as u64;
        for (h, raw) in self.channels.iter_mut().zip(&row.planes) {
            h.update(raw);
        }
        Ok(())
    }
    fn rgb(&mut self, selected: bool, words: &[[u8; 4]; 3]) {
        let h = if selected {
            self.picks += 1;
            &mut self.selected
        } else {
            &mut self.other
        };
        for b in words {
            h.update(b);
        }
    }
    fn opacity(&mut self, picked: bool, alphas: [f32; 4]) {
        let h = if picked {
            self.selected_a.as_mut()
        } else {
            self.other_a.as_mut()
        };
        if let Some(h) = h {
            for a in alphas {
                h.update(&a.to_le_bytes());
            }
        }
    }
    fn group_words(&mut self, picked: bool, values: &[[f32; 3]]) {
        let h = if picked {
            self.selected_groups.as_mut()
        } else {
            self.other_groups.as_mut()
        };
        if let Some(h) = h {
            for v in values.iter().flatten() {
                h.update(&v.to_le_bytes());
            }
        }
    }
    fn finish(self, ch: &[Channel]) -> Res<RawProof> {
        let native_planes_sha256 = ch
            .iter()
            .zip(self.channels)
            .map(|(c, h)| Ok((String::from_utf8(c.name.clone())?, h.finish_hex())))
            .collect::<Res<_>>()?;
        Ok(RawProof {
            pixel_sample_counts_u32le_sha256: self.counts.finish_hex(),
            native_planes_sha256,
            selected_rgb_bytes_sha256: self.selected.finish_hex(),
            unselected_rgb_bytes_sha256: self.other.finish_hex(),
            selected_opacity_bytes_sha256: self.selected_a.map(Sha256::finish_hex),
            unselected_opacity_bytes_sha256: self.other_a.map(Sha256::finish_hex),
            selected_group_rgb_bytes_sha256: self.selected_groups.map(Sha256::finish_hex),
            unselected_group_rgb_bytes_sha256: self.other_groups.map(Sha256::finish_hex),
            sample_records: self.n,
            selected_records: self.picks,
        })
    }
}
/// Native points/volumes remain exactly where they were. This is an original
/// radiance edit, including hidden selected samples, not baked visibility.
fn row_edit(
    row: &mut RawRow,
    ch: &[Channel],
    route: &Routes,
    map: &Mapping,
    edit: Edit,
    groups: &[GroupRoute],
    apply: bool,
    before: &mut Audit,
    after: Option<&mut Audit>,
    work: &mut usize,
) -> Res<()> {
    route.ids.validate_row(row)?;
    let slots = route.component_a.ok_or("component channels missing")?;
    let back = route.back.ok_or("ZBack missing")?;
    charge(
        work,
        row.ends.len() + row.n() * (if edit.density() { 48 } else { 20 } + groups.len() * 9),
    )?;
    before.native(row)?;
    let mut after = after;
    for j in 0..row.n() {
        if j % 1024 == 0 {
            crate::guard::check();
        }
        let identity = route.ids.read(row, j)?;
        if map.known.binary_search(&identity).is_err() {
            return err("native delivery has undeclared sample identity");
        }
        let picked = map.selected.contains(&identity);
        let get = |i| Optical::value(ch, row, i, j);
        let z = get(route.z)?;
        let zb = get(back)?;
        if z < 0. || zb < z {
            return err("native delivery requires nonnegative Z and ZBack >= Z");
        }
        let alpha_slots = [slots[0], slots[1], slots[2], route.rgba[3]];
        let alphas = [
            get(alpha_slots[0])?,
            get(alpha_slots[1])?,
            get(alpha_slots[2])?,
            get(alpha_slots[3])?,
        ];
        for alpha in alphas {
            if !(0. ..=1.).contains(&alpha) {
                return err("native deep component/general opacity outside [0,1]");
            }
        }
        let rgb = [
            get(route.rgba[0])?,
            get(route.rgba[1])?,
            get(route.rgba[2])?,
        ];
        let mut words = [[0u8; 4]; 3];
        for (k, slot) in route.rgba[..3].iter().enumerate() {
            words[k] = row.planes[*slot][j * 4..(j + 1) * 4].try_into()?;
        }
        before.rgb(picked, &words);
        if edit.density() && picked && z == zb {
            return err("selected native point/coverage sample is not a homogeneous interval; refusing density edit");
        }
        let mut group_values = [[0.; 3]; 8];
        for (i, g) in groups.iter().enumerate() {
            for c in 0..3 {
                group_values[i][c] = get(g.slots[c])?;
            }
        }
        before.group_words(picked, &group_values[..groups.len()]);
        before.opacity(picked, alphas);
        let mut out_a = alphas;
        if apply && picked {
            match edit {
                Edit::Radiance(g) => {
                    for k in 0..3 {
                        // Exact binary32×binary32 product in binary64, one IEEE
                        // nearest-even FLOAT storage round. Preserve native signed
                        // zero and unselected RGB byte-for-byte; refuse infinity.
                        if g[k] == 1. {
                            continue;
                        }
                        let v = (f64::from(rgb[k]) * f64::from(g[k])) as f32;
                        if !v.is_finite() {
                            return err(
                                "selected original deep radiance gain exceeds finite FLOAT storage",
                            );
                        }
                        words[k] = v.to_le_bytes();
                        row.planes[route.rgba[k]][j * 4..(j + 1) * 4].copy_from_slice(&words[k]);
                    }
                }
                Edit::LightGroups => {
                    for k in 0..3 {
                        let mut terms = [(0., 1.); 8];
                        for (i, g) in groups.iter().enumerate() {
                            terms[i] = (group_values[i][k], g.gain[k]);
                        }
                        let mut n = u64::try_from(*work)?;
                        let (v, values) = super::super::light_groups::reweight_component(
                            rgb[k],
                            &terms[..groups.len()],
                            &mut n,
                        )?;
                        *work = usize::try_from(n)?;
                        words[k] = v.to_le_bytes();
                        row.planes[route.rgba[k]][j * 4..(j + 1) * 4].copy_from_slice(&words[k]);
                        for (i, g) in groups.iter().enumerate() {
                            group_values[i][k] = values[i];
                            row.planes[g.slots[k]][j * 4..(j + 1) * 4]
                                .copy_from_slice(&values[i].to_le_bytes());
                        }
                    }
                }
                Edit::Density(scale) => {
                    for k in 0..4 {
                        let source = if k < 3 { rgb[k] } else { 0. };
                        let (a, v) = density_component(alphas[k], source, scale)?;
                        out_a[k] = a;
                        row.planes[alpha_slots[k]][j * 4..(j + 1) * 4]
                            .copy_from_slice(&a.to_le_bytes());
                        if k < 3 {
                            words[k] = v.to_le_bytes();
                            row.planes[route.rgba[k]][j * 4..(j + 1) * 4]
                                .copy_from_slice(&words[k]);
                        }
                    }
                }
            }
        }
        if let Some(a) = after.as_mut() {
            a.rgb(picked, &words);
            a.opacity(picked, out_a);
            a.group_words(picked, &group_values[..groups.len()]);
        }
    }
    if let Some(a) = after {
        a.native(row)?;
    }
    Ok(())
}
fn check_preserved(
    before: &RawProof,
    after: &RawProof,
    density: bool,
    groups: &[LightGroup],
) -> Res<()> {
    let mut edited = BTreeSet::new();
    for g in groups {
        for (i, c) in ["R", "G", "B"].iter().enumerate() {
            if g.gain_rgb[i] != 1. {
                edited.insert(format!("{}.{c}", g.name));
            }
        }
    }
    if before.pixel_sample_counts_u32le_sha256 != after.pixel_sample_counts_u32le_sha256
        || before.sample_records != after.sample_records
        || before.selected_records != after.selected_records
        || before.unselected_rgb_bytes_sha256 != after.unselected_rgb_bytes_sha256
        || before.unselected_opacity_bytes_sha256 != after.unselected_opacity_bytes_sha256
        || before.unselected_group_rgb_bytes_sha256 != after.unselected_group_rgb_bytes_sha256
        || before.native_planes_sha256.iter().any(|(name, digest)| {
            !(matches!(name.as_str(), "R" | "G" | "B")
                || (density && matches!(name.as_str(), "A" | "AR" | "AG" | "AB"))
                || edited.contains(name))
                && after.native_planes_sha256.get(name) != Some(digest)
        })
    {
        return err("native deep delivery changed original sample structure, unselected radiance, depths, opacities or ID words");
    }
    Ok(())
}
pub(super) fn open(
    path: &Path,
    part: Option<usize>,
    available: u64,
    samples: u64,
    max_pixels: u64,
) -> Res<RawReader> {
    let mut admission = crate::resource_limits::current();
    admission.memory_bytes = available;
    let restore = crate::resource_limits::install(admission);
    let r = Reader::open_impl(
        path,
        part,
        false,
        None,
        max_pixels,
        usize::try_from(samples)?,
        (available / 256).min(524288) as usize,
        (available / 192).min(4194304) as usize,
        (available / 4).min(128 << 20) as usize,
        true,
    )?;
    drop(restore);
    RawReader::new(r, None)
}
pub(super) fn reserve_row(reader: &RawReader, y: usize, writer_bytes: u64, available: u64) -> Res<()> {
    let need = (reader.source.retained_chunks_bytes() as u64)
        .checked_add(reader.plan(y))
        .and_then(|n| n.checked_add(writer_bytes))
        .and_then(|n| n.checked_add(2 << 20))
        .ok_or("native delivery row memory plan overflow")?;
    if need > available {
        return err("native deep delivery row/writer exceeds memory budget");
    }
    crate::resource_limits::reserve(usize::try_from(need + FIXED_MEMORY)?)?;
    Ok(())
}
pub(super) fn json_file(path: &Path, v: &Value) -> Res<(u64, String)> {
    // Profile bounds (<=128 rows, <=11 planes per view, <4KiB source
    // paths) are small; keep the serialized manifest additionally bounded.
    let bytes = serde_json::to_vec_pretty(v)?;
    if bytes.len() as u64 > MAX_JSON {
        return err("native delivery JSON size bound exceeded");
    }
    let mut f = File::create_new(path)?;
    f.write_all(&bytes)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    drop(f);
    let (stamp, h) = digest_file(path, Some(bytes.len() as u64 + 1))?;
    let reopened: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if &reopened != v {
        return err("native deep delivery JSON changed on reopen");
    }
    Ok((stamp.len(), h))
}
pub(super) fn run(a: &Value) -> Res<Value> {
    run_inner(a, false, false)
}
pub(super) fn run_density(a: &Value) -> Res<Value> {
    run_inner(a, true, false)
}
pub(super) fn run_light_groups(a: &Value) -> Res<Value> {
    run_inner(a, false, true)
}
fn run_inner(a: &Value, density: bool, light: bool) -> Res<Value> {
    let c = config(a, density, light)?;
    let req = &c.shot;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED_MEMORY)
        .filter(|v| *v > 0)
        .ok_or("insufficient native deep delivery memory")?;
    crate::resource_limits::reserve(FIXED_MEMORY as usize)?;
    let stage = Stage::new(&req.output_dir)?;
    let scratch = stage.dir.join("reviewed-original.exr");
    let mut originals = Vec::new();
    let mut unique = BTreeSet::new();
    let mut mapping_ref = None::<(String, Vec<Selected>, &'static str)>;
    let mut registration = None::<Layout>;
    let mut channel_ref = None::<Vec<Channel>>;
    let mut source_bytes = MAX_BYTES;
    let mut output_bytes = MAX_BYTES;
    let mut decoded_bytes = MAX_BYTES;
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut frames = Vec::new();
    let mut proofs = Vec::new();
    let mut files = Vec::new();
    for job in &req.frames {
        crate::guard::check();
        let canonical = canonical_regular(&job.source_path)?;
        if !unique.insert(canonical.clone()) {
            return err("native deep delivery reuses a canonical original path");
        }
        let plate = Plate {
            source_path: canonical.clone(),
            sha256: job.sha256.clone(),
        };
        let mut row_budget = job.bytes.min(source_bytes);
        let snapshot = Snapshot::copy(&plate, scratch.clone(), &mut row_budget)?;
        if snapshot.stamp.len() != job.bytes || row_budget != 0 {
            return err("native deep delivery original bytes differ from reviewed frame");
        }
        source_bytes = source_bytes
            .checked_sub(job.bytes)
            .ok_or("native deep source byte budget")?;
        let mut reader = open(
            &scratch,
            req.source_part_index,
            available,
            sample_budget,
            limits.max_pixels,
        )?;
        let declared = reader.source.declared_samples();
        let decoded = reader.source.declared_bytes();
        sample_budget = sample_budget
            .checked_sub(declared)
            .ok_or("native delivery total source sample limit")?;
        decoded_bytes = decoded_bytes
            .checked_sub(decoded)
            .ok_or("native delivery total decoded byte limit")?;
        crate::resource_limits::reserve(usize::try_from(
            FIXED_MEMORY + reader.source.retained_chunks_bytes() as u64,
        )?)?;
        let route = Routes::new_with_extra(&reader, req, true, c.groups.len() * 3)?;
        let groups = bind_groups(&reader, &route, &c.groups)?;
        rgba_float(&reader, &route, density)?;
        let map = mapping(&reader, req)?;
        if mapping_ref
            .as_ref()
            .is_some_and(|(h, _, _)| h != &map.semantic_sha256)
        {
            return err("native deep delivery IDManifest semantics changed across shot");
        }
        if mapping_ref.is_none() {
            mapping_ref = Some((map.semantic_sha256.clone(), map.rows.clone(), map.lifetime));
        }
        let layout = reader.source.lay.clone();
        if registration.as_ref().is_some_and(|l| l != &layout) {
            return err("native deep delivery registration changed across shot");
        }
        if registration.is_none() {
            registration = Some(layout.clone());
        }
        // Native channel storage may differ between frames (e.g. HALF ZBack
        // on one part). Preserve each frame's channel declaration exactly.
        let channels = reader.output_channels.clone();
        if let Some(ref ch) = channel_ref {
            if ch
                .iter()
                .map(|c| &c.name)
                .ne(channels.iter().map(|c| &c.name))
            {
                return err("native deep delivery channel names changed across shot");
            }
        } else {
            channel_ref = Some(channels.clone());
        }
        let header = delivery_metadata(&reader, req, job.frame)?;
        let manifest_sha = sha256_hex(&header[b"idManifest".as_slice()].1);
        let name = format!("frame_{:08}.exr", job.frame);
        let dest = stage.dir.join(&name);
        let mut writer = RawWriter::create(
            dest.to_str().ok_or("invalid native delivery stage path")?,
            &layout,
            &channels,
            header.clone(),
            c.tile,
            (available / 192).min(4194304) as usize,
            (available / 4).min(128 << 20) as usize,
            c.compression,
        )?;
        let mut original = Audit::new(&channels, density, light);
        let mut expected = Audit::new(&channels, density, light);
        for y in 0..layout.h {
            crate::guard::check();
            reserve_row(&reader, y, writer.retained(), available)?;
            let mut row = reader.row(y)?;
            row_edit(
                &mut row,
                &channels,
                &route,
                &map,
                c.edit,
                &groups,
                true,
                &mut original,
                Some(&mut expected),
                &mut work,
            )?;
            writer.row(row)?;
        }
        if reader.source.samples as u64 != declared {
            return err("native delivery did not consume every reviewed original record");
        }
        reader.source.unchanged()?;
        let part = reader.source.part_index;
        let src = original.finish(&channels)?;
        let want = expected.finish(&channels)?;
        check_preserved(&src, &want, density, &c.groups)?;
        drop(reader);
        drop(map);
        writer.finish()?;
        snapshot.verify(&plate)?;
        std::fs::remove_file(&scratch)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&dest, None)?;
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("native delivery total encoded output byte limit")?;
        let mut check = open(&dest, None, available, declared, limits.max_pixels)?;
        if check.source.lay != layout
            || check.source.declared_samples() != declared
            || check.source.declared_bytes() != decoded
            || !same_channels(&channels, &check.output_channels)
            || header.iter().any(|(k, v)| check.attrs.get(k) != Some(v))
            || delivery_metadata(&check, req, job.frame)? != header
        {
            return err("native deep output declaration, layout, clock or exact manifest changed upon reopen");
        }
        let route = Routes::new_with_extra(&check, req, true, c.groups.len() * 3)?;
        let groups = bind_groups(&check, &route, &c.groups)?;
        let map = mapping(&check, req)?;
        let mut verified = Audit::new(&channels, density, light);
        for y in 0..layout.h {
            crate::guard::check();
            reserve_row(&check, y, 0, available)?;
            let mut row = check.row(y)?;
            row_edit(
                &mut row,
                &channels,
                &route,
                &map,
                c.edit,
                &groups,
                false,
                &mut verified,
                None,
                &mut work,
            )?;
        }
        if check.source.samples as u64 != declared {
            return err("native delivery reopened sample count differs");
        }
        check.source.unchanged()?;
        let actual = verified.finish(&channels)?;
        if actual != want {
            return err(
                "native deep staged original sample words differ from expected optical edit",
            );
        }
        drop(check);
        drop(map);
        let (now, hash) = digest_file(&dest, Some(stamp.len()))?;
        if hash != sha || !same_stamp(&now, &stamp) {
            return err("native deep staged output changed during reopen");
        }
        frames.push(json!({"frame":job.frame,"file":name,"bytes":stamp.len(),"sha256":sha}));
        proofs.push(json!({"frame":job.frame,"source":job,"source_part_index":part,"id_manifest_original_compressed_attribute_sha256":manifest_sha,
            "original_raw":src,"expected_edited_raw":want,"reopened_edited_raw":actual,
            "channels":channels.iter().map(|c|json!({"name":String::from_utf8_lossy(&c.name),"native_kind":c.kind,"p_linear":c.p_linear})).collect::<Vec<_>>() }));
        originals.push(Pin {
            requested: job.source_path.clone(),
            canonical,
            bytes: job.bytes,
            sha256: job.sha256.clone(),
            stamp: snapshot.stamp,
        });
        files.push((dest, stamp.len(), sha));
    }
    let (semantic, selected, lifetime) = mapping_ref.ok_or("empty native deep delivery")?;
    let m = json!({"schema":SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,"rate":{"num":req.rate.num,"den":req.rate.den},
        "gamut":req.gamut,"reference_white_nits":req.reference_white_nits,"association":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,
        "id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_manifest_semantic_sha256":semantic,"frames":frames});
    let gain = match c.edit {
        Edit::Radiance(g) => g,
        Edit::Density(_) | Edit::LightGroups => [1.; 3],
    };
    let mut p = json!({"model":MODEL,"scope":"original deep associated FLOAT RGB gain only; all samples including occluded remain available; no visibility baked, no geometry reconstructed or flat RGBA proxy",
        "id_manifest_lifetime":lifetime,"selected":selected,"gain_rgb_binary32":gain,"compression":c.compression.label(),"tile_size":c.tile,
        "native_original_opacity_depth_id_order_verified":true,"original_compressed_id_manifest_verified":true,"source_snapshot_and_final_rehash_verified":true,
        "original_sample_records":limits.max_samples.min(MAX_SAMPLES)-sample_budget,"aggregate_source_decoded_bytes":MAX_BYTES-decoded_bytes,"aggregate_work":MAX_WORK-work,"frames":proofs});
    if let Edit::Density(scale) = c.edit {
        p["model"] = json!("reviewed_chromatic_homogeneous_density_delivery_v1");
        p["scope"]=json!("selected original homogeneous volume intervals only; scale extinction and distributed emission density together in each component; selected point coverage refused; no geometry or visibility bake");
        p.as_object_mut().unwrap().remove("gain_rgb_binary32");
        p.as_object_mut()
            .unwrap()
            .remove("native_original_opacity_depth_id_order_verified");
        p["density_scale_binary32"] = json!(scale);
        p["density_contract"] = json!("scale_homogeneous_interval_extinction_and_emission_density");
        p["native_original_depth_id_order_verified"] = json!(true);
        p["unselected_original_component_and_general_opacity_verified"] = json!(true);
        p["unselected_original_radiance_verified"] = json!(true);
        p["finite_positive_density_endpoint_collapse_refused"] = json!(true);
    }
    if light {
        p["model"] = json!("reviewed_selected_native_chromatic_deep_light_groups_v1");
        p["scope"]=json!("selected original material records only; reviewed stored disjoint additive component-associated RGB groups and direct original beauty residual; no inferred light decomposition, opacity edits, new BRDF or visibility bake");
        p.as_object_mut().unwrap().remove("gain_rgb_binary32");
        p["additive_group_contract"] = json!(GROUP_CONTRACT);
        p["groups"] = json!(c.groups);
        p["original_unselected_group_and_unity_channel_words_verified"] = json!(true);
    }
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (bytes, h) = json_file(&path, v)?;
        files.push((path, bytes, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != files.len() {
        return err("unexpected member in native deep delivery stage");
    }
    for (path, bytes, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*bytes))?.1 != *h {
            return err("native deep delivery staged member SHA changed before publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_originals(&originals)?;
    let dest = stage.dest.clone();
    let parent_synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":files[files.len()-2].2,"provenance_sha256":files[files.len()-1].2,"parent_directory_synced":parent_synced,"manifest":m},"proof":p}),
    )
}
