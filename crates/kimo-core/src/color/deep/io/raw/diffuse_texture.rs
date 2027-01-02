//! Reviewed original native camera-material retexture. The recorded independent
//! diagonal diffuse response is not inferred from the old albedo, beauty or
//! light groups. Only the original associated diffuse term is replaced.
use super::super::super::chromatic_over::read_single_flat_header;
use super::*;

const MODEL: &str = "reviewed_native_deep_uv_diffuse_texture_v1";
const UV_MODEL: &str = "explicit_texel_center_dyadic_65536_v1";
const SOURCE_CONTRACT: &str = "reviewed_diagonal_independent_component_diffuse_in_beauty";
const APPLIED_CONTRACT: &str = "reviewed_applied_native_diagonal_diffuse_retexture";
const TEXTURE_CONTRACT: &str = "reviewed_static_scene_linear_diffuse_reflectance_rgb";
const SOURCE_ROLE: &str = "original_diffuse_material_receiver";
const RESULT_ROLE: &str = "retextured_diffuse_material_receiver";
const TEXTURE_ROLE: &str = "static_linear_diffuse_reflectance_texture";
const CHART: &[u8] = b"kimoDeepMaterialChartId";
const UV: &[u8] = b"kimoDeepMaterialUvModel";
const ROLE: &[u8] = b"kimoDeepMaterialRole";
const CONTRACT: &[u8] = b"kimoDeepMaterialContract";
const SELECT: &[u8] = b"kimoDeepMaterialSelectionSHA";
const GRID: u64 = 65536;
const FIXED: u64 = 96 << 20;
const MATERIAL_NAMES: [&str; 11] = [
    "material.U",
    "material.V",
    "material.albedo.R",
    "material.albedo.G",
    "material.albedo.B",
    "material.response.R",
    "material.response.G",
    "material.response.B",
    "material.diffuse.R",
    "material.diffuse.G",
    "material.diffuse.B",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TextureJob {
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
    width: u32,
    height: u32,
}
struct Config {
    shot: Request,
    texture: TextureJob,
    chart: String,
    extra: Vec<String>,
    receiver_part_name: Option<String>,
    compression: OutputCompression,
}
fn config(a: &Value) -> Res<Config> {
    let mut v = a.clone();
    let o = v
        .as_object_mut()
        .ok_or("expected reviewed native diffuse texture request")?;
    let texture: TextureJob = serde_json::from_value(
        o.remove("texture")
            .ok_or("missing reviewed static native reflectance texture")?,
    )?;
    let chart: String = serde_json::from_value(
        o.remove("uv_chart_id")
            .ok_or("missing reviewed original material UV chart SHA256")?,
    )?;
    let uv: String = serde_json::from_value(
        o.remove("uv_coordinate_model")
            .ok_or("missing explicit native UV texel-center model")?,
    )?;
    let contract: String = serde_json::from_value(
        o.remove("diffuse_contract")
            .ok_or("missing original independent diagonal diffuse response contract")?,
    )?;
    let mut extra: Vec<String> = serde_json::from_value(
        o.remove("native_aov_channels")
            .ok_or("declare all additional original opaque native AOV channels")?,
    )?;
    let receiver_part_name: Option<String> = o
        .remove("receiver_part_name")
        .map(serde_json::from_value)
        .transpose()?;
    let compression = o
        .remove("compression")
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or(OutputCompression::Zips);
    extra.sort();
    if !hash_ok(&chart)
        || uv != UV_MODEL
        || contract != SOURCE_CONTRACT
        || !(1..=4096).contains(&texture.width)
        || !(1..=4096).contains(&texture.height)
        || texture.bytes < 8
        || !texture.source_path.is_absolute()
        || !path_ok(&texture.source_path)
        || texture.source_path.to_str().is_none_or(|p| p.len() > 4096)
        || !hash_ok(&texture.sha256)
        || extra.len() > 16
        || extra.windows(2).any(|p| p[0] == p[1])
        || extra.iter().any(|n| {
            n.is_empty()
                || n.len() > 128
                || !n
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        })
        || receiver_part_name
            .as_ref()
            .is_some_and(|n| n.is_empty() || n.len() > 255 || n.chars().any(char::is_control))
    {
        return err("reviewed deep diffuse texture requires exact UV chart, dyadic-65536 texel model, independent original diagonal diffuse contract, declared native AOVs and bounded reviewed texture source");
    }
    let shot: Request = serde_json::from_value(v)?;
    shot.admit(true)?;
    let mut paths = BTreeSet::new();
    paths.insert(&texture.source_path);
    let mut bytes = MAX_BYTES
        .checked_sub(texture.bytes)
        .ok_or("reviewed diffuse texture aggregate source byte limit")?;
    for f in &shot.frames {
        if !paths.insert(&f.source_path) {
            return err(
                "reviewed diffuse receiver/texture source path reused across roles or frames",
            );
        }
        bytes = bytes
            .checked_sub(f.bytes)
            .ok_or("reviewed diffuse texture aggregate source byte limit")?;
    }
    let visits = u64::from(shot.width) * u64::from(shot.height) * shot.frames.len() as u64
        + u64::from(texture.width) * u64::from(texture.height);
    if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples) {
        return err("reviewed diffuse texture aggregate raster visit limit");
    }
    Ok(Config {
        shot,
        texture,
        chart,
        extra,
        receiver_part_name,
        compression,
    })
}
fn selection_digest(req: &Request, m: &Mapping) -> String {
    let mut h = Sha256::new();
    h.update(b"kimo-native-deep-material-selection-v1");
    h.update(&[if req.id_high_channel.is_some() { 2 } else { 1 }]);
    h.update(&(m.selected.len() as u64).to_le_bytes());
    for id in &m.selected {
        h.update(&id.to_le_bytes());
    }
    h.finish_hex()
}
fn tagged(attrs: &Attrs, key: &[u8], v: &str) -> bool {
    attrs
        .get(key)
        .is_some_and(|(t, b)| t == b"string" && b == v.as_bytes())
}
fn same_basis(a: &Layout, b: &Layout) -> bool {
    [
        b"chromaticities".as_slice(),
        b"colorInteropID",
        b"whiteLuminance",
        b"adoptedNeutral",
        b"ocioColorSpace",
        b"oiio:ColorSpace",
    ]
    .into_iter()
    .all(|k| a.meta.get(k) == b.meta.get(k))
}
struct Texture {
    layout: Layout,
    texels: Vec<[f32; 3]>,
    words: BTreeMap<String, String>,
    memory: u64,
}
fn load_texture(path: &Path, c: &Config, available: u64, work: &mut usize) -> Res<Texture> {
    let mut f = BufReader::new(File::open(path)?);
    let len = f.get_ref().metadata()?.len();
    let attrs = read_single_flat_header(&mut f, false)?;
    if !tagged(&attrs, CHART, &c.chart)
        || !tagged(&attrs, UV, UV_MODEL)
        || !tagged(&attrs, ROLE, TEXTURE_ROLE)
        || !tagged(&attrs, CONTRACT, TEXTURE_CONTRACT)
        || attrs.contains_key(SELECT)
    {
        return err("original reviewed static texture role/UV chart/reflectance contract mismatch");
    }
    if fixed(&attrs, b"compression", b"compression", 1)? != [0]
        || fixed(&attrs, b"lineOrder", b"lineOrder", 1)? != [0]
        || (attrs.contains_key(b"type".as_slice()) && !tagged(&attrs, b"type", "scanlineimage"))
    {
        return err("reviewed static diffuse texture requires one uncompressed increasing-Y FLOAT RGB scanline image");
    }
    let (typ, list) = attrs
        .get(b"channels".as_slice())
        .ok_or("missing original texture channel table")?;
    if typ != b"chlist" {
        return err("invalid diffuse texture channel declaration");
    }
    let mut p = list.as_slice();
    for name in [b"B".as_slice(), b"G", b"R"] {
        if cstring(&mut p, 255)? != name
            || i32::from_le_bytes(bytes(&mut p)?) != 2
            || bytes::<4>(&mut p)? != [0, 0, 0, 0]
            || i32::from_le_bytes(bytes(&mut p)?) != 1
            || i32::from_le_bytes(bytes(&mut p)?) != 1
        {
            return err("reviewed original diffuse texture requires exact native FLOAT RGB color channels with unit sampling and no alpha/utility");
        }
    }
    if p != [0] {
        return err("reviewed original diffuse texture requires exactly three native RGB channels");
    }
    let (data, w, h) = geom(
        fixed(&attrs, b"dataWindow", b"box2i", 16)?,
        crate::resource_limits::current().max_pixels,
    )?;
    let (display, _, _) = geom(
        fixed(&attrs, b"displayWindow", b"box2i", 16)?,
        crate::resource_limits::current().max_pixels,
    )?;
    if data
        != [
            0,
            0,
            c.texture.width as i32 - 1,
            c.texture.height as i32 - 1,
        ]
        || data != display
        || f32::from_le_bytes(fixed(&attrs, b"pixelAspectRatio", b"float", 4)?.try_into()?) != 1.
        || f32::from_le_bytes(fixed(&attrs, b"screenWindowWidth", b"float", 4)?.try_into()?) != 1.
        || fixed(&attrs, b"screenWindowCenter", b"v2f", 8)?
            .chunks_exact(4)
            .any(|b| f32::from_le_bytes(b.try_into().unwrap()) != 0.)
        || [
            b"worldToCamera".as_slice(),
            b"worldToNDC",
            b"view",
            b"timeCode",
            b"multiView",
            b"acesImageContainerFlag",
        ]
        .iter()
        .any(|k| attrs.contains_key(*k))
    {
        return err("reviewed original static diffuse texture requires exact full origin-zero centered square-pixel chart raster without other projections");
    }
    if attrs.contains_key(b"chunkCount".as_slice())
        && fixed(&attrs, b"chunkCount", b"int", 4)? != (h as i32).to_le_bytes()
    {
        return err("reviewed diffuse texture chunk count mismatch");
    }
    let layout = registered_layout(&attrs, data, display, w, h)?;
    if !layout
        .meta
        .get(b"colorInteropID".as_slice())
        .is_some_and(|(_, v)| v == COLOR_IDS[c.shot.gamut])
        || !layout.meta.contains_key(b"chromaticities".as_slice())
        || !layout.meta.contains_key(b"whiteLuminance".as_slice())
    {
        return err("reviewed original diffuse texture requires explicit matching native scene-linear color basis and reference white");
    }
    super::super::super::super::super::transform::verify_contribution_linear(&layout, None)?;
    let white = f64::from(f32::from_le_bytes(
        fixed(&layout.meta, b"whiteLuminance", b"float", 4)?.try_into()?,
    ));
    if (white - c.shot.reference_white_nits).abs() > c.shot.reference_white_nits * 1e-6 {
        return err("reviewed original diffuse texture reference white differs");
    }
    for k in attrs.keys() {
        if !layout.meta.contains_key(k)
            && ![
                b"channels".as_slice(),
                b"dataWindow",
                b"displayWindow",
                b"compression",
                b"lineOrder",
                b"type",
                b"chunkCount",
                CHART,
                UV,
                ROLE,
                CONTRACT,
            ]
            .contains(&k.as_slice())
        {
            return err(
                "reviewed original static diffuse texture has unsupported semantic metadata",
            );
        }
    }
    let row_bytes = w
        .checked_mul(12)
        .ok_or("diffuse texture row bytes overflow")?;
    let offset = f
        .stream_position()?
        .checked_add(h as u64 * 8)
        .ok_or("diffuse texture offset overflow")?;
    let stride = row_bytes as u64 + 8;
    if offset.checked_add(h as u64 * stride) != Some(len) {
        return err("reviewed diffuse texture must have one exact contiguous scanline payload");
    }
    for y in 0..h {
        if u64::from_le_bytes(bytes(&mut f)?) != offset + y as u64 * stride {
            return err("reviewed diffuse texture scanline offset table mismatch");
        }
    }
    let area = w.checked_mul(h).ok_or("diffuse texture pixels overflow")?;
    let memory = area as u64 * 12;
    if memory + row_bytes as u64 + 4 * 1024 * 1024 > available {
        return err("reviewed static diffuse texture retained memory limit");
    }
    crate::resource_limits::reserve(usize::try_from(
        FIXED + memory + row_bytes as u64 + 4 * 1024 * 1024,
    )?)?;
    charge(
        work,
        area.checked_mul(12)
            .ok_or("diffuse texture work overflow")?,
    )?;
    let mut texels = vec![[0.; 3]; area];
    let mut row = vec![0u8; row_bytes];
    let mut hashes = [Sha256::new(), Sha256::new(), Sha256::new()];
    for y in 0..h {
        crate::guard::check();
        if i32::from_le_bytes(bytes(&mut f)?) != y as i32
            || u32::from_le_bytes(bytes(&mut f)?) as usize != row_bytes
        {
            return err("reviewed diffuse texture actual scanline header mismatch");
        }
        f.read_exact(&mut row)?;
        for (plane, k) in [2usize, 1, 0].into_iter().enumerate() {
            hashes[k].update(&row[plane * w * 4..(plane + 1) * w * 4]);
            for x in 0..w {
                let at = (plane * w + x) * 4;
                let v = f32::from_le_bytes(row[at..at + 4].try_into()?);
                if !(0. ..=1.).contains(&v) {
                    return err(
                        "reviewed original texture reflectance must be finite [0,1] in every texel",
                    );
                }
                texels[y * w + x][k] = v;
            }
        }
    }
    if f.stream_position()? != len {
        return err("reviewed diffuse texture trailing input");
    }
    let words = ["R", "G", "B"]
        .into_iter()
        .zip(hashes)
        .map(|(n, h)| (n.to_owned(), h.finish_hex()))
        .collect();
    Ok(Texture {
        layout,
        texels,
        words,
        memory,
    })
}
fn snapshot(
    path: &Path,
    n: u64,
    sha: &str,
    scratch: PathBuf,
    unique: &mut BTreeSet<PathBuf>,
    remaining: &mut u64,
) -> Res<(Plate, Snapshot)> {
    let canonical = canonical_regular(path)?;
    if !unique.insert(canonical.clone()) {
        return err("reviewed diffuse texture/receiver original canonical path reused across roles or frames");
    }
    let plate = Plate {
        source_path: canonical,
        sha256: sha.into(),
    };
    let mut budget = n.min(*remaining);
    let snap = Snapshot::copy(&plate, scratch, &mut budget)?;
    if snap.stamp.len() != n || budget != 0 {
        return err("reviewed diffuse texture original byte count differs");
    }
    *remaining = remaining
        .checked_sub(n)
        .ok_or("reviewed diffuse texture aggregate source bytes")?;
    Ok((plate, snap))
}
fn pin(path: &Path, plate: &Plate, snap: Snapshot, pins: &mut Vec<Pin>) -> Res<()> {
    snap.verify(plate)?;
    if canonical_regular(path)? != plate.source_path {
        return err("reviewed diffuse source path alias changed");
    }
    std::fs::remove_file(&snap.path)?;
    pins.push(Pin {
        requested: path.to_owned(),
        canonical: plate.source_path.clone(),
        bytes: snap.stamp.len(),
        sha256: plate.sha256.clone(),
        stamp: snap.stamp,
    });
    Ok(())
}
fn header(r: &mut RawReader, c: &Config, frame: i64, selected: &str, edited: bool) -> Res<Attrs> {
    if !r.source.explicit_chromaticities
        || [
            TAG,
            b"kimoAlphaMode",
            b"kimoPlateFrame",
            b"kimoPlateRateNum",
            b"kimoPlateRateDen",
            b"framesPerSecond",
        ]
        .iter()
        .any(|k| !r.attrs.contains_key(*k))
    {
        return err("reviewed diffuse original receiver requires physically present native optical/color/frame/clock declarations");
    }
    if r.attrs.contains_key(b"multiView".as_slice()) {
        return err("native diffuse original receiver does not admit multiview");
    }
    let tags = [
        (CHART, c.chart.as_str()),
        (UV, UV_MODEL),
        (SELECT, selected),
        (ROLE, if edited { RESULT_ROLE } else { SOURCE_ROLE }),
        (
            CONTRACT,
            if edited {
                APPLIED_CONTRACT
            } else {
                SOURCE_CONTRACT
            },
        ),
    ];
    if tags.iter().any(|(k, v)| !tagged(&r.attrs, k, v)) {
        return err("native diffuse receiver UV chart/full selected identity/original independent material role or contract mismatch");
    }
    let mut removed = Attrs::new();
    for (k, _) in tags {
        removed.insert(
            k.to_vec(),
            r.attrs
                .remove(k)
                .ok_or("missing reviewed native material tag")?,
        );
    }
    let a = delivery_metadata(r, &c.shot, frame);
    r.attrs.extend(removed.clone());
    let mut a = a?;
    a.extend(removed);
    a.insert(
        ROLE.to_vec(),
        (b"string".to_vec(), RESULT_ROLE.as_bytes().to_vec()),
    );
    a.insert(
        CONTRACT.to_vec(),
        (b"string".to_vec(), APPLIED_CONTRACT.as_bytes().to_vec()),
    );
    Ok(a)
}
struct Surface {
    uv: [usize; 2],
    albedo: [usize; 3],
    response: [usize; 3],
    diffuse: [usize; 3],
}
fn surface(r: &RawReader, c: &Config, v: &Routes) -> Res<Surface> {
    let ch = &r.output_channels;
    rgba_float(r, v, false)?;
    if v.rgba[..3].iter().any(|&i| ch[i].p_linear != 0)
        || v.component_a
            .unwrap()
            .into_iter()
            .chain([v.rgba[3], v.z, v.back.unwrap()])
            .any(|i| ch[i].p_linear != 1)
        || ch
            .iter()
            .enumerate()
            .any(|(i, x)| v.ids.contains(i) && x.p_linear != 1)
    {
        return err("reviewed native diffuse receiver requires FLOAT RGB color, native optical depth/opacity/identity data declarations");
    }
    let mut slots = [0usize; 11];
    let mut used = BTreeSet::new();
    for (k, name) in MATERIAL_NAMES.into_iter().enumerate() {
        let i = ch.iter().position(|x| x.name == name.as_bytes()).ok_or(
            "missing reviewed original renderer UV/albedo/independent response/diffuse RGB channel",
        )?;
        if ch[i].kind != 2
            || ch[i].p_linear != u8::from(k < 2)
            || v.ids.contains(i)
            || v.rgba.contains(&i)
            || v.component_a.unwrap().contains(&i)
            || v.z == i
            || v.back == Some(i)
            || !used.insert(i)
        {
            return err("reviewed native material UV require distinct FLOAT data and albedo/response/diffuse require distinct FLOAT color channels");
        }
        slots[k] = i;
    }
    for n in &c.extra {
        let i = ch
            .iter()
            .position(|x| x.name == n.as_bytes())
            .ok_or("declared original opaque native AOV missing")?;
        if used.contains(&i)
            || v.ids.contains(i)
            || v.rgba.contains(&i)
            || v.component_a.unwrap().contains(&i)
            || v.z == i
            || v.back == Some(i)
        {
            return err("native opaque AOV name overlaps original material, optics or identity");
        }
    }
    Ok(Surface {
        uv: slots[..2].try_into()?,
        albedo: slots[2..5].try_into()?,
        response: slots[5..8].try_into()?,
        diffuse: slots[8..].try_into()?,
    })
}
#[derive(Copy, Clone)]
struct Tap {
    at: usize,
    weight: f64,
}
fn taps(u: f32, v: f32, w: usize, h: usize) -> Res<([Tap; 4], usize)> {
    let u = f64::from(u) * GRID as f64;
    let v = f64::from(v) * GRID as f64;
    if !u.is_finite()
        || !v.is_finite()
        || u < 0.
        || v < 0.
        || u.fract() != 0.
        || v.fract() != 0.
        || u > (w - 1) as f64 * GRID as f64
        || v > (h - 1) as f64 * GRID as f64
    {
        return err("reviewed native material coordinates require exact dyadic 1/65536 texture texel grid within chart bounds");
    }
    let u = u as u64;
    let v = v as u64;
    let x = (u / GRID) as usize;
    let y = (v / GRID) as usize;
    let fx = u % GRID;
    let fy = v % GRID;
    let mut out = [Tap { at: 0, weight: 0. }; 4];
    let mut n = 0;
    for (dx, wx) in [(0, GRID - fx), (1, fx)] {
        for (dy, wy) in [(0, GRID - fy), (1, fy)] {
            if wx == 0 || wy == 0 {
                continue;
            }
            if x + dx >= w || y + dy >= h {
                return err(
                    "native material nonzero reconstruction tap outside original reviewed chart",
                );
            }
            out[n] = Tap {
                at: (y + dy) * w + x + dx,
                weight: (wx * wy) as f64 / (GRID * GRID) as f64,
            };
            n += 1;
        }
    }
    if n == 0 || out[..n].iter().map(|t| t.weight).sum::<f64>() != 1. {
        return err("invalid exact native material dyadic filter weights");
    }
    Ok((out, n))
}
struct Component {
    albedo: f32,
    diffuse: f32,
    beauty: f32,
    filtered: f32,
    identity: bool,
}
fn edit_component(
    beauty: f32,
    old_a: f32,
    response: f32,
    old_d: f32,
    tex: &[(f32, f64)],
    work: &mut usize,
) -> Res<Component> {
    if !(0. ..=1.).contains(&old_a)
        || !response.is_finite()
        || !old_d.is_finite()
        || !beauty.is_finite()
    {
        return err(
            "invalid original independent material albedo, response or diffuse contribution",
        );
    }
    // The exact two-FLOAT product fits in binary64; independently recorded
    // diffuse native word MUST equal the single correctly rounded product.
    if ((f64::from(old_a) * f64::from(response)) as f32).to_bits() != old_d.to_bits() {
        return err("original material diffuse word contradicts recorded independent diagonal response times original albedo");
    }
    let mut a = Sum::default();
    let mut d = Sum::default();
    for &(v, w) in tex {
        a.product(w, v, work)?;
        // Exact binary32 × binary32 product in binary64, exact dyadic
        // weight × scaled product with retained FMA residual.
        d.weighted(w, f64::from(v) * f64::from(response), work)?;
    }
    let filtered = a.f32(work)?;
    let mut delta_a = a;
    delta_a.product(-1., old_a, work)?;
    if delta_a.sign() == std::cmp::Ordering::Equal {
        return Ok(Component {
            albedo: old_a,
            diffuse: old_d,
            beauty,
            filtered,
            identity: true,
        });
    }
    let new_d = if d.sign() == std::cmp::Ordering::Equal {
        if response.is_sign_negative() {
            -0.
        } else {
            0.
        }
    } else {
        d.f32(work)?
    };
    let mut delta = d;
    delta.product(-1., old_d, work)?;
    let new_b = if delta.sign() == std::cmp::Ordering::Equal {
        beauty
    } else {
        delta.product(1., beauty, work)?;
        delta.f32(work)?
    };
    Ok(Component {
        albedo: filtered,
        diffuse: new_d,
        beauty: new_b,
        filtered,
        identity: false,
    })
}
#[derive(Serialize, Debug, PartialEq, Eq)]
struct MaterialProof {
    pixel_sample_counts_u32le_sha256: String,
    native_planes_sha256: BTreeMap<String, String>,
    selected_native_planes_sha256: BTreeMap<String, String>,
    unselected_native_planes_sha256: BTreeMap<String, String>,
    sample_records: u64,
    selected_records: u64,
}
struct MaterialAudit {
    counts: Sha256,
    all: Vec<Sha256>,
    selected: Vec<Sha256>,
    other: Vec<Sha256>,
    n: u64,
    picks: u64,
}
impl MaterialAudit {
    fn new(ch: &[Channel]) -> Self {
        let h = || ch.iter().map(|_| Sha256::new()).collect();
        Self {
            counts: Sha256::new(),
            all: h(),
            selected: h(),
            other: h(),
            n: 0,
            picks: 0,
        }
    }
    fn row_counts(&mut self, row: &RawRow) -> Res<()> {
        let mut lo = 0;
        for &hi in &row.ends {
            let n = hi
                .checked_sub(lo)
                .filter(|&n| n <= PER_PIXEL)
                .ok_or("native material sample count bound")?;
            self.counts.update(&u32::try_from(n)?.to_le_bytes());
            lo = hi;
        }
        self.n += row.n() as u64;
        Ok(())
    }
    fn record(&mut self, row: &RawRow, ch: &[Channel], j: usize, pick: bool) {
        let h = if pick {
            self.picks += 1;
            &mut self.selected
        } else {
            &mut self.other
        };
        for (i, c) in ch.iter().enumerate() {
            let x = &row.planes[i][j * c.size..(j + 1) * c.size];
            self.all[i].update(x);
            h[i].update(x);
        }
    }
    fn finish(self, ch: &[Channel]) -> Res<MaterialProof> {
        let make = |v: Vec<Sha256>| {
            ch.iter()
                .zip(v)
                .map(|(c, h)| Ok((String::from_utf8(c.name.clone())?, h.finish_hex())))
                .collect::<Res<BTreeMap<String, String>>>()
        };
        Ok(MaterialProof {
            pixel_sample_counts_u32le_sha256: self.counts.finish_hex(),
            native_planes_sha256: make(self.all)?,
            selected_native_planes_sha256: make(self.selected)?,
            unselected_native_planes_sha256: make(self.other)?,
            sample_records: self.n,
            selected_records: self.picks,
        })
    }
}
#[derive(Default, Serialize)]
struct Stats {
    selected_samples: u64,
    exact_identity_components: u64,
    zero_original_albedo_nonzero_response_components: u64,
    changed_albedo_words: u64,
    changed_diffuse_words: u64,
    changed_beauty_words: u64,
    nonzero_texture_taps: u64,
}
fn row_edit(
    row: &mut RawRow,
    ch: &[Channel],
    v: &Routes,
    s: &Surface,
    m: &Mapping,
    texture: Option<&Texture>,
    before: &mut MaterialAudit,
    mut after: Option<&mut MaterialAudit>,
    stats: &mut Stats,
    filter: &mut Sha256,
    work: &mut usize,
) -> Res<()> {
    v.ids.validate_row(row)?;
    charge(work, row.ends.len() + row.n() * (40 + ch.len() * 8))?;
    before.row_counts(row)?;
    if let Some(a) = after.as_mut() {
        a.row_counts(row)?;
    }
    for j in 0..row.n() {
        if j % 1024 == 0 {
            crate::guard::check();
        }
        let id = v.ids.read(row, j)?;
        if m.known.binary_search(&id).is_err() {
            return err("native diffuse original receiver contains undeclared full identity");
        }
        let pick = m.selected.contains(&id);
        let get = |i| Optical::value(ch, row, i, j);
        let z = get(v.z)?;
        let back = get(v.back.unwrap())?;
        if z < 0. || back < z {
            return err("invalid native material original depth interval");
        }
        for i in v.component_a.unwrap().into_iter().chain([v.rgba[3]]) {
            if !(0. ..=1.).contains(&get(i)?) {
                return err("invalid native material original component/general opacity");
            }
        }
        let rgb = [get(v.rgba[0])?, get(v.rgba[1])?, get(v.rgba[2])?];
        before.record(row, ch, j, pick);
        if pick {
            if z != back {
                return err(
                    "native diffuse texture admits selected original point-surface records only",
                );
            }
            let u = get(s.uv[0])?;
            let vv = get(s.uv[1])?;
            let al = [get(s.albedo[0])?, get(s.albedo[1])?, get(s.albedo[2])?];
            let response = [
                get(s.response[0])?,
                get(s.response[1])?,
                get(s.response[2])?,
            ];
            let diffuse = [get(s.diffuse[0])?, get(s.diffuse[1])?, get(s.diffuse[2])?];
            if al.iter().any(|x| !(0. ..=1.).contains(x)) {
                return err("invalid reviewed selected native material albedo [0,1]");
            }
            if let Some(tex) = texture {
                let (tt, n) = taps(u, vv, tex.layout.w, tex.layout.h)?;
                stats.selected_samples += 1;
                stats.nonzero_texture_taps += n as u64;
                let mut updates = [(0f32, 0f32, 0f32); 3];
                for k in 0..3 {
                    let mut terms = [(0f32, 0f64); 4];
                    for (i, t) in tt[..n].iter().enumerate() {
                        terms[i] = (tex.texels[t.at][k], t.weight);
                    }
                    let e =
                        edit_component(rgb[k], al[k], response[k], diffuse[k], &terms[..n], work)?;
                    stats.exact_identity_components += u64::from(e.identity);
                    stats.zero_original_albedo_nonzero_response_components +=
                        u64::from(al[k] == 0. && response[k] != 0.);
                    filter.update(&e.filtered.to_le_bytes());
                    stats.changed_albedo_words += u64::from(e.albedo.to_bits() != al[k].to_bits());
                    stats.changed_diffuse_words +=
                        u64::from(e.diffuse.to_bits() != diffuse[k].to_bits());
                    stats.changed_beauty_words += u64::from(e.beauty.to_bits() != rgb[k].to_bits());
                    updates[k] = (e.albedo, e.diffuse, e.beauty);
                }
                for (k, (a, d, b)) in updates.into_iter().enumerate() {
                    for (i, value) in [(s.albedo[k], a), (s.diffuse[k], d), (v.rgba[k], b)] {
                        row.planes[i][j * 4..(j + 1) * 4].copy_from_slice(&value.to_le_bytes());
                    }
                }
            }
            // Reopened result has a separately rounded texture albedo utility;
            // it is not an original native exact response-factorization.
        }
        if let Some(a) = after.as_mut() {
            a.record(row, ch, j, pick);
        }
    }
    Ok(())
}
fn check_preserved(a: &MaterialProof, b: &MaterialProof) -> Res<()> {
    if a.pixel_sample_counts_u32le_sha256 != b.pixel_sample_counts_u32le_sha256
        || a.sample_records != b.sample_records
        || a.selected_records != b.selected_records
        || a.unselected_native_planes_sha256 != b.unselected_native_planes_sha256
        || a.native_planes_sha256.iter().any(|(n, h)| {
            !matches!(n.as_str(), "R" | "G" | "B")
                && !MATERIAL_NAMES[2..5].contains(&n.as_str())
                && !MATERIAL_NAMES[8..11].contains(&n.as_str())
                && b.native_planes_sha256.get(n) != Some(h)
        })
    {
        return err("native diffuse texture changed original unrelated native words/sample order/identities/optics");
    }
    Ok(())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let c = config(a)?;
    let req = &c.shot;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient reviewed native diffuse texture memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&req.output_dir)?;
    let mut unique = BTreeSet::new();
    let mut pins = Vec::new();
    let mut source_bytes = MAX_BYTES;
    let mut decoded_bytes = MAX_BYTES;
    let mut output_bytes = MAX_BYTES;
    let mut samples = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let (tp, ts) = snapshot(
        &c.texture.source_path,
        c.texture.bytes,
        &c.texture.sha256,
        stage.dir.join("reviewed-material-texture.exr"),
        &mut unique,
        &mut source_bytes,
    )?;
    let tex = load_texture(&ts.path, &c, available, &mut work)?;
    let free = available
        .checked_sub(tex.memory)
        .filter(|n| *n > 0)
        .ok_or("reviewed retained texture leaves insufficient native receiver memory")?;
    pin(&c.texture.source_path, &tp, ts, &mut pins)?;
    let mut registration = None::<Layout>;
    let mut channel_ref = None::<Vec<Channel>>;
    let mut mapping_ref = None::<(String, String, String, Vec<Selected>, &'static str)>;
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for job in &req.frames {
        crate::guard::check();
        let (plate, snap) = snapshot(
            &job.source_path,
            job.bytes,
            &job.sha256,
            stage.dir.join("reviewed-material-receiver.exr"),
            &mut unique,
            &mut source_bytes,
        )?;
        let mut r = open(
            &snap.path,
            req.source_part_index,
            free,
            samples.max(1),
            limits.max_pixels,
        )?;
        if r.source.multipart
            && (c.receiver_part_name.is_none()
                || r.source.part_name.as_deref() != c.receiver_part_name.as_deref())
            || !r.source.multipart && c.receiver_part_name.is_some()
        {
            return err("reviewed original diffuse receiver multipart requires exact actual selected part name");
        }
        let declared = r.source.declared_samples();
        let decoded = r.source.declared_bytes();
        samples = samples
            .checked_sub(declared)
            .ok_or("reviewed diffuse original aggregate sample budget")?;
        decoded_bytes = decoded_bytes
            .checked_sub(decoded)
            .ok_or("reviewed diffuse original aggregate decoded bytes")?;
        let layout = r.source.lay.clone();
        let channels = r.output_channels.clone();
        if !same_basis(&layout, &tex.layout) || registration.as_ref().is_some_and(|l| l != &layout)
        {
            return err("reviewed diffuse texture and original receiver require exact same scene-linear basis; receiver raster/color registration stable across shot");
        }
        if channel_ref
            .as_ref()
            .is_some_and(|ch| !same_channels(ch, &channels))
        {
            return err("reviewed diffuse original receiver native channel declarations changed across shot");
        }
        if registration.is_none() {
            registration = Some(layout.clone());
        }
        if channel_ref.is_none() {
            channel_ref = Some(channels.clone());
        }
        let v = Routes::new_with_extra(&r, req, true, 11 + c.extra.len())?;
        let s = surface(&r, &c, &v)?;
        let m = mapping(&r, req)?;
        let selected = selection_digest(req, &m);
        let header = header(&mut r, &c, job.frame, &selected, false)?;
        let manifest_sha = sha256_hex(&header[b"idManifest".as_slice()].1);
        if mapping_ref.as_ref().is_some_and(|(sem, mh, sh, _, _)| {
            sem != &m.semantic_sha256 || mh != &manifest_sha || sh != &selected
        }) {
            return err("reviewed diffuse original receiver stable complete IDManifest/selection changed across shot");
        }
        if mapping_ref.is_none() {
            mapping_ref = Some((
                m.semantic_sha256.clone(),
                manifest_sha.clone(),
                selected.clone(),
                m.rows.clone(),
                m.lifetime,
            ));
        }
        let name = format!("frame_{:08}.exr", job.frame);
        let dest = stage.dir.join(&name);
        let mut writer = RawWriter::create(
            dest.to_str()
                .ok_or("invalid reviewed diffuse output path")?,
            &layout,
            &channels,
            header.clone(),
            None,
            (free / 192).min(4194304) as usize,
            (free / 4).min(128 << 20) as usize,
            c.compression,
        )?;
        let mut before = MaterialAudit::new(&channels);
        let mut expect = MaterialAudit::new(&channels);
        let mut stats = Stats::default();
        let mut filter = Sha256::new();
        let reserve = |r: &RawReader, y: usize, w: u64| -> Res<()> {
            let plan = tex
                .memory
                .checked_add(r.source.retained_chunks_bytes() as u64)
                .and_then(|n| n.checked_add(r.plan(y)))
                .and_then(|n| n.checked_add(w))
                .and_then(|n| n.checked_add(4 << 20))
                .ok_or("reviewed diffuse receiver row memory overflow")?;
            if plan > available {
                return err("reviewed diffuse receiver plus original texture row memory bound");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
            Ok(())
        };
        for y in 0..layout.h {
            crate::guard::check();
            reserve(&r, y, writer.retained())?;
            let mut row = r.row(y)?;
            row_edit(
                &mut row,
                &channels,
                &v,
                &s,
                &m,
                Some(&tex),
                &mut before,
                Some(&mut expect),
                &mut stats,
                &mut filter,
                &mut work,
            )?;
            writer.row(row)?;
        }
        if r.source.samples as u64 != declared {
            return err("reviewed diffuse did not consume every original receiver sample");
        }
        r.source.unchanged()?;
        let (part, part_name) = (r.source.part_index, r.source.part_name.clone());
        let before = before.finish(&channels)?;
        let want = expect.finish(&channels)?;
        check_preserved(&before, &want)?;
        if before.selected_records != stats.selected_samples {
            return err("reviewed diffuse selected sample inventory differs");
        }
        drop(r);
        drop(m);
        writer.finish()?;
        pin(&job.source_path, &plate, snap, &mut pins)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&dest, None)?;
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("reviewed diffuse aggregate output bytes")?;
        let mut reopened = open(&dest, None, free, declared.max(1), limits.max_pixels)?;
        if reopened.source.lay != layout
            || reopened.source.declared_samples() != declared
            || reopened.source.declared_bytes() != decoded
            || !same_channels(&channels, &reopened.output_channels)
            || self::header(&mut reopened, &c, job.frame, &selected, true)? != header
        {
            return err("reviewed native diffuse output layout/declarations/chart and source clock changed on reopen");
        }
        let v = Routes::new_with_extra(&reopened, req, true, 11 + c.extra.len())?;
        let s = surface(&reopened, &c, &v)?;
        let m = mapping(&reopened, req)?;
        if selection_digest(req, &m) != selected
            || m.semantic_sha256.as_str() != mapping_ref.as_ref().unwrap().0.as_str()
        {
            return err("reviewed diffuse native reopened original ID manifest differs");
        }
        let mut actual = MaterialAudit::new(&channels);
        let mut unused = Stats::default();
        let mut unused_hash = Sha256::new();
        for y in 0..layout.h {
            crate::guard::check();
            reserve(&reopened, y, 0)?;
            let mut row = reopened.row(y)?;
            row_edit(
                &mut row,
                &channels,
                &v,
                &s,
                &m,
                None,
                &mut actual,
                None,
                &mut unused,
                &mut unused_hash,
                &mut work,
            )?;
        }
        if reopened.source.samples as u64 != declared {
            return err("reviewed diffuse native reopened sample inventory differs");
        }
        reopened.source.unchanged()?;
        let actual = actual.finish(&channels)?;
        if actual != want {
            return err("reviewed native diffuse reopened complete selected/unselected original native words differ from expected texture edit");
        }
        drop(reopened);
        let (now, hash) = digest_file(&dest, Some(stamp.len()))?;
        if hash != sha || !same_stamp(&now, &stamp) {
            return err("reviewed diffuse native output changed on reopen");
        }
        reports.push(json!({"frame":job.frame,"source":job,"source_actual_part_index":part,"source_actual_part_name":part_name,"id_manifest_original_compressed_attribute_sha256":manifest_sha,"original_raw":before,"expected_edited_raw":want,"reopened_edited_raw":actual,
            "selected_filtered_albedo_f32le_sha256":filter.finish_hex(),"stats":stats,"channels":channels.iter().map(|ch|json!({"name":String::from_utf8_lossy(&ch.name),"native_kind":ch.kind,"p_linear":ch.p_linear})).collect::<Vec<_>>() }));
        frame_rows.push(json!({"frame":job.frame,"file":name,"bytes":stamp.len(),"sha256":sha}));
        files.push((dest, stamp.len(), sha));
    }
    let (semantic, manifest_sha, selected_sha, selected, lifetime) =
        mapping_ref.ok_or("empty reviewed diffuse material shot")?;
    let m = json!({"schema":SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,"rate":{"num":req.rate.num,"den":req.rate.den},"gamut":req.gamut,"reference_white_nits":req.reference_white_nits,"association":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,"id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_manifest_semantic_sha256":semantic,"frames":frame_rows});
    let p = json!({"model":MODEL,"scope":"actual selected original native point-surface UV and original independent diagonal diffuse response; replace recorded additive diffuse material term only; no inferred BRDF, GI, shadows, reflection, geometry or unrecorded material response",
        "texture":c.texture,"texture_original_rgb_plane_f32le_sha256":tex.words,"uv_chart_id":c.chart,"uv_coordinate_model":UV_MODEL,"diffuse_contract":SOURCE_CONTRACT,"result_contract":APPLIED_CONTRACT,
        "selected_identity_sha256":selected_sha,"id_manifest_original_compressed_attribute_sha256":manifest_sha,"selected":selected,"id_manifest_lifetime":lifetime,"native_aov_channels":c.extra,
        "precision_policy":"exact native old diffuse FLOAT consistency K*oldA; exact dyadic weighted original texture RGB and independent native response K products retained in signed expansions; new D and original C-storedD+unrounded new D round once; exact texture identity preserves original native A/D/C words; result albedo utility separately rounded, not original factorization",
        "source_snapshot_and_final_rehash_verified":true,"all_original_unrelated_native_words_preserved":true,"aggregate_original_receiver_samples":limits.max_samples.min(MAX_SAMPLES)-samples,"aggregate_receiver_decoded_bytes":MAX_BYTES-decoded_bytes,"aggregate_encoded_source_bytes":MAX_BYTES-source_bytes,"aggregate_work":MAX_WORK-work,"compression":c.compression.label(),"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != files.len() {
        return err("unexpected reviewed native diffuse stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed native diffuse package member changed before publication");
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

#[cfg(test)]
mod precision {
    use super::*;
    #[test]
    fn diffuse_texture_retains_hdr_unrounded_chart_and_identity_words() {
        let mut work = MAX_WORK;
        let big = 2f32.powi(75);
        let e = edit_component(big, 1., big, big, &[(2f32.powi(-72), 1.)], &mut work).unwrap();
        assert_eq!(e.beauty, 8.);
        assert_eq!(e.diffuse, 8.);
        let e = edit_component(-1., 0., big, 0., &[(2f32.powi(-75), 1.)], &mut work).unwrap();
        assert_eq!(e.beauty, 0.);
        assert_eq!(e.diffuse, 1.);
        let next = f32::from_bits(0.5f32.to_bits() + 1);
        let e = edit_component(
            0.,
            0.5,
            big,
            big * 0.5,
            &[(0.5, 0.5), (next, 0.5)],
            &mut work,
        )
        .unwrap();
        assert_eq!(e.albedo, 0.5);
        assert_eq!(e.beauty, 2f32.powi(50));
        assert_eq!(e.diffuse, big * 0.5);
        let a = 0.3f32;
        let k = 0.7f32;
        let old = (f64::from(a) * f64::from(k)) as f32;
        let e = edit_component(-0., a, k, old, &[(a, 1.)], &mut work).unwrap();
        assert!(e.identity);
        assert_eq!(e.beauty.to_bits(), 0x8000_0000);
        assert_eq!(e.diffuse.to_bits(), old.to_bits());
    }
}
