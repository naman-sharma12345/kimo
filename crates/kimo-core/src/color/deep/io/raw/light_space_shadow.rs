//! External native deep shadow-map handoff for recorded unshadowed
//! directional direct-light contributions. Camera-space receiver opacity
//! and depth are NEVER replaced by the light-space visibility transfer.
use super::*;

const MODEL: &str = "reviewed_native_deep_light_space_shadow_transfer_v1";
const RAY_MODEL: &str = "orthographic_directional_texel_center_dyadic_65536_v1";
const UN_SHADOWED: &str = "reviewed_unshadowed_selected_direct_light_group_in_beauty";
const APPLIED_CONTRACT: &str = "reviewed_applied_native_deep_shadow_direct_light_group_in_beauty";
const PROJ: &[u8] = b"kimoLightSpaceProjectionId";
const UNITS: &[u8] = b"kimoLightSpaceDepthUnits";
const RAY: &[u8] = b"kimoLightSpaceRayModel";
const ROLE: &[u8] = b"kimoLightSpaceRole";
const GROUP: &[u8] = b"kimoLightSpaceGroup";
const CONTRACT: &[u8] = b"kimoLightSpaceContributionContract";
const MAP_ROLE: &str = "absorption_only_shadow_map";
const ORIGINAL_ROLE: &str = "unshadowed_direct_light_receiver";
const EDITED_ROLE: &str = "shadow_applied_direct_light_receiver";
const GRID: u64 = 65536;
const MAX_MAP_SAMPLES: u64 = 8_000_000;
const FIXED: u64 = 96 << 20;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MapJob {
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
    source_part_index: Option<usize>,
    source_part_name: Option<String>,
}
struct Config {
    shot: Request,
    maps: Vec<MapJob>,
    map_width: u32,
    map_height: u32,
    projection_id: String,
    depth_units: String,
    groups: Vec<LightGroup>,
    selected_group: usize,
    receiver_part_name: Option<String>,
    compression: OutputCompression,
}
fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.as_bytes()[0].is_ascii_alphabetic()
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn config(a: &Value) -> Res<Config> {
    let mut v = a.clone();
    let o = v
        .as_object_mut()
        .ok_or("expected reviewed native light-space shadow transfer object")?;
    let map_width: u32 =
        serde_json::from_value(o.remove("shadow_width").ok_or("missing shadow map width")?)?;
    let map_height: u32 = serde_json::from_value(
        o.remove("shadow_height")
            .ok_or("missing shadow map height")?,
    )?;
    let projection_id: String = serde_json::from_value(
        o.remove("light_projection_id")
            .ok_or("missing reviewed light projection ID")?,
    )?;
    let depth_units: String = serde_json::from_value(
        o.remove("light_depth_units")
            .ok_or("missing explicit light depth units")?,
    )?;
    let ray: String = serde_json::from_value(
        o.remove("light_ray_model")
            .ok_or("missing reviewed orthographic light ray model")?,
    )?;
    let direct: String = serde_json::from_value(
        o.remove("direct_light_group")
            .ok_or("missing actual unshadowed direct-light group name")?,
    )?;
    let contract: String = serde_json::from_value(
        o.remove("direct_light_contract")
            .ok_or("missing reviewed unshadowed direct-light component contract")?,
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
    if o.contains_key("gain_rgb")
        || o.contains_key("tile_size")
        || !hash_ok(&projection_id)
        || !name_ok(&depth_units)
        || ray != RAY_MODEL
        || contract != UN_SHADOWED
        || !(1..=4096).contains(&map_width)
        || !(1..=4096).contains(&map_height)
        || receiver_part_name
            .as_ref()
            .is_some_and(|n| n.is_empty() || n.len() > 255 || n.chars().any(char::is_control))
    {
        return err("reviewed shadow transfer requires exact light-space calibration ID, units, orthographic dyadic-65536 texel model, and explicitly unshadowed recorded direct group");
    }
    let names: Vec<String> = serde_json::from_value(
        o.remove("recorded_light_groups")
            .ok_or("declare all original recorded light groups")?,
    )?;
    if !(1..=8).contains(&names.len()) || names.iter().any(|n| !name_ok(n)) {
        return err(
            "reviewed shadow transfer requires 1..8 bounded complete original recorded groups",
        );
    }
    let mut seen = BTreeSet::new();
    if names.iter().any(|n| !seen.insert(n.to_ascii_lowercase())) {
        return err("duplicate original recorded light-group name");
    }
    let mut groups = names
        .into_iter()
        .map(|name| LightGroup {
            gain_rgb: if name == direct { [0.; 3] } else { [1.; 3] },
            name,
        })
        .collect::<Vec<_>>();
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    let selected_group = groups
        .iter()
        .position(|g| g.name == direct)
        .ok_or("selected unshadowed group absent from reviewed original groups")?;
    let mut maps = Vec::new();
    for f in o
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .filter(|a| (1..=MAX_FRAMES).contains(&a.len()))
        .ok_or("missing bounded reviewed receiver frame rows")?
    {
        let m: MapJob = serde_json::from_value(
            f.as_object_mut()
                .ok_or("invalid receiver frame row")?
                .remove("shadow_map")
                .ok_or("missing reviewed original light-space deep shadow map")?,
        )?;
        if m.bytes < 8
            || !m.source_path.is_absolute()
            || m.source_path.to_str().is_none_or(|s| s.len() > 4096)
            || !path_ok(&m.source_path)
            || !hash_ok(&m.sha256)
            || m.source_part_index.is_some_and(|i| i >= 64)
            || m.source_part_name
                .as_ref()
                .is_some_and(|n| n.is_empty() || n.len() > 255 || n.chars().any(char::is_control))
        {
            return err("reviewed light-space shadow map requires exact absolute source path, bytes, digest and bounded selected part");
        }
        maps.push(m);
    }
    let shot: Request = serde_json::from_value(v)?;
    shot.admit(true)?;
    let mut paths = BTreeSet::new();
    let mut bytes = MAX_BYTES;
    for (r, m) in shot.frames.iter().zip(&maps) {
        if !paths.insert(&r.source_path) || !paths.insert(&m.source_path) {
            return err(
                "reviewed shadow map or camera receiver path reused across roles or frames",
            );
        }
        bytes = bytes
            .checked_sub(r.bytes)
            .and_then(|n| n.checked_sub(m.bytes))
            .ok_or("reviewed shadow aggregate encoded source limit")?;
    }
    let visits = (u64::from(shot.width) * u64::from(shot.height)
        + u64::from(map_width) * u64::from(map_height))
        * shot.frames.len() as u64;
    if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples) {
        return err("reviewed shadow aggregate camera/light raster visit limit");
    }
    Ok(Config {
        shot,
        maps,
        map_width,
        map_height,
        projection_id,
        depth_units,
        groups,
        selected_group,
        receiver_part_name,
        compression,
    })
}
fn explicit_part(r: &RawReader, name: Option<&str>) -> Res<()> {
    if r.source.multipart && (name.is_none() || r.source.part_name.as_deref() != name)
        || !r.source.multipart && name.is_some()
    {
        return err(
            "reviewed shadow original multipart requires the selected actual exact part name",
        );
    }
    Ok(())
}
fn physical(r: &RawReader) -> Res<()> {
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
        return err("reviewed shadow requires physically explicit native original color, optical association and source clock");
    }
    if r.attrs.contains_key(b"multiView".as_slice())
        || r.attrs
            .get(b"deepImageState".as_slice())
            .is_some_and(|(t, v)| t != b"deepImageState" || v.len() != 1 || v[0] > 3)
    {
        return err("unsupported native shadow original view or deep image state");
    }
    Ok(())
}
fn header(
    r: &mut RawReader,
    c: &Config,
    req: &Request,
    frame: i64,
    is_map: bool,
    edited: bool,
) -> Res<Attrs> {
    physical(r)?;
    let role = if is_map {
        MAP_ROLE
    } else if edited {
        EDITED_ROLE
    } else {
        ORIGINAL_ROLE
    };
    let mut tags = vec![
        (PROJ, c.projection_id.as_str()),
        (UNITS, c.depth_units.as_str()),
        (RAY, RAY_MODEL),
        (ROLE, role),
    ];
    if is_map {
        if r.attrs.contains_key(GROUP)
            || r.attrs.contains_key(CONTRACT)
            || r.attrs.contains_key(b"idManifest".as_slice())
        {
            return err("light-space absorption-only shadow map accepts no recorded light group or undeclared native IDs");
        }
    } else {
        tags.push((GROUP, c.groups[c.selected_group].name.as_str()));
        tags.push((
            CONTRACT,
            if edited {
                APPLIED_CONTRACT
            } else {
                UN_SHADOWED
            },
        ));
    }
    for (key, value) in &tags {
        if !r
            .attrs
            .get(*key)
            .is_some_and(|(t, v)| t == b"string" && v == value.as_bytes())
        {
            return err(
                "native original shadow light-space projection/units/role/group contract mismatch",
            );
        }
    }
    // Existing camera-native delivery admission remains unchanged. Temporarily
    // route ONLY the verified typed light-space metadata around its generic
    // unknown-attribute refusal, then preserve the exact original attributes.
    let mut removed = Attrs::new();
    for (key, _) in &tags {
        removed.insert(
            key.to_vec(),
            r.attrs
                .remove(*key)
                .ok_or("missing reviewed light-space tag")?,
        );
    }
    let out = if is_map {
        attrs(r, req, frame, true)
    } else {
        delivery_metadata(r, req, frame)
    };
    r.attrs.extend(removed.clone());
    let mut out = out?;
    out.extend(removed);
    if !is_map && !edited {
        out.insert(
            ROLE.to_vec(),
            (b"string".to_vec(), EDITED_ROLE.as_bytes().to_vec()),
        );
        out.insert(
            CONTRACT.to_vec(),
            (b"string".to_vec(), APPLIED_CONTRACT.as_bytes().to_vec()),
        );
        // A later invocation must never interpret already-shadowed recorded
        // direct radiance as an original unshadowed component.
    }
    Ok(out)
}
fn map_view(c: &Config, frame: i64) -> Request {
    let r = &c.shot;
    Request {
        output_dir: r.output_dir.clone(),
        width: c.map_width,
        height: c.map_height,
        first_frame: frame,
        rate: Rate {
            num: r.rate.num,
            den: r.rate.den,
        },
        gamut: r.gamut,
        reference_white_nits: r.reference_white_nits,
        association: r.association.clone(),
        overlap_model: r.overlap_model.clone(),
        coincident_points: r.coincident_points.clone(),
        source_part_index: None,
        id_channel: String::new(),
        id_high_channel: None,
        selection: vec![],
        frames: vec![],
    }
}
#[derive(Clone, Copy)]
struct Blocker {
    z: f32,
    back: f32,
    a: [f32; 4],
}
struct Map {
    layout: Layout,
    ends: Vec<usize>,
    records: Vec<Blocker>,
    native: RawProof,
    memory: u64,
}
fn load_map(
    mut r: RawReader,
    c: &Config,
    frame: i64,
    available: u64,
    work: &mut usize,
) -> Res<Map> {
    header(&mut r, c, &map_view(c, frame), frame, true, false)?;
    let channels = r.output_channels.clone();
    let ch = &channels;
    let slot = |n: &[u8]| ch.iter().position(|c| c.name.as_slice() == n);
    let opt = |n: &[u8]| -> Res<usize> {
        let i = slot(n).ok_or("missing light-space native shadow optical channel")?;
        if !matches!(ch[i].kind, 1 | 2) {
            return err("light-space shadow requires native HALF/FLOAT depth and opacity");
        }
        Ok(i)
    };
    let z = opt(b"Z")?;
    let back = opt(b"ZBack")?;
    let a = [opt(b"AR")?, opt(b"AG")?, opt(b"AB")?, opt(b"A")?];
    let rgb = if [b"R".as_slice(), b"G", b"B"]
        .iter()
        .any(|n| slot(n).is_some())
    {
        Some([opt(b"R")?, opt(b"G")?, opt(b"B")?])
    } else {
        None
    };
    if [z, back].into_iter().chain(a).any(|i| ch[i].p_linear != 1)
        || rgb.is_some_and(|rgb| rgb.into_iter().any(|i| ch[i].p_linear != 0))
    {
        return err("reviewed original shadow depth/opacity require native data pLinear and optional zero RGB require color declarations");
    }
    if ch.len() != 6 + rgb.map_or(0, |_| 3) {
        return err("light-space shadow map must contain only explicit original depth, four opacities and optionally exactly-zero RGB");
    }
    let layout = r.source.lay.clone();
    let n = r.source.declared_samples();
    if n > MAX_MAP_SAMPLES {
        return err("reviewed shadow light-space sample storage bound exceeded");
    }
    let count = layout
        .w
        .checked_mul(layout.h)
        .and_then(|x| x.checked_add(1))
        .ok_or("shadow map ray count overflow")?;
    let memory = n
        .checked_mul(std::mem::size_of::<Blocker>() as u64)
        .and_then(|x| x.checked_add((count as u64) * std::mem::size_of::<usize>() as u64))
        .ok_or("shadow map memory overflow")?;
    let retained = r.source.retained_chunks_bytes() as u64;
    if memory.checked_add(retained).is_none_or(|v| v > available) {
        return err("reviewed shadow map retained sample/ray memory bound");
    }
    crate::resource_limits::reserve(usize::try_from(FIXED + memory + retained)?)?;
    let mut ends = Vec::new();
    let mut records = Vec::new();
    ends.try_reserve_exact(count)?;
    records.try_reserve_exact(usize::try_from(n)?)?;
    let memory = (records.capacity() as u64) * std::mem::size_of::<Blocker>() as u64
        + (ends.capacity() as u64) * std::mem::size_of::<usize>() as u64;
    if memory.checked_add(retained).is_none_or(|v| v > available) {
        return err("reviewed shadow actual map capacity exceeds memory budget");
    }
    ends.push(0);
    let mut audit = Audit::new(ch, false, false);
    for y in 0..layout.h {
        crate::guard::check();
        let plan = memory
            .checked_add(retained)
            .and_then(|x| x.checked_add(r.plan(y)))
            .and_then(|x| x.checked_add(2 << 20))
            .ok_or("shadow map row memory overflow")?;
        if plan > available {
            return err("reviewed shadow native source row exceeds map memory bound");
        }
        crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
        let row = r.row(y)?;
        audit.native(&row)?;
        charge(work, row.ends.len() + row.n() * 16)?;
        let start = records.len();
        for j in 0..row.n() {
            if j % 1024 == 0 {
                crate::guard::check();
            }
            let value = |i| Optical::value(ch, &row, i, j);
            let z = value(z)?;
            let back = value(back)?;
            let alpha = [value(a[0])?, value(a[1])?, value(a[2])?, value(a[3])?];
            if z < 0. || back < z || alpha.iter().any(|v| !(0. ..=1.).contains(v)) {
                return err("invalid original light-space shadow depth or component opacity");
            }
            if let Some(rgb) = rgb {
                for i in rgb {
                    if value(i)? != 0. {
                        return err("light-space shadow map must be absorption-only; original RGB emission is unsupported");
                    }
                }
            }
            records.push(Blocker { z, back, a: alpha });
        }
        for &e in &row.ends {
            ends.push(
                start
                    .checked_add(e)
                    .ok_or("shadow map ray offset overflow")?,
            );
        }
    }
    if records.len() as u64 != n
        || r.source.samples as u64 != n
        || ends.len() != count
        || ends.last().copied() != Some(records.len())
    {
        return err("shadow map original native sample/ray extent differs");
    }
    r.source.unchanged()?;
    let native = audit.finish(ch)?;
    let mem = (records.capacity() as u64) * std::mem::size_of::<Blocker>() as u64
        + (ends.capacity() as u64) * std::mem::size_of::<usize>() as u64;
    if mem > available {
        return err("shadow map actual retained native ray storage exceeds memory bound");
    }
    Ok(Map {
        layout,
        ends,
        records,
        native,
        memory: mem,
    })
}
#[derive(Clone, Copy)]
struct Tap {
    at: usize,
    weight: f64,
}
fn taps(u: f32, v: f32, z: f32, w: usize, h: usize) -> Res<([Tap; 4], usize)> {
    if !u.is_finite() || !v.is_finite() || !z.is_finite() || u < 0. || v < 0. || z < 0. {
        return err("native receiver light-space coordinates must be finite and nonnegative");
    }
    let u = f64::from(u) * GRID as f64;
    let v = f64::from(v) * GRID as f64;
    if u.fract() != 0.
        || v.fract() != 0.
        || u > (w - 1) as f64 * GRID as f64
        || v > (h - 1) as f64 * GRID as f64
    {
        return err("native receiver light coordinates require exact dyadic 1/65536 texel grid within map pixel-center bounds");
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
                return err("native light-space nonzero reconstruction tap outside reviewed map");
            }
            out[n] = Tap {
                at: (y + dy) * w + x + dx,
                weight: (wx * wy) as f64 / (GRID * GRID) as f64,
            };
            n += 1;
        }
    }
    if n == 0 || out[..n].iter().map(|t| t.weight).sum::<f64>() != 1. {
        return err("invalid exact dyadic light-space footprint weights");
    }
    Ok((out, n))
}
#[derive(Clone, Copy)]
struct Transfer {
    t: [f64; 4],
    loss: [f64; 4],
}
#[derive(Serialize)]
struct Stats {
    selected_samples: u64,
    selected_samples_with_unchanged_rounded_words: u64,
    exact_rgb_unshadowed_samples: u64,
    zero_original_direct_group_samples: u64,
    changed_receiver_rgb_words: u64,
    changed_group_rgb_words: u64,
    map_ray_queries: u64,
    map_blocker_record_visits: u64,
    receiver_equal_depth_point_exclusions: u64,
    partial_volume_visits: u64,
    minimum_selected_light_transmission: [f64; 4],
    maximum_selected_light_loss: [f64; 4],
}
impl Default for Stats {
    fn default() -> Self {
        Self {
            selected_samples: 0,
            selected_samples_with_unchanged_rounded_words: 0,
            exact_rgb_unshadowed_samples: 0,
            zero_original_direct_group_samples: 0,
            changed_receiver_rgb_words: 0,
            changed_group_rgb_words: 0,
            map_ray_queries: 0,
            map_blocker_record_visits: 0,
            receiver_equal_depth_point_exclusions: 0,
            partial_volume_visits: 0,
            minimum_selected_light_transmission: [1.; 4],
            maximum_selected_light_loss: [0.; 4],
        }
    }
}
fn query(map: &Map, tap: Tap, z: f32, stats: &mut Stats, work: &mut usize) -> Res<Transfer> {
    let lo = map.ends[tap.at];
    let hi = map.ends[tap.at + 1];
    let rows = &map.records[lo..hi];
    stats.map_ray_queries += 1;
    stats.map_blocker_record_visits += rows.len() as u64;
    charge(work, 8 + rows.len() * 8)?;
    let mut tau = [Sum::default(); 4];
    let mut opaque = [false; 4];
    for r in rows {
        if r.z >= z {
            if r.z == z && r.z == r.back {
                stats.receiver_equal_depth_point_exclusions += 1;
            }
            continue;
        }
        let fraction = if r.back == r.z || r.back <= z {
            1.
        } else {
            stats.partial_volume_visits += 1;
            (f64::from(z) - f64::from(r.z)) / (f64::from(r.back) - f64::from(r.z))
        };
        if !fraction.is_finite() || !(0. ..=1.).contains(&fraction) || fraction == 0. {
            return err("invalid partial native light-space volume path fraction");
        }
        for k in 0..4 {
            let a = r.a[k];
            if a == 0. || opaque[k] {
                continue;
            }
            if a == 1. {
                opaque[k] = true;
                continue;
            }
            let t = -(-f64::from(a)).ln_1p();
            tau[k].weighted(fraction, t, work)?;
        }
    }
    let mut tr = Transfer {
        t: [1.; 4],
        loss: [0.; 4],
    };
    for k in 0..4 {
        if opaque[k] {
            tr.t[k] = 0.;
            tr.loss[k] = 1.;
        } else if tau[k].n != 0 {
            let t = tau[k].value();
            if !t.is_finite() || t < 0. {
                return err("invalid finite light-space optical thickness");
            }
            tr.t[k] = (-t).exp();
            tr.loss[k] = -(-t).exp_m1();
        }
        if !(0. ..=1.).contains(&tr.t[k]) || !(0. ..=1.).contains(&tr.loss[k]) {
            return err("invalid light-space component residual/loss");
        }
    }
    Ok(tr)
}
// Retain both stable low-extinction loss and near-opaque surviving residual.
// Every filtered term is accumulated from original FLOAT group and exact
// dyadic weights with retained FMA products; never quantize a T-1 gain.
fn add_scaled(dst: &mut Sum, src: &Sum, scale: f64, work: &mut usize) -> Res<()> {
    for &x in &src.parts[..src.n] {
        let p = x * scale;
        if !p.is_finite() {
            return err("shadow direct group expansion overflow");
        }
        dst.add(p, work)?;
        dst.add(x.mul_add(scale, -p), work)?;
    }
    Ok(())
}
fn edit_component(
    beauty: f32,
    g: f32,
    k: usize,
    ts: &[(Tap, Transfer)],
    work: &mut usize,
) -> Res<(f32, f32)> {
    if g == 0. || ts.iter().all(|(_, t)| t.loss[k] == 0.) {
        return Ok((beauty, g));
    }
    let mut delta = Sum::default();
    for (tap, tr) in ts {
        if tr.loss[k] == 0. {
            continue;
        }
        let mut p = Sum::default();
        if tr.t[k] >= 0.5 {
            p.product(tr.loss[k], g, work)?;
            add_scaled(&mut delta, &p, -tap.weight, work)?;
        } else {
            // C-G plus the small surviving originally recorded contribution.
            delta.product(-tap.weight, g, work)?;
            p.product(tr.t[k], g, work)?;
            add_scaled(&mut delta, &p, tap.weight, work)?;
        }
    }
    let mut l = delta;
    let mut c = delta;
    l.product(1., g, work)?;
    c.product(1., beauty, work)?;
    Ok((c.f32(work)?, l.f32(work)?))
}
fn coords(r: &RawReader, route: &Routes, groups: &[GroupRoute]) -> Res<[usize; 3]> {
    rgba_float(r, route, false)?;
    let ch = &r.output_channels;
    let mut out = [0; 3];
    for (i, n) in [b"light.U".as_slice(), b"light.V", b"light.Z"]
        .into_iter()
        .enumerate()
    {
        let j = ch
            .iter()
            .position(|x| x.name == n)
            .ok_or("missing actual renderer-native receiver light.U/V/Z coordinates")?;
        if ch[j].kind != 2
            || ch[j].p_linear != 1
            || route.ids.contains(j)
            || groups.iter().any(|g| g.slots.contains(&j))
        {
            return err("receiver light.U/V/Z require exact distinct native FLOAT data channels");
        }
        out[i] = j;
    }
    Ok(out)
}
fn edit_row(
    row: &mut RawRow,
    ch: &[Channel],
    route: &Routes,
    map: &Mapping,
    groups: &[GroupRoute],
    coord: [usize; 3],
    c: &Config,
    shadow: Option<&Map>,
    before: &mut Audit,
    after: Option<&mut Audit>,
    stats: &mut Stats,
    transfer_hash: &mut Sha256,
    work: &mut usize,
) -> Res<()> {
    route.ids.validate_row(row)?;
    before.native(row)?;
    charge(work, row.ends.len() + row.n() * (28 + groups.len() * 6))?;
    let mut after = after;
    let ar = route
        .component_a
        .ok_or("missing receiver component opacities")?;
    let back = route.back.ok_or("missing receiver camera ZBack")?;
    for j in 0..row.n() {
        if j % 1024 == 0 {
            crate::guard::check();
        }
        let id = route.ids.read(row, j)?;
        if map.known.binary_search(&id).is_err() {
            return err("native shadow receiver contains undeclared original identity");
        }
        let selected = map.selected.contains(&id);
        let get = |i| Optical::value(ch, row, i, j);
        let z = get(route.z)?;
        let zb = get(back)?;
        let a = [get(ar[0])?, get(ar[1])?, get(ar[2])?, get(route.rgba[3])?];
        if z < 0. || zb < z || a.iter().any(|v| !(0. ..=1.).contains(v)) {
            return err("invalid original shadow receiver camera depth or opacity");
        }
        if selected && z != zb {
            return err("native light-space shadow edit only admits selected original point-surface camera records, not volume lighting");
        }
        let (taps, n) = taps(
            get(coord[0])?,
            get(coord[1])?,
            get(coord[2])?,
            c.map_width as usize,
            c.map_height as usize,
        )?;
        let lz = get(coord[2])?;
        let rgb = [
            get(route.rgba[0])?,
            get(route.rgba[1])?,
            get(route.rgba[2])?,
        ];
        let mut raw = [[0u8; 4]; 3];
        for (k, s) in route.rgba[..3].iter().enumerate() {
            raw[k] = row.planes[*s][j * 4..(j + 1) * 4].try_into()?;
        }
        before.rgb(selected, &raw);
        let mut vals = [[0.; 3]; 8];
        for (i, g) in groups.iter().enumerate() {
            for k in 0..3 {
                vals[i][k] = get(g.slots[k])?;
            }
        }
        before.group_words(selected, &vals[..groups.len()]);
        if let Some(shadow) = shadow.filter(|_| selected) {
            stats.selected_samples += 1;
            let mut ts = [(
                Tap { at: 0, weight: 0. },
                Transfer {
                    t: [1.; 4],
                    loss: [0.; 4],
                },
            ); 4];
            for i in 0..n {
                ts[i] = (taps[i], query(shadow, taps[i], lz, stats, work)?);
            }
            for k in 0..4 {
                let mut tr = Sum::default();
                let mut loss = Sum::default();
                for (tap, v) in &ts[..n] {
                    tr.weighted(tap.weight, v.t[k], work)?;
                    loss.weighted(tap.weight, v.loss[k], work)?;
                }
                let t = tr.f32(work)?;
                let l = loss.f32(work)?;
                transfer_hash.update(&t.to_le_bytes());
                transfer_hash.update(&l.to_le_bytes());
                stats.minimum_selected_light_transmission[k] =
                    stats.minimum_selected_light_transmission[k].min(tr.value());
                stats.maximum_selected_light_loss[k] =
                    stats.maximum_selected_light_loss[k].max(loss.value());
            }
            if ts[..n]
                .iter()
                .all(|(_, v)| v.loss[..3].iter().all(|x| *x == 0.))
            {
                stats.exact_rgb_unshadowed_samples += 1;
            }
            if vals[c.selected_group].iter().all(|g| *g == 0.) {
                stats.zero_original_direct_group_samples += 1;
            }
            let g = &groups[c.selected_group];
            let mut changed = false;
            for k in 0..3 {
                let old = vals[c.selected_group][k];
                let (v, gv) = edit_component(rgb[k], old, k, &ts[..n], work)?;
                if raw[k] != v.to_le_bytes() {
                    stats.changed_receiver_rgb_words += 1;
                    changed = true;
                }
                if old.to_bits() != gv.to_bits() {
                    stats.changed_group_rgb_words += 1;
                    changed = true;
                }
                raw[k] = v.to_le_bytes();
                row.planes[route.rgba[k]][j * 4..(j + 1) * 4].copy_from_slice(&raw[k]);
                vals[c.selected_group][k] = gv;
                row.planes[g.slots[k]][j * 4..(j + 1) * 4].copy_from_slice(&gv.to_le_bytes());
            }
            if !changed {
                stats.selected_samples_with_unchanged_rounded_words += 1;
            }
        }
        if let Some(a) = after.as_mut() {
            a.rgb(selected, &raw);
            a.group_words(selected, &vals[..groups.len()]);
        }
    }
    if let Some(a) = after {
        a.native(row)?;
    }
    Ok(())
}
fn snapshot(
    path: &Path,
    bytes: u64,
    sha: &str,
    scratch: PathBuf,
    unique: &mut BTreeSet<PathBuf>,
    remaining: &mut u64,
) -> Res<(Plate, Snapshot)> {
    let canonical = canonical_regular(path)?;
    if !unique.insert(canonical.clone()) {
        return err("reviewed native light-space shadow original canonical path reused across roles or frames");
    }
    let plate = Plate {
        source_path: canonical,
        sha256: sha.into(),
    };
    let mut budget = bytes.min(*remaining);
    let snap = Snapshot::copy(&plate, scratch, &mut budget)?;
    if snap.stamp.len() != bytes || budget != 0 {
        return err("reviewed shadow original byte count differs");
    }
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or("reviewed shadow aggregate source byte budget")?;
    Ok((plate, snap))
}
fn pin(path: &Path, plate: &Plate, snap: Snapshot, pins: &mut Vec<Pin>) -> Res<()> {
    snap.verify(plate)?;
    if canonical_regular(path)? != plate.source_path {
        return err("reviewed shadow source path alias changed");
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
fn same_basis(a: &Layout, b: &Layout) -> bool {
    [
        b"chromaticities".as_slice(),
        b"colorInteropID",
        b"whiteLuminance",
        b"adoptedNeutral",
    ]
    .into_iter()
    .all(|k| a.meta.get(k) == b.meta.get(k))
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
        .ok_or("insufficient reviewed shadow memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&req.output_dir)?;
    let mut unique = BTreeSet::new();
    let mut pins = Vec::new();
    let mut source_bytes = MAX_BYTES;
    let mut decoded_bytes = MAX_BYTES;
    let mut output_bytes = MAX_BYTES;
    let mut samples = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut receiver_reg = None::<Layout>;
    let mut shadow_reg = None::<Layout>;
    let mut channel_ref = None::<Vec<Channel>>;
    let mut mapping_ref = None::<(String, Vec<Selected>, &'static str)>;
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for (job, shadow_job) in req.frames.iter().zip(&c.maps) {
        crate::guard::check();
        let (shadow_plate, shadow_snap) = snapshot(
            &shadow_job.source_path,
            shadow_job.bytes,
            &shadow_job.sha256,
            stage.dir.join("reviewed-light-space.exr"),
            &mut unique,
            &mut source_bytes,
        )?;
        let r = open(
            &shadow_snap.path,
            shadow_job.source_part_index,
            available,
            samples.min(MAX_MAP_SAMPLES),
            limits.max_pixels,
        )?;
        explicit_part(&r, shadow_job.source_part_name.as_deref())?;
        let (map_n, map_decoded, map_part, map_part_name) = (
            r.source.declared_samples(),
            r.source.declared_bytes(),
            r.source.part_index,
            r.source.part_name.clone(),
        );
        samples = samples
            .checked_sub(map_n)
            .ok_or("reviewed shadow aggregate source sample budget")?;
        decoded_bytes = decoded_bytes
            .checked_sub(map_decoded)
            .ok_or("reviewed shadow aggregate decoded source byte budget")?;
        let shadow = load_map(r, &c, job.frame, available, &mut work)?;
        if shadow_reg.as_ref().is_some_and(|l| l != &shadow.layout) {
            return err("reviewed original light-space shadow map raster/color registration changed across shot");
        }
        if shadow_reg.is_none() {
            shadow_reg = Some(shadow.layout.clone());
        }
        // Complete shadow snapshot native sample audit finishes before the
        // independent camera-space receiver is opened.
        let map_memory = shadow.memory;
        let free = available
            .checked_sub(map_memory)
            .filter(|v| *v > 0)
            .ok_or("reviewed shadow retained map leaves insufficient receiver memory")?;
        let (receiver_plate, receiver_snap) = snapshot(
            &job.source_path,
            job.bytes,
            &job.sha256,
            stage.dir.join("reviewed-camera-receiver.exr"),
            &mut unique,
            &mut source_bytes,
        )?;
        let mut reader = open(
            &receiver_snap.path,
            req.source_part_index,
            free,
            samples,
            limits.max_pixels,
        )?;
        explicit_part(&reader, c.receiver_part_name.as_deref())?;
        let declared = reader.source.declared_samples();
        let decoded = reader.source.declared_bytes();
        samples = samples
            .checked_sub(declared)
            .ok_or("reviewed shadow aggregate receiver sample budget")?;
        decoded_bytes = decoded_bytes
            .checked_sub(decoded)
            .ok_or("reviewed shadow aggregate receiver decoded source byte budget")?;
        let layout = reader.source.lay.clone();
        if !same_basis(&shadow.layout, &layout) {
            return err("reviewed light-space shadow and camera receiver must use the same exact scene-linear optical color basis");
        }
        if receiver_reg.as_ref().is_some_and(|l| l != &layout) {
            return err(
                "reviewed camera receiver original raster/color registration changed across shot",
            );
        }
        if receiver_reg.is_none() {
            receiver_reg = Some(layout.clone());
        }
        let channels = reader.output_channels.clone();
        if channel_ref.as_ref().is_some_and(|ch| {
            ch.iter()
                .map(|x| &x.name)
                .ne(channels.iter().map(|x| &x.name))
        }) {
            return err("reviewed native camera receiver channel names changed across shot");
        }
        if channel_ref.is_none() {
            channel_ref = Some(channels.clone());
        }
        let header = header(&mut reader, &c, req, job.frame, false, false)?;
        let manifest_sha = sha256_hex(&header[b"idManifest".as_slice()].1);
        let route = Routes::new_with_extra(&reader, req, true, c.groups.len() * 3 + 3)?;
        let groups = bind_groups(&reader, &route, &c.groups)?;
        let coordinate = coords(&reader, &route, &groups)?;
        let mapped = mapping(&reader, req)?;
        if mapping_ref
            .as_ref()
            .is_some_and(|(h, _, _)| h != &mapped.semantic_sha256)
        {
            return err("native shadow receiver IDManifest semantics changed across reviewed shot");
        }
        if mapping_ref.is_none() {
            mapping_ref = Some((
                mapped.semantic_sha256.clone(),
                mapped.rows.clone(),
                mapped.lifetime,
            ));
        }
        let name = format!("frame_{:08}.exr", job.frame);
        let dest = stage.dir.join(&name);
        let mut writer = RawWriter::create(
            dest.to_str()
                .ok_or("invalid native shadow receiver output path")?,
            &layout,
            &channels,
            header.clone(),
            None,
            (free / 192).min(4194304) as usize,
            (free / 4).min(128 << 20) as usize,
            c.compression,
        )?;
        let mut original = Audit::new(&channels, false, true);
        let mut expected = Audit::new(&channels, false, true);
        let mut stats = Stats::default();
        let mut transfer_hash = Sha256::new();
        let reserve = |r: &RawReader, y: usize, w: u64| -> Res<()> {
            let plan = map_memory
                .checked_add(r.source.retained_chunks_bytes() as u64)
                .and_then(|x| x.checked_add(r.plan(y)))
                .and_then(|x| x.checked_add(w))
                .and_then(|x| x.checked_add(4 << 20))
                .ok_or("native shadow receiver aggregate row memory overflow")?;
            if plan > available {
                return err("native shadow receiver plus original light map row memory bound");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
            Ok(())
        };
        for y in 0..layout.h {
            crate::guard::check();
            reserve(&reader, y, writer.retained())?;
            let mut row = reader.row(y)?;
            edit_row(
                &mut row,
                &channels,
                &route,
                &mapped,
                &groups,
                coordinate,
                &c,
                Some(&shadow),
                &mut original,
                Some(&mut expected),
                &mut stats,
                &mut transfer_hash,
                &mut work,
            )?;
            writer.row(row)?;
        }
        if reader.source.samples as u64 != declared {
            return err("reviewed shadow did not consume every original receiver record");
        }
        reader.source.unchanged()?;
        let receiver_part = reader.source.part_index;
        let receiver_part_name = reader.source.part_name.clone();
        let before = original.finish(&channels)?;
        let want = expected.finish(&channels)?;
        if stats.selected_samples != before.selected_records {
            return err("reviewed shadow selected original receiver sample inventory differs");
        }
        check_preserved(&before, &want, false, &c.groups)?;
        let map_raw = shadow.native;
        drop(shadow.records);
        drop(shadow.ends);
        drop(reader);
        drop(mapped);
        writer.finish()?;
        pin(
            &shadow_job.source_path,
            &shadow_plate,
            shadow_snap,
            &mut pins,
        )?;
        pin(&job.source_path, &receiver_plate, receiver_snap, &mut pins)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&dest, None)?;
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("reviewed native shadow aggregate output bytes")?;
        let mut reopened = open(&dest, None, available, declared, limits.max_pixels)?;
        if reopened.source.lay != layout
            || reopened.source.declared_samples() != declared
            || reopened.source.declared_bytes() != decoded
            || !same_channels(&channels, &reopened.output_channels)
            || header.iter().any(|(k, v)| reopened.attrs.get(k) != Some(v))
            || self::header(&mut reopened, &c, req, job.frame, false, true)? != header
        {
            return err("native shadow staged receiver layout/channels/source-clock or calibrated light-space metadata changed on reopen");
        }
        let route = Routes::new_with_extra(&reopened, req, true, c.groups.len() * 3 + 3)?;
        let groups = bind_groups(&reopened, &route, &c.groups)?;
        let coordinate = coords(&reopened, &route, &groups)?;
        let mapped = mapping(&reopened, req)?;
        let mut actual = Audit::new(&channels, false, true);
        let mut unused = Stats::default();
        let mut unused_hash = Sha256::new();
        for y in 0..layout.h {
            crate::guard::check();
            reserve_row(&reopened, y, 0, available)?;
            let mut row = reopened.row(y)?;
            edit_row(
                &mut row,
                &channels,
                &route,
                &mapped,
                &groups,
                coordinate,
                &c,
                None,
                &mut actual,
                None,
                &mut unused,
                &mut unused_hash,
                &mut work,
            )?;
        }
        if reopened.source.samples as u64 != declared {
            return err("native shadow reopened receiver original sample count mismatch");
        }
        reopened.source.unchanged()?;
        let actual = actual.finish(&channels)?;
        if actual != want {
            return err("native shadow reopened receiver words differ from complete expected original-group edit audit");
        }
        drop(reopened);
        let (now, hash) = digest_file(&dest, Some(stamp.len()))?;
        if hash != sha || !same_stamp(&now, &stamp) {
            return err("native shadow output changed on native reopen");
        }
        reports.push(json!({"frame":job.frame,"source":job,"source_part_index":receiver_part,"source_part_name":receiver_part_name,
            "shadow_map":shadow_job,"shadow_actual_part_index":map_part,"shadow_actual_part_name":map_part_name,"shadow_original_raw":map_raw,
            "id_manifest_original_compressed_attribute_sha256":manifest_sha,"original_raw":before,"expected_edited_raw":want,"reopened_edited_raw":actual,
            "selected_light_transfer_and_loss_rgba_f32le_sha256":transfer_hash.finish_hex(),"stats":stats,
            "channels":channels.iter().map(|ch|json!({"name":String::from_utf8_lossy(&ch.name),"native_kind":ch.kind,"p_linear":ch.p_linear})).collect::<Vec<_>>() }));
        frame_rows.push(json!({"frame":job.frame,"file":name,"bytes":stamp.len(),"sha256":sha}));
        files.push((dest, stamp.len(), sha));
    }
    let (semantic, selected, lifetime) =
        mapping_ref.ok_or("empty reviewed shadow receiver shot")?;
    let m = json!({"schema":SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,"rate":{"num":req.rate.num,"den":req.rate.den},"gamut":req.gamut,
        "reference_white_nits":req.reference_white_nits,"association":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,"id_channel":req.id_channel,"id_high_channel":req.id_high_channel,
        "id_manifest_semantic_sha256":semantic,"frames":frame_rows});
    let p = json!({"model":MODEL,"scope":"reviewed light-space absorption-only homogeneous optical intervals and preceding points; actual camera receiver point-surface native light.U/V/Z projected coordinates and explicitly recorded unshadowed direct group; no inferred lighting, volume receiver edits, cross-basis spectral transfer or camera opacity changes",
        "light_projection_id":c.projection_id,"light_depth_units":c.depth_units,"light_ray_model":RAY_MODEL,"shadow_width":c.map_width,"shadow_height":c.map_height,
        "point_boundary":"strictly_before_receiver; exact depth ties excluded","filter":"exact dyadic 1/65536 texel-center coordinates; nonzero 1..4 bilinear taps, original partial-ray extinction before filtering; no out-of-bounds clamp/extrapolation",
        "direct_light_group":c.groups[c.selected_group].name,"recorded_light_groups":c.groups.iter().map(|g|&g.name).collect::<Vec<_>>(),"direct_light_contract":UN_SHADOWED,
        "precision_policy":"thin loss=-expm1(-tau), opaque surviving residual=exp(-tau); unrounded exact weighted original group delta products accumulated into native group and beauty, one final FLOAT rounding; actual zero loss preserves original signed words",
        "id_manifest_lifetime":lifetime,"selected":selected,"native_original_opacity_depth_id_order_verified":true,"original_compressed_id_manifest_verified":true,
        "source_snapshot_and_final_rehash_verified":true,"aggregate_original_receiver_and_map_samples":limits.max_samples.min(MAX_SAMPLES)-samples,
        "aggregate_source_decoded_bytes":MAX_BYTES-decoded_bytes,"aggregate_encoded_source_bytes":MAX_BYTES-source_bytes,"aggregate_work":MAX_WORK-work,
        "compression":c.compression.label(),"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != files.len() {
        return err("unexpected reviewed native shadow stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed native shadow packaged member changed before publication");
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
    fn native_shadow_delta_keeps_thin_loss_and_near_opaque_surviving_radiance() {
        let mut work = MAX_WORK;
        let big = 2f32.powi(75);
        let tap = Tap { at: 0, weight: 1. };
        let thin = Transfer {
            t: [1.; 4],
            loss: [2f64.powi(-75), 0., 0., 0.],
        };
        let (c, g) = edit_component(1., big, 0, &[(tap, thin)], &mut work).unwrap();
        assert_eq!(c.to_bits(), 0);
        assert_eq!(g.to_bits(), big.to_bits());
        let near = Transfer {
            t: [2f64.powi(-72), 1., 1., 1.],
            loss: [1., 0., 0., 0.],
        };
        let (c, g) = edit_component(big, big, 0, &[(tap, near)], &mut work).unwrap();
        assert_eq!(c, 8.);
        assert_eq!(g, 8.);
        let (c, g) = edit_component(-0., -0., 1, &[(tap, near)], &mut work).unwrap();
        assert_eq!(c.to_bits(), 0x8000_0000);
        assert_eq!(g.to_bits(), 0x8000_0000);
        let (ts, n) = taps(0.5, 0.25, 3., 2, 2).unwrap();
        assert_eq!(n, 4);
        assert_eq!(
            ts[..n].iter().map(|t| t.weight).collect::<Vec<_>>(),
            vec![0.375, 0.125, 0.375, 0.125]
        );
        assert!(taps(f32::from_bits(0.5f32.to_bits() + 1), 0., 2., 2, 2).is_err());
        assert!(taps(1.125, 1., 2., 2, 2).is_err());
    }
}
