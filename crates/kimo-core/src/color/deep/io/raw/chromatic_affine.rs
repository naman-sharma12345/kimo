//! An RGB basis change is a conjugation of chromatic transport, not a
//! color transform of the three independent source opacities.
use super::super::super::chromatic_over::{
    open_regular, regular_handle_metadata, regular_path_metadata,
};
use super::*;
use crate::color::managed::{self, Mat};

pub(super) const MODEL: &str = "reviewed_chromatic_deep_affine_transport_v1";
pub(super) const SCHEMA: &str = "kimo.verified-chromatic-affine-transport.1";
const AFFINE_TAG: &[u8] = b"kimoDeepAffineTransport";
const SOURCE_TAG: &[u8] = b"kimoAffineSourceGamut";
const TARGET_TAG: &[u8] = b"kimoAffineTargetGamut";
const ADAPT_TAG: &[u8] = b"kimoAffineAdaptation";
const ADAPT: &str = "bradford";
const N: usize = 16;
pub(super) struct Basis {
    pub from: usize,
    pub to: usize,
    m: Mat,
    n: Mat,
}
impl Basis {
    pub(super) fn new(from: usize, to: usize, adapt: &str) -> Res<Self> {
        if from > 4 || to > 4 || adapt != ADAPT {
            return err("chromatic affine transport requires known scene-linear gamut IDs 0..4 and explicit Bradford adaptation");
        }
        let m = managed::conversion(from, to);
        let n = managed::conversion(to, from);
        if m.iter()
            .chain(n.iter())
            .flatten()
            .any(|x| !x.is_finite() || x.abs() > 8.)
        {
            return err("unsupported ill-conditioned affine color basis");
        }
        for i in 0..3 {
            for j in 0..3 {
                let v = (0..3).map(|k| m[i][k] * n[k][j]).sum::<f64>();
                if (v - f64::from(u8::from(i == j))).abs() > 2e-14 {
                    return err("affine color basis inverse failed numerical closure");
                }
            }
        }
        Ok(Self { from, to, m, n })
    }
    pub(super) fn provenance(&self) -> Value {
        json!({"source_gamut":self.from,"target_gamut":self.to,"adaptation":ADAPT,
            "source_to_target_matrix_f64":self.m,"target_to_source_matrix_f64":self.n,
            "scope":"one declared native optical basis; target coordinate conjugation, not spectral estimation or nonlinear color processing"})
    }
    fn nominal(g: usize) -> Vec<u8> {
        let (p, w) = managed::chroma(g);
        p.into_iter()
            .flatten()
            .chain(w)
            .flat_map(|v| (v as f32).to_le_bytes())
            .collect()
    }
    fn known(&self, l: &Layout, g: usize) -> Res<()> {
        if fixed(&l.meta, b"chromaticities", b"chromaticities", 32)? != Self::nominal(g)
            || l.meta
                .get(b"colorInteropID".as_slice())
                .is_none_or(|(t, v)| t != b"string" || v != COLOR_IDS[g])
        {
            return err("affine optical basis requires exact nominal physical scene-linear chromaticities and Color Interop ID");
        }
        if let Some((_, v)) = l.meta.get(b"adoptedNeutral".as_slice()) {
            let (_, w) = managed::chroma(g);
            if *v
                != w.into_iter()
                    .flat_map(|x| (x as f32).to_le_bytes())
                    .collect::<Vec<_>>()
            {
                return err(
                    "affine optical adopted neutral differs from exact nominal working white",
                );
            }
        }
        Ok(())
    }
    pub(super) fn source(&self, r: &RawReader) -> Res<()> {
        self.known(&r.source.lay, self.from)?;
        if !r.source.explicit_chromaticities
            || [
                b"kimoDeepChromatic".as_slice(),
                b"kimoAlphaMode",
                b"kimoPlateFrame",
                b"kimoPlateRateNum",
                b"kimoPlateRateDen",
                b"framesPerSecond",
            ]
            .iter()
            .any(|k| !r.attrs.contains_key(*k))
        {
            return err("affine transport requires physically declared original scene-linear basis, association and exact original frame clock");
        }
        if r.attrs.contains_key(b"multiView".as_slice())
            || r.attrs
                .get(b"deepImageState".as_slice())
                .is_some_and(|(t, v)| t != b"deepImageState" || v.len() != 1 || v[0] > 3)
        {
            return err("unsupported affine original multiview or deep image state");
        }
        Ok(())
    }
    pub(super) fn layout(&self, src: &Layout) -> Res<Layout> {
        self.known(src, self.from)?;
        if self.from == self.to {
            return Ok(src.clone());
        }
        let mut dst = src.clone();
        dst.meta.insert(
            b"chromaticities".to_vec(),
            (b"chromaticities".to_vec(), Self::nominal(self.to)),
        );
        dst.meta.insert(
            b"colorInteropID".to_vec(),
            (b"string".to_vec(), COLOR_IDS[self.to].to_vec()),
        );
        // Config-specific source aliases must not masquerade as the target.
        dst.meta.remove(b"ocioColorSpace".as_slice());
        dst.meta.remove(b"oiio:ColorSpace".as_slice());
        if dst.meta.contains_key(b"adoptedNeutral".as_slice()) {
            let (_, w) = managed::chroma(self.to);
            dst.meta.insert(
                b"adoptedNeutral".to_vec(),
                (
                    b"v2f".to_vec(),
                    w.into_iter()
                        .flat_map(|x| (x as f32).to_le_bytes())
                        .collect(),
                ),
            );
        }
        Ok(dst)
    }
    pub(super) fn tags(&self, a: &mut Attrs) {
        for (key, value) in [
            (AFFINE_TAG, MODEL.as_bytes()),
            (ADAPT_TAG, ADAPT.as_bytes()),
        ] {
            a.insert(key.to_vec(), (b"string".to_vec(), value.to_vec()));
        }
        for (key, v) in [(SOURCE_TAG, self.from), (TARGET_TAG, self.to)] {
            a.insert(
                key.to_vec(),
                (b"int".to_vec(), (v as i32).to_le_bytes().to_vec()),
            );
        }
    }
    // Conjugate the already-derived source diagonal residual. Equal source
    // channels are an exact scalar operator in every basis; do not let a
    // numerical M*N residual introduce false cross-channel absorption.
    fn operator(&self, t: [f64; 3], work: &mut usize) -> Res<[[Sum; 3]; 3]> {
        let mut p = [[Sum::default(); 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                if self.from == self.to || (t[0] == t[1] && t[1] == t[2]) {
                    if i == j {
                        p[i][j].weighted(1., t[i], work)?;
                    }
                } else {
                    // Algebraically P=TR*I + M diag(0,TG-TR,TB-TR) N.
                    // Using an exact identity baseline prevents cancellation
                    // of equal-transmission components into false crosstalk.
                    if i == j {
                        p[i][j].weighted(1., t[0], work)?;
                    }
                    for k in 1..3 {
                        let mut tn = Sum::default();
                        tn.weighted(self.n[k][j], t[k], work)?;
                        tn.weighted(-self.n[k][j], t[0], work)?;
                        accumulate_scaled(&mut p[i][j], &tn, self.m[i][k], work)?;
                    }
                }
            }
        }
        Ok(p)
    }
}
// The existing expansion stores terms scaled by 2^512. Multiply each
// retained term before final FLOAT rounding, carrying FMA residuals. No
// rounded source radiance or rounded source residual coefficient is used.
fn accumulate_scaled(sum: &mut Sum, src: &Sum, scale: f64, work: &mut usize) -> Res<()> {
    for &x in &src.parts[..src.n] {
        let hi = x * scale;
        if !hi.is_finite() {
            return err("affine transport expansion overflow");
        }
        sum.add(hi, work)?;
        sum.add(x.mul_add(scale, -hi), work)?;
    }
    Ok(())
}
pub(super) fn fields() -> Vec<Field> {
    let mut v = Vec::new();
    let mut add = |name: String, i: usize, linear: bool| {
        v.push(Field {
            ch: FlatAovChannel {
                name,
                p_linear: linear,
            },
            kind: Kind::Affine(i),
        })
    };
    for i in 0..3 {
        add(format!("transport.L{}", C[i]), i, false);
        for j in 0..3 {
            add(format!("transport.M{}{}", C[i], C[j]), 3 + i * 3 + j, true);
        }
    }
    for i in 0..4 {
        add(format!("source.T{}", C[i]), 12 + i, true);
    }
    v.sort_by(|a, b| a.ch.name.cmp(&b.ch.name));
    v
}
#[derive(Default, Serialize)]
pub(super) struct ErrorReport {
    pub max_stored_coefficient_quantization_bound: f64,
    pub max_stored_application_error_bound_before_output_rounding: f64,
    pub max_stored_application_error_bound_including_two_output_roundings: f64,
    pub max_direct_vs_stored_absolute_error: f64,
    pub stored_exact_identity_backing_pixels: u64,
    pub direct_exact_identity_backing_pixels: u64,
}
// Conservative half maximum adjacent-FLOAT spacing, including subnormal
// zero and the finite maximum's theoretical next value. It bounds rounding
// of a finite exact internal value to this stored word.
fn half_ulp(x: f32) -> f64 {
    let bits = x.abs().to_bits();
    if bits == 0 {
        return f64::from(f32::from_bits(1)) * 0.5;
    }
    let hi = if bits == 0x7f7f_ffff {
        f64::from(x.abs()) + (f64::from(x.abs()) - f64::from(f32::from_bits(bits - 1)))
    } else {
        f64::from(f32::from_bits(bits + 1))
    };
    (hi - f64::from(x.abs())) * 0.5
}
fn stored_apply(
    v: &[f32; N],
    b: &[f32],
    work: &mut usize,
    errors: &mut ErrorReport,
) -> Res<[f32; 4]> {
    if b.len() != 4 || b[3] != 1. || b.iter().any(|x| !x.is_finite()) {
        return err("affine finish requires finite target scene-linear RGB and exact opaque A");
    }
    let mut result = [0., 0., 0., 1.];
    if v[..3].iter().all(|x| *x == 0.)
        && (0..3).all(|i| (0..3).all(|j| v[3 + i * 3 + j] == f32::from(u8::from(i == j))))
    {
        result[..3].copy_from_slice(&b[..3]);
        errors.stored_exact_identity_backing_pixels += 1;
    } else {
        for i in 0..3 {
            let mut s = Sum::default();
            s.product(1., v[i], work)?;
            for j in 0..3 {
                s.product(f64::from(v[3 + i * 3 + j]), b[j], work)?;
            }
            result[i] = s.f32(work)?;
        }
    }
    for i in 0..3 {
        let mut bound = half_ulp(v[i]);
        for j in 0..3 {
            let h = half_ulp(v[3 + i * 3 + j]);
            errors.max_stored_coefficient_quantization_bound =
                errors.max_stored_coefficient_quantization_bound.max(h);
            bound += h * f64::from(b[j]).abs();
        }
        errors.max_stored_coefficient_quantization_bound = errors
            .max_stored_coefficient_quantization_bound
            .max(half_ulp(v[i]));
        errors.max_stored_application_error_bound_before_output_rounding = errors
            .max_stored_application_error_bound_before_output_rounding
            .max(bound);
        // Conservative: |unrounded direct| <= |rounded stored output| +
        // its rounding + coefficient bound. Bound the direct rounding with
        // relative 2^-23 (plus smallest subnormal) even across exponent ties.
        let rounded = half_ulp(result[i]);
        let direct = (f64::from(result[i]).abs() + rounded + bound) * f64::from(f32::EPSILON)
            + f64::from(f32::from_bits(1));
        errors.max_stored_application_error_bound_including_two_output_roundings = errors
            .max_stored_application_error_bound_including_two_output_roundings
            .max(bound + rounded + direct);
    }
    Ok(result)
}
pub(super) struct AffinePixel {
    pub values: [f32; N],
    pub beauty: [f32; 4],
}
pub(super) fn solve(
    records: &[Record],
    b: Option<&[f32]>,
    basis: &Basis,
    work: &mut usize,
    stats: &mut Stats,
    samples: &mut Vec<Sample>,
    weights: &mut Vec<f64>,
    errors: &mut ErrorReport,
) -> Res<AffinePixel> {
    if records.len() > PER_PIXEL {
        return err("affine combined original sample bound exceeded");
    }
    let n = records.len();
    // The overwhelmingly common unoccupied production ray is exactly the
    // identity, even with a basis change. Preserve signed backing zeros and
    // avoid building four optical sweeps or 9 coefficient expansions.
    if n == 0 {
        charge(work, 4)?;
        let mut values = [0.; N];
        for i in 0..3 {
            values[3 + i * 3 + i] = 1.;
        }
        values[12..].fill(1.);
        let mut beauty = [0., 0., 0., 1.];
        if let Some(b) = b {
            if b.len() != 4 || b[3] != 1. || b.iter().any(|x| !x.is_finite()) {
                return err(
                    "affine finish requires finite target scene-linear RGB and exact opaque A",
                );
            }
            beauty[..3].copy_from_slice(&b[..3]);
            errors.stored_exact_identity_backing_pixels += 1;
            errors.direct_exact_identity_backing_pixels += 1;
        }
        return Ok(AffinePixel { values, beauty });
    }
    charge(
        work,
        64 + n * (24 + 4 * (usize::BITS - (2 * n).leading_zeros()) as usize),
    )?;
    stats.max_combined_samples = stats.max_combined_samples.max(n);
    for r in records {
        if r.z == r.back {
            stats.points += 1;
        } else {
            stats.volumes += 1;
        }
    }
    let mut light = [Sum::default(); 3];
    let mut t = [0.; 4];
    for k in 0..4 {
        samples.clear();
        for r in records {
            samples.push(Sample {
                rgba: [0., 0., 0., r.a[k]],
                z: r.z,
                back: r.back,
            });
        }
        t[k] = math::visibility_weights_and_transmission(samples, &[], work, weights)?;
        if !t[k].is_finite() || !(0. ..=1.).contains(&t[k]) {
            return err("invalid affine source residual");
        }
        let mut absorb = Sum::default();
        absorb.weighted(1., t[k], work)?;
        for (r, &w) in records.iter().zip(weights.iter()) {
            absorb.product(w, r.a[k], work)?;
            if k < 3 {
                light[k].product(w, r.rgb[k], work)?;
            }
        }
        let e = (absorb.value() - 1.).abs();
        if e > 1e-10 {
            return err("affine source optical absorption plus residual fails conservation");
        }
        stats.max_f64_absorption_conservation_error =
            stats.max_f64_absorption_conservation_error.max(e);
    }
    let p = basis.operator([t[0], t[1], t[2]], work)?;
    let mut target = [Sum::default(); 3];
    let mut values = [0.; N];
    for i in 0..3 {
        for k in 0..3 {
            accumulate_scaled(&mut target[i], &light[k], basis.m[i][k], work)?;
        }
        values[i] = target[i].f32(work)?;
        for j in 0..3 {
            values[3 + i * 3 + j] = p[i][j].f32(work)?;
        }
    }
    for i in 0..4 {
        values[12 + i] = t[i] as f32;
    }
    for &v in &values[..12] {
        errors.max_stored_coefficient_quantization_bound = errors
            .max_stored_coefficient_quantization_bound
            .max(half_ulp(v));
    }
    let mut beauty = [0., 0., 0., 1.];
    if let Some(b) = b {
        let mut local = ErrorReport::default();
        let stored = stored_apply(&values, b, work, &mut local)?;
        errors.stored_exact_identity_backing_pixels += local.stored_exact_identity_backing_pixels;
        errors.max_stored_application_error_bound_before_output_rounding = errors
            .max_stored_application_error_bound_before_output_rounding
            .max(local.max_stored_application_error_bound_before_output_rounding);
        errors.max_stored_application_error_bound_including_two_output_roundings = errors
            .max_stored_application_error_bound_including_two_output_roundings
            .max(local.max_stored_application_error_bound_including_two_output_roundings);
        if target.iter().all(|l| l.n == 0) && t[..3] == [1., 1., 1.] {
            beauty[..3].copy_from_slice(&b[..3]);
            errors.direct_exact_identity_backing_pixels += 1;
        } else {
            for i in 0..3 {
                let mut exact = target[i];
                for j in 0..3 {
                    accumulate_scaled(&mut exact, &p[i][j], f64::from(b[j]), work)?;
                }
                beauty[i] = exact.f32(work)?;
            }
        }
        let delta = (0..3)
            .map(|i| (f64::from(beauty[i]) - f64::from(stored[i])).abs())
            .fold(0., f64::max);
        errors.max_direct_vs_stored_absolute_error =
            errors.max_direct_vs_stored_absolute_error.max(delta);
        if delta > local.max_stored_application_error_bound_including_two_output_roundings {
            return err("affine direct vs stored application exceeds conservative quantization and rounding bound");
        }
    }
    Ok(AffinePixel { values, beauty })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyJob {
    frame: i64,
    opaque_background: grade::Background,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    source_package_dir: PathBuf,
    manifest_sha256: String,
    provenance_sha256: String,
    output_dir: PathBuf,
    frames: Vec<ApplyJob>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UtilityRow {
    frame: i64,
    file: String,
    bytes: u64,
    sha256: String,
}
fn read_pinned_json(
    path: &Path,
    sha: &str,
    cap: u64,
    pins: &mut Vec<Pin>,
    remaining: &mut u64,
) -> Res<Value> {
    if !hash_ok(sha) {
        return err("invalid reviewed affine package JSON hash");
    }
    let canonical = canonical_regular(path)?;
    let before = regular_path_metadata(&canonical)?;
    if before.len() > cap || before.len() > *remaining {
        return err("reviewed affine manifest/provenance size exceeds bound");
    }
    let (stamp, h) = digest_file(&canonical, Some(before.len()))?;
    if h != sha || stamp.len() > cap || stamp.len() > *remaining {
        return err("reviewed affine manifest/provenance hash or size mismatch");
    }
    let mut f = open_regular(&canonical)?;
    let mut raw = Vec::with_capacity(usize::try_from(stamp.len())?);
    (&mut f).take(stamp.len() + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 != stamp.len()
        || sha256_hex(&raw) != sha
        || !same_stamp(&stamp, &regular_handle_metadata(&f)?)
        || canonical_regular(path)? != canonical
    {
        return err("reviewed affine package JSON changed during read");
    }
    *remaining -= stamp.len();
    pins.push(Pin {
        requested: path.to_owned(),
        canonical,
        bytes: stamp.len(),
        sha256: sha.into(),
        stamp,
    });
    Ok(serde_json::from_slice(&raw)?)
}
fn clocks(a: &mut Attrs, frame: i64, s: SequencePackageSpec) -> Res<()> {
    for (key, v) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", s.rate_num),
        (b"kimoPlateRateDen", s.rate_den),
    ] {
        a.insert(
            key.to_vec(),
            (b"int".to_vec(), i32::try_from(v)?.to_le_bytes().to_vec()),
        );
    }
    Ok(())
}
fn checked_stored(v: &[f32; N], basis: &Basis) -> Res<()> {
    if v.iter().any(|v| !v.is_finite()) || v[12..].iter().any(|v| !(0. ..=1.).contains(v)) {
        return err("invalid stored affine finite coefficients or source residual values");
    }
    if basis.from == basis.to {
        if (0..3).any(|i| (0..3).any(|j| v[3 + i * 3 + j] != if i == j { v[12 + i] } else { 0. })) {
            return err(
                "stored same-basis affine transport must equal exact diagonal source residual",
            );
        }
        return Ok(());
    }
    let t = [f64::from(v[12]), f64::from(v[13]), f64::from(v[14])];
    if t == [1.; 3]
        && (0..3).all(|i| (0..3).all(|j| v[3 + i * 3 + j] == f32::from(u8::from(i == j))))
    {
        return Ok(());
    }
    for i in 0..3 {
        for j in 0..3 {
            let expected = if basis.from == basis.to {
                if i == j {
                    t[i]
                } else {
                    0.
                }
            } else {
                (0..3)
                    .map(|k| basis.m[i][k] * t[k] * basis.n[k][j])
                    .sum::<f64>()
            };
            let word = v[3 + i * 3 + j];
            // Transport is derived from unrounded source residuals, whereas
            // source.T stores separately rounded FLOAT. Validate the full
            // coefficient against the propagated source and coefficient bounds.
            let bound = half_ulp(word)
                + (0..3)
                    .map(|k| {
                        if basis.from == basis.to {
                            if i == j && k == i {
                                half_ulp(v[12 + k])
                            } else {
                                0.
                            }
                        } else {
                            (basis.m[i][k] * basis.n[k][j]).abs() * half_ulp(v[12 + k])
                        }
                    })
                    .sum::<f64>()
                + 2e-14;
            if (f64::from(word) - expected).abs() > bound {
                return err(
                    "stored full affine transport contradicts source residual/basis conjugation",
                );
            }
        }
    }
    Ok(())
}
pub(super) fn apply(a: &Value) -> Res<Value> {
    let q: Apply = serde_json::from_value(a.clone())?;
    if !q.source_package_dir.is_absolute()
        || q.source_package_dir.to_str().is_none_or(|x| x.len() > 4096)
        || !(1..=MAX_FRAMES).contains(&q.frames.len())
    {
        return err("stored affine apply requires bounded absolute reviewed package and nonempty contiguous frame list");
    }
    let mut pins = Vec::new();
    let mut remaining = MAX_BYTES;
    let m = read_pinned_json(
        &q.source_package_dir.join("manifest.json"),
        &q.manifest_sha256,
        1 << 20,
        &mut pins,
        &mut remaining,
    )?;
    let provenance = read_pinned_json(
        &q.source_package_dir.join("provenance.json"),
        &q.provenance_sha256,
        32 << 20,
        &mut pins,
        &mut remaining,
    )?;
    if m["schema"] != SCHEMA
        || m["profile"] != "full_signed_affine_target_transport_not_picture_or_alpha"
        || m["storage"] != "float32"
        || provenance["model"] != MODEL
        || provenance["source_snapshot_and_final_rehash_verified"] != true
    {
        return err("not an explicitly reviewed native affine utility package");
    }
    let get = |k: &str| {
        m.get(k)
            .cloned()
            .ok_or_else(|| format!("missing affine manifest {k}"))
    };
    let from: usize = serde_json::from_value(get("gamut")?)?;
    let to: usize = serde_json::from_value(get("target_gamut")?)?;
    let adaptation: String = serde_json::from_value(get("adaptation")?)?;
    let basis = Basis::new(from, to, &adaptation)?;
    let declared = &provenance["basis"];
    let nominal = basis.provenance();
    if ["source_gamut", "target_gamut", "adaptation", "scope"]
        .into_iter()
        .any(|k| declared[k] != nominal[k])
    {
        return err("affine manifest/provenance basis mismatch");
    }
    for name in ["source_to_target_matrix_f64", "target_to_source_matrix_f64"] {
        let d: Mat = serde_json::from_value(declared[name].clone())?;
        let n: Mat = serde_json::from_value(nominal[name].clone())?;
        if d.iter()
            .flatten()
            .zip(n.iter().flatten())
            .any(|(x, y)| !x.is_finite() || (x - y).abs() > 2e-15)
        {
            return err("affine manifest/provenance matrix mismatch");
        }
    }
    let rate: Rate = serde_json::from_value(get("rate")?)?;
    let rows: Vec<UtilityRow> = serde_json::from_value(get("frames")?)?;
    let spec = SequencePackageSpec {
        width: serde_json::from_value(get("width")?)?,
        height: serde_json::from_value(get("height")?)?,
        first_frame: serde_json::from_value(get("first_frame")?)?,
        rate_num: rate.num,
        rate_den: rate.den,
        gamut: to,
        reference_white_nits: serde_json::from_value(get("reference_white_nits")?)?,
        frame_count: rows.len(),
    };
    spec.validate()?;
    if rows.len() != q.frames.len()
        || rows.len() > MAX_FRAMES
        || spec.width > 4096
        || spec.height > 4096
        || u64::from(spec.width) * u64::from(spec.height) * rows.len() as u64 * 2
            > MAX_PIXELS.min(crate::resource_limits::current().max_samples)
    {
        return err("stored affine apply exact extent or bounded raster visits refused");
    }
    let reports = provenance["frames"]
        .as_array()
        .filter(|r| r.len() == rows.len())
        .ok_or("affine manifest/provenance frame extent differs")?;
    let mut unique = BTreeSet::new();
    let fields = fields();
    let chans = fields.iter().map(|f| f.ch.clone()).collect::<Vec<_>>();
    let beauty_channels = ["A", "B", "G", "R"]
        .into_iter()
        .map(|n| FlatAovChannel {
            name: n.into(),
            p_linear: n == "A",
        })
        .collect::<Vec<_>>();
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient affine apply memory")?;
    let mut work = MAX_WORK;
    let mut output = OutputSequence::new(&q.output_dir, spec)?;
    let mut applied = Vec::new();
    let mut registration = None::<Layout>;
    for (i, ((row, job), report)) in rows.iter().zip(&q.frames).zip(reports).enumerate() {
        crate::guard::check();
        let frame = spec.first_frame + i as i64;
        if row.frame != frame
            || job.frame != frame
            || report["frame"] != frame
            || row.file != format!("frame_{frame:08}.exr")
            || !hash_ok(&row.sha256)
            || row.bytes < 8
            || row.bytes > remaining
            || !job.opaque_background.path.is_absolute()
            || job
                .opaque_background
                .path
                .to_str()
                .is_none_or(|p| p.len() > 4096)
            || !path_ok(&job.opaque_background.path)
            || !hash_ok(&job.opaque_background.sha256)
            || job.opaque_background.bytes < 8
        {
            return err(
                "stored affine apply requires exact reviewed frame names, clocks, bytes and SHA256",
            );
        }
        let source = q.source_package_dir.join(&row.file);
        let canonical = canonical_regular(&source)?;
        if !unique.insert(canonical.clone())
            || !unique.insert(canonical_regular(&job.opaque_background.path)?)
        {
            return err("stored affine apply requires distinct canonical original utility and background files across shot");
        }
        let path = output.frame_path(frame)?;
        let parent = path.parent().ok_or("missing private affine output stage")?;
        let original = Plate {
            source_path: canonical.clone(),
            sha256: row.sha256.clone(),
        };
        let mut bound = row.bytes;
        let snap = Snapshot::copy(&original, parent.join("affine-input.exr"), &mut bound)?;
        if bound != 0 || snap.stamp.len() != row.bytes {
            return err("reviewed affine utility byte count mismatch");
        }
        remaining -= row.bytes;
        let mut f = BufReader::new(File::open(&snap.path)?);
        let a = read_single_flat_header(&mut f, false)?;
        let (data, w, h) = geom(fixed(&a, b"dataWindow", b"box2i", 16)?, limits.max_pixels)?;
        let (display, _, _) = geom(
            fixed(&a, b"displayWindow", b"box2i", 16)?,
            limits.max_pixels,
        )?;
        let layout = registered_layout(&a, data, display, w, h)?;
        basis.known(&layout, to)?;
        if (w, h) != (spec.width as usize, spec.height as usize)
            || data != display
            || data[..2] != [0, 0]
            || registration.as_ref().is_some_and(|v| v != &layout)
        {
            return err("stored affine utility raster/color registration changed across shot");
        }
        if registration.is_none() {
            registration = Some(layout.clone());
        }
        let mut expected = layout.meta.clone();
        clocks(&mut expected, frame, spec)?;
        basis.tags(&mut expected);
        let expected_words = report["native_float_scanline_planes_f32le_sha256"]
            .as_str()
            .filter(|s| hash_ok(s))
            .ok_or("missing reviewed affine utility decoded words hash")?;
        verify_aov(&snap.path, &layout, &chans, &expected, expected_words)?;
        let offsets: Vec<u64> = (0..h)
            .map(|_| Ok(u64::from_le_bytes(bytes(&mut f)?)))
            .collect::<Res<_>>()?;
        let charge_memory = (w as u64) * (N as u64 * 4 + 16)
            + (w as u64 * h as u64) * 16
            + ((h as u64) * 8)
            + (4 << 20);
        if charge_memory > available {
            return err("stored affine apply raster/row memory bound");
        }
        crate::resource_limits::reserve(usize::try_from(FIXED + charge_memory)?)?;
        let picture = grade::background(
            &job.opaque_background,
            &layout,
            spec,
            frame,
            &parent.join("affine-background.exr"),
            available,
            &mut remaining,
            &mut pins,
        )?;
        let mut meta = layout.meta.clone();
        clocks(&mut meta, frame, spec)?;
        meta.insert(
            b"kimoAlphaMode".to_vec(),
            (b"string".to_vec(), b"straight".to_vec()),
        );
        let mut writer = FlatAovWriter::create(
            path.to_str().ok_or("invalid affine output path")?,
            &layout,
            &beauty_channels,
            meta,
        )?;
        let mut raw = vec![0u8; w * N * 4];
        let mut hash = Sha256::new();
        let mut errors = ErrorReport::default();
        for (y, offset) in offsets.into_iter().enumerate() {
            crate::guard::check();
            if f.stream_position()? != offset
                || i32::from_le_bytes(bytes(&mut f)?) != y as i32
                || u32::from_le_bytes(bytes(&mut f)?) as usize != raw.len()
            {
                return err("stored affine scanline offset/size changed");
            }
            f.read_exact(&mut raw)?;
            let mut planes = vec![vec![0.; w]; 4];
            for x in 0..w {
                if x % 256 == 0 {
                    crate::guard::check();
                }
                charge(&mut work, 64)?;
                let mut v = [0.; N];
                for (j, field) in fields.iter().enumerate() {
                    let Kind::Affine(k) = field.kind else {
                        return err("invalid stored affine field route");
                    };
                    let at = (j * w + x) * 4;
                    v[k] = f32::from_le_bytes(raw[at..at + 4].try_into()?);
                }
                checked_stored(&v, &basis)?;
                let at = (y * w + x) * 4;
                let pix = stored_apply(&v, &picture.d[at..at + 4], &mut work, &mut errors)?;
                for value in pix {
                    hash.update(&value.to_le_bytes());
                }
                for (j, val) in [pix[3], pix[2], pix[1], pix[0]].into_iter().enumerate() {
                    planes[j][x] = val;
                }
            }
            writer.row(&planes)?;
        }
        if f.read(&mut [0u8; 1])? != 0 {
            return err("stored affine utility file extent changed");
        }
        drop(f);
        drop(picture);
        writer.finish()?;
        snap.verify(&original)?;
        if canonical_regular(&source)? != canonical {
            return err("reviewed affine utility path changed");
        }
        std::fs::remove_file(&snap.path)?;
        pins.push(Pin {
            requested: source,
            canonical,
            bytes: row.bytes,
            sha256: row.sha256.clone(),
            stamp: snap.stamp,
        });
        let receipt = output.record_frame(frame, Some(&hash.finish_hex()))?;
        let mut precision = serde_json::to_value(errors)?;
        precision
            .as_object_mut()
            .unwrap()
            .remove("max_direct_vs_stored_absolute_error");
        precision
            .as_object_mut()
            .unwrap()
            .remove("direct_exact_identity_backing_pixels");
        applied.push(json!({"frame":frame,"source_utility_sha256":row.sha256,"opaque_background":job.opaque_background,"ordinary_beauty":receipt,"stored_affine_precision":precision}));
    }
    let proof = json!({"model":"reviewed_stored_chromatic_affine_apply_v1","source_manifest_sha256":q.manifest_sha256,"source_provenance_sha256":q.provenance_sha256,"basis":basis.provenance(),"source_snapshot_and_final_rehash_verified":true,"scope":"apply exact stored FLOAT target radiance and full signed matrix with one final FLOAT round; bounds concern only original internal coefficient quantization and output rounding, not unknown physical model error; no original optical rerender or scalar alpha","frames":applied});
    let receipt = output.finish_checked(proof.clone(), || {
        verify_originals(&pins).map_err(|e| e.to_string())
    })?;
    Ok(json!({"package":receipt,"proof":proof}))
}
