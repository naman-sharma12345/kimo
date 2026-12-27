//! Physically defined density/radiance remap of explicitly associated passes.
//! Keep native per-sample depth, identity and all unedited utility bits.
//! No unpremultiplication, point coverage inference or opaque-sample removal.
use super::id_words::{Domain, Slots};
use super::*;
#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    #[default]
    Beauty,
    Holdout,
}
#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Scope {
    #[default]
    VolumesOnly,
    AllSamples,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    r: String,
    g: String,
    b: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    opacity_channel: String,
    #[serde(default)]
    color_passes: Vec<Pass>,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    scope: Scope,
    density_scale: f64,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum MaskMode {
    Keep,
    Remove,
}
impl MaskMode {
    fn label(self) -> &'static str {
        if self == Self::Keep {
            "keep"
        } else {
            "remove"
        }
    }
    fn mute(self, matched: bool) -> bool {
        if self == Self::Keep {
            !matched
        } else {
            matched
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskRequest {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    id_channel: String,
    id_high_channel: Option<String>,
    id_domain: Domain,
    ids: Vec<String>,
    mode: MaskMode,
    opacity_channel: String,
    #[serde(default)]
    color_passes: Vec<Pass>,
    #[serde(default)]
    independent_color_channels: Vec<String>,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}
struct MaskSpec {
    channel: String,
    high: Option<String>,
    domain: Domain,
    ids: BTreeSet<u64>,
    independent: BTreeSet<String>,
    mode: MaskMode,
}
// Conventional RGB channel names can imply a corresponding alpha, but an
// arbitrary separate-pass relationship cannot be safely guessed.
fn companion_alpha(name: &[u8]) -> Option<Vec<u8>> {
    if matches!(name, b"R" | b"G" | b"B") {
        return Some(b"A".to_vec());
    }
    if name.ends_with(b".R") || name.ends_with(b".G") || name.ends_with(b".B") {
        let mut a = name[..name.len() - 1].to_vec();
        a.push(b'A');
        Some(a)
    } else {
        None
    }
}
impl MaskSpec {
    fn new(
        channel: String,
        high: Option<String>,
        domain: Domain,
        ids: &[String],
        mode: MaskMode,
        independent: Vec<String>,
    ) -> Res<Self> {
        if !(1..=4096).contains(&ids.len()) {
            return err("deep ID mask requires 1..4096 explicit native ID words");
        }
        domain.validate_route(&channel, high.as_deref())?;
        let words: BTreeSet<_> = ids.iter().map(|s| domain.parse(s)).collect::<Res<_>>()?;
        if words.len() != ids.len() {
            return err("duplicate exact ID in deep mask selection");
        }
        if independent.len() > 256 {
            return err("too many independent color-channel declarations");
        }
        let n = independent.len();
        let independent: BTreeSet<_> = independent.into_iter().collect();
        if independent.len() != n {
            return err("duplicate independent color-channel declaration");
        }
        Ok(Self {
            channel,
            high,
            domain,
            ids: words,
            independent,
            mode,
        })
    }
    fn bind(&self, ch: &[Channel], edit: &Edit, opacity: &str) -> Res<Slots> {
        let slots = self.domain.bind(ch, &self.channel, self.high.as_deref())?;
        if slots.contains(edit.z)
            || edit.back.is_some_and(|i| slots.contains(i))
            || edit.indices.iter().any(|&i| slots.contains(i))
        {
            return err("deep mask identity channel cannot be selected opacity, associated radiance or physical depth");
        }
        let mut independent_slots = BTreeSet::new();
        for name in &self.independent {
            let i = find(ch, name)?;
            let alpha = companion_alpha(&ch[i].name).ok_or(
                "independent_color_channels must name a conventional unedited RGB component",
            )?;
            if slots.contains(i)
                || i == edit.z
                || edit.back == Some(i)
                || edit.indices.contains(&i)
                || alpha == opacity.as_bytes()
            {
                return err("independent color declaration conflicts with selected identity, depth, associated RGB or corresponding opacity");
            }
            independent_slots.insert(i);
        }
        for (i, c) in ch.iter().enumerate() {
            if slots.contains(i) || edit.indices.contains(&i) {
                continue;
            }
            let Some(alpha) = companion_alpha(&c.name) else {
                continue;
            };
            if alpha == opacity.as_bytes() {
                return err("existing corresponding associated RGB cannot be left unmuted");
            }
            // A conventional sibling name is not enough if the caller has
            // explicitly declared that very channel to contain opaque ID bits
            // or designated it an edited associated RGB component. It cannot
            // simultaneously prove that the remaining RGB is an independent
            // optical pass with its own unaffected alpha.
            let own_alpha = ch.iter().enumerate().any(|(j, c)| {
                c.name == alpha
                    && matches!(c.kind, 1 | 2)
                    && !slots.contains(j)
                    && j != edit.z
                    && edit.back != Some(j)
                    && !edit.indices.contains(&j)
            });
            if !own_alpha && !independent_slots.contains(&i) {
                return err("undeclared RGB pass may share selected opacity; declare the complete associated triple or explicit independent_color_channels");
            }
        }
        Ok(slots)
    }
    fn words(&self) -> Vec<String> {
        self.ids.iter().map(|&v| self.domain.format(v)).collect()
    }
}
struct Edit {
    alpha: usize,
    z: usize,
    back: Option<usize>,
    indices: Vec<usize>,
    output: Vec<Channel>,
    promoted: Vec<String>,
    stride: usize,
}
fn find(ch: &[Channel], name: &str) -> Res<usize> {
    ch.iter()
        .position(|c| c.name == name.as_bytes())
        .ok_or_else(|| format!("missing selected deep density channel {name}").into())
}
fn float_channel(ch: &[Channel], i: usize) -> Res<()> {
    if ch[i].kind == 1 || ch[i].kind == 2 {
        Ok(())
    } else {
        err("deep density opacity, associated RGB and depth must be HALF or FLOAT")
    }
}
fn edit_spec(r: &Request, reader: &RawReader, native_mask: bool) -> Res<Edit> {
    let ch = &reader.output_channels;
    let alpha = find(ch, &r.opacity_channel)?;
    let exists = |name: &[u8]| ch.iter().any(|c| c.name==name);
    if super::super::super::scalar_opacity_has_components(r.opacity_channel.as_bytes(),exists)
        || r.color_passes.iter().any(|p|[&p.r,&p.g,&p.b].into_iter().any(|n|
            super::super::super::has_component_alpha(n.as_bytes(),exists)))
        || reader.attrs.contains_key(b"kimoDeepChromatic".as_slice())
    {
        return err("scalar deep density/ID muting cannot update component-alpha optical passes");
    }
    let z = find(ch, "Z")?;
    let back = ch.iter().position(|c| c.name == b"ZBack");
    for i in [Some(alpha), Some(z), back].into_iter().flatten() {
        float_channel(ch, i)?;
    }
    if alpha == z || back == Some(alpha) {
        return err("selected opacity cannot be the physical depth channel");
    }
    if r.role == Role::Beauty {
        if !(1..=8).contains(&r.color_passes.len()) {
            return err("beauty density remap requires 1..8 declared associated RGB triples");
        }
        if native_mask {
            // Strict new-profile color declaration checks; legacy global
            // density remap retains its existing caller-facing semantics.
            super::super::super::transform::verify_contribution_linear(
                &reader.source.lay,
                reader.source.aces_container,
            )?;
        } else if let Some((_, tag)) = reader.source.lay.meta.get(b"colorInteropID".as_slice()) {
            if !tag.starts_with(b"lin_") || !tag.ends_with(b"_scene") {
                return err("beauty density remap requires declared scene-linear color, not a data/display/nonlinear Color Interop ID");
            }
        }
    } else {
        if !r.color_passes.is_empty() {
            return err("holdout density remap accepts no associated RGB pass");
        }
        // Refuse leaving obvious corresponding RGB unassociated with a
        // modified alpha. Extract an A/Z-only matte first, or use beauty
        // with every corresponding associated RGB triple explicitly named.
        let prefix = if r.opacity_channel == "A" {
            Some("")
        } else {
            r.opacity_channel
                .strip_suffix(".A")
                .map(|s| &r.opacity_channel[..s.len() + 1])
        };
        if let Some(prefix) = prefix {
            if ["R", "G", "B"].iter().any(|c| {
                ch.iter()
                    .any(|p| p.name == format!("{prefix}{c}").as_bytes())
            }) {
                return err("holdout density has corresponding RGB channels; extract the matte or declare associated beauty passes");
            }
        }
    }
    let mut indices = vec![alpha];
    let mut distinct = BTreeSet::new();
    distinct.insert(alpha);
    for pass in &r.color_passes {
        for name in [&pass.r, &pass.g, &pass.b] {
            let i = find(ch, name)?;
            float_channel(ch, i)?;
            if i == z || back == Some(i) || !distinct.insert(i) {
                return err(
                    "associated deep density channels must be distinct and not be physical depth",
                );
            }
            indices.push(i);
        }
    }
    if native_mask && r.role == Role::Beauty {
        // A named corresponding RGB pass cannot silently be left associated
        // with the muted alpha. Other arbitrary passes cannot be inferred;
        // callers must explicitly declare every pass sharing this opacity.
        let prefix = if r.opacity_channel == "A" {
            Some("")
        } else {
            r.opacity_channel
                .strip_suffix(".A")
                .map(|s| &r.opacity_channel[..s.len() + 1])
        };
        if let Some(prefix) = prefix {
            for c in ["R", "G", "B"] {
                if let Some(j) = ch
                    .iter()
                    .position(|v| v.name == format!("{prefix}{c}").as_bytes())
                {
                    if !distinct.contains(&j) {
                        return err("deep ID mask must declare all existing corresponding associated RGB channels before muting opacity");
                    }
                }
            }
        }
    }
    let mut output = ch.clone();
    let mut promoted = Vec::new();
    if r.density_scale != 1. && !native_mask {
        for &i in &indices {
            if output[i].kind == 1 {
                promoted.push(String::from_utf8_lossy(&output[i].name).into_owned());
                output[i].kind = 2;
                output[i].size = 4;
            }
        }
    }
    let stride = output.iter().map(|c| c.size).sum();
    Ok(Edit {
        alpha,
        z,
        back,
        indices,
        output,
        promoted,
        stride,
    })
}
fn read_float(row: &RawRow, channels: &[Channel], i: usize, j: usize) -> Res<f64> {
    let c = &channels[i];
    let b = &row.planes[i][j * c.size..(j + 1) * c.size];
    let v = match c.kind {
        1 => f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32(),
        2 => f32::from_le_bytes(b.try_into()?),
        _ => return err("deep density selected a non-floating channel"),
    };
    if v.is_finite() {
        Ok(f64::from(v))
    } else {
        err("nonfinite selected deep density sample")
    }
}
fn remap(a: f64, d: f64) -> (f64, f64) {
    // Analytic continuation from homogeneous Beer-Lambert absorption.
    // Pure emission has zero extinction but scales emissivity with density.
    if d == 0. {
        return (0., 0.);
    }
    if a == 0. {
        return (0., d);
    }
    if a == 1. {
        return (1., 1.);
    }
    let b = -((-a).ln_1p() * d).exp_m1();
    (b, b / a)
}
#[derive(Default)]
struct Stats {
    volumes: usize,
    points: usize,
    affected: usize,
    matched: usize,
}
fn edit_row(
    mut row: RawRow,
    ch: &[Channel],
    edit: &Edit,
    r: &Request,
    stats: &mut Stats,
) -> Res<RawRow> {
    let identity = r.density_scale == 1.;
    let n = row.n();
    let mut planes: Vec<Vec<u8>> = if identity {
        Vec::new()
    } else {
        edit.indices
            .iter()
            .map(|_| Vec::with_capacity(n * 4))
            .collect()
    };
    for j in 0..n {
        if j % 4096 == 0 {
            crate::guard::check();
        }
        let z = read_float(&row, ch, edit.z, j)?;
        let back = edit
            .back
            .map(|i| read_float(&row, ch, i, j))
            .transpose()?
            .unwrap_or(z);
        if z < 0. || back < 0. {
            return err("negative selected deep density depth");
        }
        let a = read_float(&row, ch, edit.alpha, j)?;
        if !(0. ..=1.).contains(&a) {
            return err("deep density opacity outside [0,1]");
        }
        let volume = back > z;
        if volume {
            stats.volumes += 1;
        } else {
            stats.points += 1;
        }
        let apply = !identity && (volume || r.scope == Scope::AllSamples);
        if apply {
            stats.affected += 1;
        }
        let (new_a, scale) = if apply {
            remap(a, r.density_scale)
        } else {
            (a, 1.)
        };
        for (k, &i) in edit.indices.iter().enumerate() {
            let v = if i == edit.alpha {
                new_a
            } else {
                read_float(&row, ch, i, j)? * scale
            };
            // No replacement of nonfinite values, clipping or display mapping.
            let out = v as f32;
            if !out.is_finite() {
                return err("deep density radiance exceeds finite float32 range");
            }
            if !identity {
                planes[k].extend_from_slice(&out.to_le_bytes());
            }
        }
    }
    if !identity {
        for (&i, plane) in edit.indices.iter().zip(planes) {
            row.planes[i] = plane;
        }
    }
    Ok(row)
}
fn mask_row(
    mut row: RawRow,
    ch: &[Channel],
    edit: &Edit,
    spec: &MaskSpec,
    slots: Slots,
    stats: &mut Stats,
    work: &mut usize,
) -> Res<RawRow> {
    slots.validate_row(&row)?;
    for j in 0..row.n() {
        if j % 4096 == 0 {
            crate::guard::check();
        }
        // Read UINT/FLOAT identity as an opaque original 32-bit word; do
        // not numerically interpret a NaN payload or either signed zero.
        let id = slots.read(&row, j)?;
        let matched = spec.ids.contains(&id);
        let mute = spec.mode.mute(matched);
        *work = work
            .checked_sub(
                3 + usize::from(spec.high.is_some())
                    + edit.indices.len()
                    + if mute { edit.indices.len() } else { 0 },
            )
            .ok_or("deep ID mask selection/validation work limit exceeded")?;
        let z = read_float(&row, ch, edit.z, j)?;
        let back = edit
            .back
            .map(|i| read_float(&row, ch, i, j))
            .transpose()?
            .unwrap_or(z);
        if z < 0. || back < 0. {
            return err("negative selected deep mask depth");
        }
        let a = read_float(&row, ch, edit.alpha, j)?;
        if !(0. ..=1.).contains(&a) {
            return err("deep mask opacity outside [0,1]");
        }
        // Even if this sample will be muted, validate every associated
        // selected RGB word. Zero-alpha additive radiance is legal; NaN or
        // infinity is not. Unselected utility words are never coerced.
        for &i in &edit.indices[1..] {
            let _ = read_float(&row, ch, i, j)?;
        }
        if back > z {
            stats.volumes += 1;
        } else {
            stats.points += 1;
        }
        if matched {
            stats.matched += 1;
        }
        if mute {
            stats.affected += 1;
            for &i in &edit.indices {
                let size = ch[i].size;
                // +0 is exactly representable in both FLOAT and HALF. Fill
                // only this original sample's selected bytes, never promote
                // a channel or round any unmuted native word.
                row.planes[i][j * size..(j + 1) * size].fill(0);
            }
        }
    }
    Ok(row)
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep density remap requires .exr paths")
    }
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep density: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    process(serde_json::from_value(a.clone())?, None)
}
pub fn mask_ids(a: &Value) -> Result<Value, String> {
    mask_inner(a).map_err(|e| format!("deep ID mask: {e}"))
}
fn mask_inner(a: &Value) -> Res<Value> {
    let r: MaskRequest = serde_json::from_value(a.clone())?;
    let spec = MaskSpec::new(
        r.id_channel,
        r.id_high_channel,
        r.id_domain,
        &r.ids,
        r.mode,
        r.independent_color_channels,
    )?;
    let base = Request {
        source_path: r.source_path,
        source_part_index: r.source_part_index,
        path: r.path,
        opacity_channel: r.opacity_channel,
        color_passes: r.color_passes,
        role: r.role,
        scope: Scope::AllSamples,
        density_scale: 0.,
        metadata_keys: r.metadata_keys,
        tile_size: r.tile_size,
        compression: r.compression,
    };
    process(base, Some(spec))
}
fn process(r: Request, mask: Option<MaskSpec>) -> Res<Value> {
    path_ok(&r.source_path)?;
    path_ok(&r.path)?;
    if Some(r.source_path.canonicalize()?) == r.path.canonicalize().ok() {
        return err("cannot overwrite deep density source");
    }
    if !r.density_scale.is_finite() || !(0. ..=64.).contains(&r.density_scale) {
        return err("density_scale must be finite within [0,64]");
    }
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = 8u64 << 20;
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient deep density memory")?;
    if available == 0 {
        return err("insufficient deep density memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let source = Reader::open_impl(
        &r.source_path,
        r.source_part_index,
        false,
        None,
        limits.max_pixels,
        total,
        cap,
        band,
        bytes,
        true,
    )?;
    let mut reader = RawReader::new(source, None)?;
    let edit = edit_spec(&r, &reader, mask.is_some())?;
    let mask_slot = mask
        .as_ref()
        .map(|s| s.bind(&reader.output_channels, &edit, &r.opacity_channel))
        .transpose()?;
    if reader
        .source
        .declared_samples()
        .checked_mul(edit.stride as u64)
        .is_none_or(|n| n > (16u64 << 30))
    {
        return err("promoted deep density output exceeds decoded-byte limit");
    }
    let mut attrs = metadata(&reader, true, &r.metadata_keys)?;
    if let Some(spec) = &mask {
        let mut manifest = json!({"model":"kimo-native-ID-optical-mute-v1","source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,"id_channel":spec.channel,"id_domain":spec.domain.label(),"ids":spec.words(),"mode":spec.mode.label(),"independent_color_channels":spec.independent,"opacity_channel":r.opacity_channel,"role":if r.role==Role::Beauty{"beauty"}else{"holdout"},"color_passes":r.color_passes.iter().map(|p|json!({"r":p.r,"g":p.g,"b":p.b})).collect::<Vec<_>>()});
        if let Some(high) = &spec.high {
            manifest["id_high_channel"] = json!(high);
        }
        if attrs
            .insert(
                b"kimoDeepIdMask".to_vec(),
                (b"string".to_vec(), serde_json::to_vec(&manifest)?),
            )
            .is_some()
        {
            return err("custom metadata conflicts with generated deep ID mask manifest");
        }
    }
    let layout = reader.source.lay.clone();
    let dst = r.path.to_str().ok_or("invalid deep density output path")?;
    let mut stats = Stats::default();
    let mut emitted = 0usize;
    let mut work = 256_000_000usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = RawWriter::create(
                stage,
                &layout,
                &edit.output,
                attrs,
                r.tile_size,
                band,
                bytes,
                r.compression,
            )?;
            for y in 0..layout.h {
                crate::guard::check();
                let plan = reader.source.retained_chunks_bytes() as u64
                    + reader.plan(y)
                    + writer.retained();
                if plan > available {
                    return err("deep density input/output strips exceed memory budget");
                }
                let row = reader.row(y)?;
                let scratch = if r.density_scale == 1. || mask.is_some() {
                    0
                } else {
                    (1u64 << 20) + row.n() as u64 * edit.indices.len() as u64 * 8
                };
                if plan.checked_add(scratch).is_none_or(|n| n > available) {
                    return err("deep density transformed row exceeds memory budget");
                }
                crate::resource_limits::reserve(usize::try_from(scratch)?)?;
                let row = if let Some(spec) = &mask {
                    mask_row(
                        row,
                        &reader.output_channels,
                        &edit,
                        spec,
                        mask_slot.ok_or("missing bound mask ID")?,
                        &mut stats,
                        &mut work,
                    )?
                } else {
                    edit_row(row, &reader.output_channels, &edit, &r, &mut stats)?
                };
                emitted = emitted
                    .checked_add(row.n())
                    .ok_or("deep density sample overflow")?;
                if emitted > total {
                    return err("deep density output exceeds sample limit");
                }
                writer.row(row)?;
            }
            if reader.source.samples as u64 != reader.source.declared_samples()
                || reader.source.samples != emitted
            {
                return err("deep density did not retain every original sample");
            }
            reader.source.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let selected: Vec<_> = edit
        .indices
        .iter()
        .map(|&i| String::from_utf8_lossy(&edit.output[i].name).into_owned())
        .collect();
    if let Some(spec) = mask {
        let mut report = json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,"compression":r.compression.label(),"source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,
            "source_samples":reader.source.samples,"output_deep_samples":emitted,"volume_samples":stats.volumes,"point_samples":stats.points,"matched_ID_samples":stats.matched,"muted_samples":stats.affected,"unmuted_samples":emitted-stats.affected,
            "id_channel":spec.channel,"id_domain":spec.domain.label(),"ids":spec.words(),"mode":spec.mode.label(),"independent_color_channels":spec.independent,"opacity_channel":r.opacity_channel,"role":if r.role==Role::Beauty{"beauty"}else{"holdout"},"edited_pass_channels":selected,
            "source_channel_count":reader.output_channels.len(),"native_unedited_channels":reader.output_channels.len()-edit.indices.len(),"sample_order_preserved":true,"native_depth_ID_and_auxiliary_bits_preserved":true,"all_original_channel_types_preserved":true,"all_unmuted_native_bits_preserved":true,"muted_optical_channels_native_positive_zero":true,"unselected_derived_aovs_not_recomputed":true,
            "data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,"charged_work_units":256_000_000usize-work,"model":"exact_native_ID_selective_optical_mute_preserving_original_sample_topology"});
        if let Some(high) = &spec.high {
            report["id_high_channel"] = json!(high);
        }
        return Ok(report);
    }
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,"compression":r.compression.label(),
        "source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,
        "source_samples":reader.source.samples,"output_deep_samples":emitted,"volume_samples":stats.volumes,"point_samples":stats.points,
        "density_remapped_samples":stats.affected,"density_scale":r.density_scale,"opacity_channel":r.opacity_channel,
        "role":if r.role==Role::Beauty{"beauty"}else{"holdout"},"scope":if r.scope==Scope::VolumesOnly{"volumes_only"}else{"all_samples"},
        "edited_pass_channels":selected,"promoted_half_channels":edit.promoted,"identity":r.density_scale==1.,
        "source_channel_count":reader.output_channels.len(),"native_unedited_channels":reader.output_channels.len()-edit.indices.len(),
        "sample_order_preserved":true,"native_depth_and_auxiliary_bits_preserved":true,
        "data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,
        "physical_model":"homogeneous_optical_density_associated_radiance"}),
    )
}
