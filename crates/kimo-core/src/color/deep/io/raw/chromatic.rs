//! Standard component-alpha deep flatten, in the original RGB basis.
//! Independent associated optical sweeps for (R,AR), (G,AG), (B,AB) and
//! the separate general-purpose A. Never collapse spectral extinction to A.
use super::super::super::{math, transform, PER_PIXEL};
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::*;

pub(super) const TAG: &[u8] = b"kimoDeepChromatic";
pub(super) const PROFILE: &[u8] = b"component_associated_scene_linear_v1";
const MAX_WORK: usize = 512_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    /// None selects the standard base layer. A name selects exactly one
    /// nested layer with ALL seven channels; no parent-alpha fallback.
    layer: Option<String>,
    association: String,
}
const CHANNELS: [&str; 7] = ["R", "G", "B", "AR", "AG", "AB", "A"];
pub(super) const OUTPUT: [&str; 7] = ["A", "AB", "AG", "AR", "B", "G", "R"];
pub(super) struct Optical {
    slots: [usize; 7],
    z: usize,
    back: Option<usize>,
}
impl Optical {
    fn names(layer: Option<&str>) -> Res<Vec<String>> {
        if layer.is_some_and(|s| {
            s.is_empty()
                || s.len() > 251
                || s.split('.').any(|p| {
                    p.is_empty()
                        || !p
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                })
        }) {
            return err("chromatic layer requires a nonempty dotted named layer with printable identifier components");
        }
        Ok(CHANNELS
            .iter()
            .map(|n| match layer {
                None => n.to_string(),
                Some(p) => format!("{p}.{n}"),
            })
            .collect())
    }
    fn bind(ch: &[Channel], names: &[String]) -> Res<Self> {
        let slot = |name: &str| -> Res<usize> {
            let i = ch
                .iter()
                .position(|c| c.name == name.as_bytes())
                .ok_or_else(|| format!("missing explicit deep chromatic channel {name}"))?;
            if !matches!(ch[i].kind, 1 | 2) {
                return err("deep chromatic RGB, component/general alpha and depth must be native HALF or FLOAT");
            }
            Ok(i)
        };
        let mut slots = [0; 7];
        for (i, n) in names.iter().enumerate() {
            slots[i] = slot(n)?;
        }
        Ok(Self {
            slots,
            z: slot("Z")?,
            back: ch
                .iter()
                .any(|c| c.name == b"ZBack")
                .then(|| slot("ZBack"))
                .transpose()?,
        })
    }
    pub(super) fn value(ch: &[Channel], row: &RawRow, slot: usize, j: usize) -> Res<f32> {
        let c = &ch[slot];
        let off = j
            .checked_mul(c.size)
            .ok_or("deep chromatic sample offset overflow")?;
        let b = row.planes[slot]
            .get(off..)
            .and_then(|p| p.get(..c.size))
            .ok_or("invalid deep chromatic row plane")?;
        let v = match c.kind {
            1 => f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32(),
            2 => f32::from_le_bytes(b.try_into()?),
            _ => return err("invalid native deep chromatic sample type"),
        };
        if !v.is_finite() {
            return err("nonfinite selected chromatic optical sample");
        }
        Ok(v)
    }
    fn pixel(
        &self,
        ch: &[Channel],
        row: &RawRow,
        lo: usize,
        hi: usize,
        work: &mut usize,
        samples: &mut Vec<Sample>,
    ) -> Res<[f32; 7]> {
        let n = hi
            .checked_sub(lo)
            .ok_or("invalid deep chromatic sample offsets")?;
        if n > PER_PIXEL {
            return err("deep chromatic pixel exceeds 4096 samples");
        }
        // Four optical sweeps. Charge explicit visits + conservative sort
        // cost even for point-only pixels; the inherited sweep additionally
        // charges active overlapping volumes per segment.
        let log = if n > 1 {
            usize::BITS as usize - (2 * n - 1).leading_zeros() as usize
        } else {
            0
        };
        let cost = 4usize
            .checked_mul(1 + n * (2 + log))
            .ok_or("deep chromatic work overflow")?;
        *work = work
            .checked_sub(cost)
            .ok_or("deep chromatic combined optical work limit exceeded")?;
        let mut out = [0.; 7]; // A,AB,AG,AR,B,G,R
        for component in 0..4 {
            samples.clear();
            let alpha_slot = self.slots[if component == 3 { 6 } else { 3 + component }];
            for j in lo..hi {
                if j % 1024 == 0 {
                    crate::guard::check();
                }
                let z = Self::value(ch, row, self.z, j)?;
                let back = self
                    .back
                    .map(|s| Self::value(ch, row, s, j))
                    .transpose()?
                    .unwrap_or(z);
                if z < 0. || back < z {
                    return err("deep chromatic requires nonnegative front depth and ZBack >= Z");
                }
                let a = Self::value(ch, row, alpha_slot, j)?;
                if !(0. ..=1.).contains(&a) {
                    return err("deep component/general opacity outside [0,1]");
                }
                let color = if component == 3 {
                    0.
                } else {
                    Self::value(ch, row, self.slots[component], j)?
                };
                samples.push(Sample {
                    rgba: [color, 0., 0., a],
                    z,
                    back,
                });
            }
            let mut flat = math::Flat::default();
            math::sweep_stack(&[(samples.as_slice(), false)], work, |_, _, bin| {
                flat.add(&bin);
                Ok(())
            })?;
            let value = flat.finish()?;
            if component == 3 {
                out[0] = value[3];
            } else {
                out[6 - component] = value[0];
                out[3 - component] = value[3];
            }
        }
        Ok(out)
    }
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep chromatic flatten: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    if r.association != "component_associated_scene_linear" {
        return err("explicit component_associated_scene_linear input association is required");
    }
    for p in [&r.source_path, &r.path] {
        if !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exr")) {
            return err("deep chromatic requires .exr paths");
        }
    }
    if Some(r.source_path.canonicalize()?) == r.path.canonicalize().ok() {
        return err("cannot overwrite deep chromatic source");
    }
    let color_names = Optical::names(r.layer.as_deref())?;
    let mut selection = color_names.clone();
    selection.push("Z".into());
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = 8u64 << 20;
    let available = memory
        .checked_sub(fixed)
        .filter(|n| *n > 0)
        .ok_or("insufficient deep chromatic memory")?;
    crate::resource_limits::reserve(fixed as usize)?;
    let row_cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let source = Reader::open_impl(
        &r.source_path,
        r.source_part_index,
        false,
        None,
        limits.max_pixels,
        total,
        row_cap,
        band,
        bytes,
        true,
    )?;
    let (input, attrs) = source
        .raw_info
        .as_ref()
        .ok_or("missing deep chromatic source channel header")?;
    if input.iter().any(|c| c.name == b"ZBack") {
        selection.push("ZBack".into());
    }
    if attrs
        .get(b"kimoAlphaMode".as_slice())
        .is_some_and(|(ty, v)| ty != b"string" || v != b"component_associated")
        || attrs
            .get(TAG)
            .is_some_and(|(ty, v)| ty != b"string" || v != PROFILE)
    {
        return err("source explicit Kimo alpha/profile declaration conflicts with component-associated optics");
    }
    transform::verify_contribution_linear(&source.lay, source.aces_container)?;
    let mut reader = RawReader::new(source, Some(&selection))?;
    let optical = Optical::bind(&reader.output_channels, &color_names)?;
    if reader.source.declared_bytes() > 16u64 << 30 {
        return err("deep chromatic source decoded bytes exceed 16 GiB");
    }
    let layout = reader.source.lay.clone();
    let dst = r
        .path
        .to_str()
        .ok_or("invalid chromatic destination path")?;
    let mut attrs = layout.meta.clone();
    attrs.insert(TAG.to_vec(), (b"string".to_vec(), PROFILE.to_vec()));
    // Explicitly distinguish from the ordinary scalar associated marker.
    // A consumer that knows only straight/associated RGBA must refuse.
    attrs.insert(
        b"kimoAlphaMode".to_vec(),
        (b"string".to_vec(), b"component_associated".to_vec()),
    );
    let fields: Vec<_> = OUTPUT
        .iter()
        .map(|n| FlatAovChannel {
            name: n.to_string(),
            p_linear: n.starts_with("A"),
        })
        .collect();
    let mut work = MAX_WORK;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = FlatAovWriter::create(stage, &layout, &fields, attrs)?;
            let scratch = (1u64 << 20) + layout.w as u64 * 7 * 8 + (PER_PIXEL as u64) * 256;
            let mut samples = Vec::new();
            for y in 0..layout.h {
                crate::guard::check();
                let plan = reader.source.retained_chunks_bytes() as u64
                    + reader.plan(y)
                    + writer.retained()
                    + scratch;
                if plan > available {
                    return err("deep chromatic input/output strips and optical scratch exceed memory budget");
                }
                crate::resource_limits::reserve(scratch as usize)?;
                let row = reader.row(y)?;
                let mut from = 0;
                let mut planes: Vec<Vec<f32>> =
                    (0..7).map(|_| Vec::with_capacity(layout.w)).collect();
                for (x, &to) in row.ends.iter().enumerate() {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    let result = optical.pixel(
                        &reader.output_channels,
                        &row,
                        from,
                        to,
                        &mut work,
                        &mut samples,
                    )?;
                    for (p, v) in planes.iter_mut().zip(result) {
                        p.push(v);
                    }
                    from = to;
                }
                writer.row(&planes)?;
            }
            if reader.source.samples as u64 != reader.source.declared_samples() {
                return err("deep chromatic flatten did not consume every original sample");
            }
            reader.source.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    Ok(
        json!({"path":dst,"format":"scanlineimage","channel_type":"FLOAT","channels":OUTPUT,
        "source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,"source_layer":r.layer,
        "source_channels":color_names,"source_samples":reader.source.samples,"ignored_channels":reader.input_channels.len()-reader.output_channels.len(),
        "data_window":layout.data,"display_window":layout.display,"color_transform_applied":false,
        "alpha_mode":"component_associated","scalar_A_policy":"independent_general_opacity_not_an_RGB_compositing_matte",
        "associated_pairs":[["R","AR"],["G","AG"],["B","AB"]],"standard_scalar_rgba_over_compatible":false,
        "profile":"component_associated_scene_linear_v1","charged_work_units":MAX_WORK-work}),
    )
}
