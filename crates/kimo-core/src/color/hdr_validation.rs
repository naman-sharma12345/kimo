//! Numerical evidence only, not calibrated display or mastering certification.
//! Reference: ITU-R BT.2100-3 Tables 4/5, Note 5f (400..2000 nit monitoring).
use super::{managed, metadata::Mastering};
use crate::effects::Frame;
use serde::Serialize;

/// Zero-black reference surround target. No black lift, surround adjustment or
/// extended-range gamma model is implied. RGB must be Rec.2020 scene linear.
#[derive(Clone, Copy, Debug)]
pub struct HlgTarget {
    peak_nits: f64,
    system_gamma: f64,
}
impl HlgTarget {
    pub fn new(peak_nits: f64) -> Result<Self, String> {
        if !peak_nits.is_finite() || !(400.0..=2000.0).contains(&peak_nits) {
            return Err("HLG reference target peak requires 400..2000 nits; extended-range/surround model unsupported".into());
        }
        Ok(Self { peak_nits, system_gamma: 1.2 + 0.42 * (peak_nits / 1000.0).log10() })
    }
    pub fn gamma(self) -> f64 {
        self.system_gamma
    }
    /// Apply OOTF to nominal scene RGB. Reject excursions rather than silently
    /// clip production headroom. Results are display-linear RGB in cd/m^2.
    pub fn ootf(self, rgb: [f64; 3]) -> Result<[f64; 3], String> {
        if rgb
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err("HLG target OOTF requires nominal finite Rec2020 scene RGB0..1".into());
        }
        if rgb == [0.0; 3] {
            return Ok(rgb);
        }
        let y = rec2020_luma(rgb);
        let gain = self.peak_nits * y.powf(self.gamma() - 1.0);
        Ok(rgb.map(|v| v * gain))
    }
    /// Nominal BT.2100 HLG code -> normalized scene component, preserving
    /// the existing transfer-7 curve. Reject encoded excursions, allowing
    /// only the rounded inverse-OETF constants' endpoint arithmetic tolerance.
    pub fn decode_scene_signal(code:f64)->Result<f64,String> {
        if !code.is_finite() || !(0.0..=1.0).contains(&code) {
            return Err("HLG reference input requires nominal finite encoded RGB0..1".into());
        }
        let scene=managed::decode(7,code,100.);
        if !scene.is_finite() || scene<0. || scene>1.+1e-7 {
            return Err("HLG inverse OETF outside nominal scene domain".into());
        }
        Ok(scene.clamp(0.,1.))
    }
    /// Normalize reference-display light into the declared working-linear
    /// master. OOTF is applied in Rec2020 *before* the working-gamut matrix.
    /// This is shared by native integer16 lookup and float input decoding.
    pub fn scene_to_working(self,scene:[f64;3],matrix:managed::Mat,white:f64)->Result<[f32;3],String>{
        if !white.is_finite()||!(1.0..=self.peak_nits).contains(&white){return Err("HLG reference input requires reference white 1..source peak nits".into())}
        let display=self.ootf(scene)?.map(|n|n/white);
        let v=managed::mv(matrix,display);
        if v.iter().any(|x|!x.is_finite()||x.abs()>f32::MAX as f64){return Err("HLG reference input working gamut conversion overflow".into())}
        Ok(v.map(|x|x as f32))
    }
    /// Explicit encoded HLG Rec2020 frame input. No output transform, no
    /// implicit SDR normalization, and no repeated alpha association.
    pub fn decode_signal_frame(self,frame:&mut Frame,working_gamut:usize,white:f64)->Result<(),String>{
        super::frame::validate(frame)?;
        if working_gamut>7||!white.is_finite()||!(1.0..=self.peak_nits).contains(&white){return Err("invalid HLG reference input gamut or white".into())}
        let matrix=managed::conversion(1,working_gamut);
        let decode=|p:&[f32]|->Result<[f32;3],String>{
            self.scene_to_working([Self::decode_scene_signal(p[0] as f64)?,Self::decode_scene_signal(p[1] as f64)?,Self::decode_scene_signal(p[2] as f64)?],matrix,white)
        };
        for(i,p)in frame.d.chunks_exact(4).enumerate(){if i%65536==0{crate::guard::check()}decode(p).map_err(|e|format!("{e} (pixel {i})"))?;}
        for(i,p)in frame.d.chunks_exact_mut(4).enumerate(){if i%65536==0{crate::guard::check()}let rgb=decode(p)?;p[..3].copy_from_slice(&rgb);}
        Ok(())
    }

    /// Invert the BT.2100-3 reference OOTF (Table 5, Note 5i), without
    /// black lift or surround adjustment. Input is display-linear Rec.2020
    /// RGB in absolute cd/m², NOT scene-relative RGB or encoded code values.
    /// Reject nominal excursions, with a tiny tolerance for floating roundoff.
    pub fn inverse_ootf(self, display_nits: [f64; 3]) -> Result<[f64; 3], String> {
        const EPS: f64 = 1e-7;
        let d = display_nits.map(|v| v / self.peak_nits);
        if d.iter().any(|v| !v.is_finite() || *v < -EPS || *v > 1.0 + EPS) {
            return Err("HLG reference delivery requires nominal nonnegative display-linear Rec2020 values within target peak; grade/map excursions explicitly".into());
        }
        let d = d.map(|v| v.clamp(0.0, 1.0));
        let y = rec2020_luma(d);
        if y == 0.0 { return Ok([0.0; 3]); }
        let gain = y.powf((1.0 - self.gamma()) / self.gamma());
        let scene = d.map(|v| v * gain);
        // Saturated display RGB may exceed nominal scene capacity even when
        // every display component is individually below the monitor peak.
        if scene.iter().any(|v| !v.is_finite() || *v > 1.0 + EPS) {
            return Err("HLG reference delivery inverse OOTF exceeds nominal scene RGB1; grade/map saturated highlights explicitly".into());
        }
        Ok(scene.map(|v| v.clamp(0.0, 1.0)))
    }

    /// Native output-only reference-display HLG transform. Preflight every
    /// pixel before writing; alpha unchanged. Convert gamut before the
    /// luminance-coupled inverse OOTF, then encode the HLG OETF once.
    pub fn encode_display_frame(self, frame: &mut Frame, working_gamut: usize, reference_white: f64) -> Result<(), String> {
        super::frame::validate(frame)?;
        if working_gamut > 7 || !reference_white.is_finite() || !(1.0..=self.peak_nits).contains(&reference_white) {
            return Err("HLG reference delivery requires valid working gamut and reference white 1..target peak nits".into());
        }
        let matrix = managed::conversion(working_gamut, 1);
        let encode = |p: &[f32]| -> Result<[f32; 3], String> {
            let d = managed::mv(matrix, [p[0] as f64, p[1] as f64, p[2] as f64])
                .map(|v| v * reference_white);
            Ok(self.inverse_ootf(d)?.map(|v| managed::encode(7, v, reference_white) as f32))
        };
        for (i, p) in frame.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 { crate::guard::check(); }
            encode(p).map_err(|e| format!("{e} (pixel {i})"))?;
        }
        for (i, p) in frame.d.chunks_exact_mut(4).enumerate() {
            if i % 65536 == 0 { crate::guard::check(); }
            let rgb = encode(p)?;
            p[..3].copy_from_slice(&rgb);
        }
        Ok(())
    }

    /// Atomic frame application: preflight every pixel before any writes.
    /// Alpha is unchanged. Callers must explicitly supply Rec.2020 scene RGB.
    pub fn apply(self, frame: &mut Frame) -> Result<(), String> {
        super::frame::validate(frame)?;
        for (i, p) in frame.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            self.ootf([p[0] as f64, p[1] as f64, p[2] as f64])?;
        }
        for (i, p) in frame.d.chunks_exact_mut(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let out = self.ootf([p[0] as f64, p[1] as f64, p[2] as f64])?;
            for j in 0..3 {
                p[j] = out[j] as f32;
            }
        }
        Ok(())
    }
}
/// Output-only strict PQ encoding for the explicit HLG-input display
/// master. The absolute PQ domain is 0..10000 cd/m²; do not silently
/// clip negative/out-of-range creative grading or gamut excursions.
pub fn encode_reference_pq_frame(frame:&mut Frame,working_gamut:usize,white:f64)->Result<(),String>{
    super::frame::validate(frame)?;
    if working_gamut>7||!white.is_finite()||!(1.0..=10000.0).contains(&white){return Err("invalid reference PQ output gamut or white".into())}
    let matrix=managed::conversion(working_gamut,1);
    let encode=|p:&[f32]|->Result<[f32;3],String>{
        let n=managed::mv(matrix,[p[0] as f64,p[1] as f64,p[2] as f64]).map(|v|v*white/10000.);
        if n.iter().any(|v|!v.is_finite()||*v < -1e-7 || *v > 1.+1e-7){return Err("reference PQ delivery requires nominal Rec2020 display components 0..10000 nits; grade/map excursions explicitly".into())}
        Ok(n.map(|v|managed::encode(6,v.clamp(0.,1.)*10000./white,white) as f32))
    };
    for(i,p)in frame.d.chunks_exact(4).enumerate(){if i%65536==0{crate::guard::check()}encode(p).map_err(|e|format!("{e} (pixel {i})"))?;}
    for(i,p)in frame.d.chunks_exact_mut(4).enumerate(){if i%65536==0{crate::guard::check()}let rgb=encode(p)?;p[..3].copy_from_slice(&rgb);}
    Ok(())
}
fn rec2020_luma(rgb: [f64; 3]) -> f64 {
    0.2627 * rgb[0] + 0.6780 * rgb[1] + 0.0593 * rgb[2]
}

#[derive(Debug, Serialize)]
pub struct TransferEvidence {
    pub samples: usize,
    pub pq_reference_decode_max_nits_error: f64,
    pub pq_reference_encode_max_error: f64,
    pub pq_roundtrip_max_code_error: f64,
    pub hlg_reference_decode_max_error: f64,
    pub hlg_reference_encode_max_error: f64,
    pub hlg_roundtrip_max_code_error: f64,
    pub passed: bool,
}
// Independent reference expressions retain the standard's rational constants
// and computed HLG b/c rather than copying implementation decimal literals.
fn pq_ref_decode(code: f64) -> f64 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 32.0;
    let p = code.powf(1.0 / m2);
    10000.0
        * ((p - 3424.0 / 4096.0).max(0.0) / (2413.0 / 128.0 - 2392.0 / 128.0 * p)).powf(1.0 / m1)
}
fn pq_ref_encode(nits: f64) -> f64 {
    let p = (nits / 10000.0).powf(2610.0 / 16384.0);
    ((3424.0 / 4096.0 + 2413.0 / 128.0 * p) / (1.0 + 2392.0 / 128.0 * p)).powf(2523.0 / 32.0)
}
fn hlg_ref_decode(code: f64) -> f64 {
    let a: f64 = 0.17883277;
    let b = 1.0 - 4.0 * a;
    let c = 0.5 - a * (4.0 * a).ln();
    if code <= 0.5 {
        code * code / 3.0
    } else {
        (((code - c) / a).exp() + b) / 12.0
    }
}
fn hlg_ref_encode(scene: f64) -> f64 {
    let a: f64 = 0.17883277;
    if scene <= 1.0 / 12.0 {
        (3.0 * scene).sqrt()
    } else {
        a * (12.0 * scene - (1.0 - 4.0 * a)).ln() + 0.5 - a * (4.0 * a).ln()
    }
}
/// Fixed inclusive 16-bit code grid plus linear scene/luminance grid.
/// PQ code zero is deliberately included: ST2084's black encode is nonzero.
pub fn transfer_evidence() -> TransferEvidence {
    let mut e = TransferEvidence {
        samples: 65536,
        pq_reference_decode_max_nits_error: 0.0,
        pq_reference_encode_max_error: 0.0,
        pq_roundtrip_max_code_error: 0.0,
        hlg_reference_decode_max_error: 0.0,
        hlg_reference_encode_max_error: 0.0,
        hlg_roundtrip_max_code_error: 0.0,
        passed: false,
    };
    for i in 0..e.samples {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let x = i as f64 / 65535.0;
        for white in [1.0, 100.0, 203.0, 1000.0, 10000.0] {
            let d = managed::decode(6, x, white);
            e.pq_reference_decode_max_nits_error = e
                .pq_reference_decode_max_nits_error
                .max((d * white - pq_ref_decode(x)).abs());
            e.pq_reference_encode_max_error = e.pq_reference_encode_max_error.max(
                (managed::encode(6, x * 10000.0 / white, white) - pq_ref_encode(x * 10000.0)).abs(),
            );
            e.pq_roundtrip_max_code_error = e
                .pq_roundtrip_max_code_error
                .max((managed::encode(6, d, white) - x).abs());
        }
        let d = managed::decode(7, x, 100.0);
        e.hlg_reference_decode_max_error = e
            .hlg_reference_decode_max_error
            .max((d - hlg_ref_decode(x)).abs());
        e.hlg_reference_encode_max_error = e
            .hlg_reference_encode_max_error
            .max((managed::encode(7, x, 100.0) - hlg_ref_encode(x)).abs());
        e.hlg_roundtrip_max_code_error = e
            .hlg_roundtrip_max_code_error
            .max((managed::encode(7, d, 100.0) - x).abs());
    }
    e.passed = e.pq_reference_decode_max_nits_error < 1e-8
        && e.pq_reference_encode_max_error < 1e-12
        && e.pq_roundtrip_max_code_error < 8e-7
        && e.hlg_reference_decode_max_error < 3e-8
        && e.hlg_reference_encode_max_error < 1e-8
        && e.hlg_roundtrip_max_code_error < 3e-8;
    e
}

#[derive(Debug, Serialize)]
pub struct PqFrameEvidence {
    pub visible_pixels: usize,
    pub nonfinite_pixels: usize,
    pub invalid_alpha_pixels: usize,
    pub negative_rgb_pixels: usize,
    pub above_10000_nits_pixels: usize,
    pub max_rgb_nits: Option<f64>,
    pub frame_average_max_rgb_nits: Option<f64>,
    pub max_cll_exceeded: Option<bool>,
    pub max_fall_exceeded: Option<bool>,
    pub mastering_peak_exceeded: Option<bool>,
}
/// Audit already converted Rec2020 display-linear PQ RGB, in reference-white
/// units, BEFORE PQ's clamp. Never infer nits from an HLG scene-relative frame.
/// Metadata zeros mean unspecified. Exceeding mastering peak is informational:
/// mastering display capability is not the same as content MaxCLL.
/// Transparent pixels are excluded from this pre-composite diagnostic only.
/// Alpha does not weight RGB; full encoded-clip audits must include black pixels
/// and supply active-image area explicitly. MaxFALL uses mean(max(R,G,B)),
/// NOT mean(CIE Y), per CTA-861.3-A Annex A.
pub fn audit_pq_linear(
    frame: &Frame,
    reference_white: f64,
    metadata: Option<&Mastering>,
) -> Result<PqFrameEvidence, String> {
    if !reference_white.is_finite() || !(1.0..=10000.0).contains(&reference_white) {
        return Err("reference white requires1..10000 nits".into());
    }
    if frame.w == 0
        || frame.h == 0
        || frame.w.checked_mul(frame.h).and_then(|n| n.checked_mul(4)) != Some(frame.d.len())
    {
        return Err("HDR audit requires nonempty RGBA shape".into());
    }
    if let Some(m) = metadata {
        m.validate()?;
    }
    let mut e = PqFrameEvidence {
        visible_pixels: 0,
        nonfinite_pixels: 0,
        invalid_alpha_pixels: 0,
        negative_rgb_pixels: 0,
        above_10000_nits_pixels: 0,
        max_rgb_nits: None,
        frame_average_max_rgb_nits: None,
        max_cll_exceeded: None,
        max_fall_exceeded: None,
        mastering_peak_exceeded: None,
    };
    let mut sum = 0.0;
    let mut max: f64 = 0.0;
    for (i, p) in frame.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if p.iter().any(|v| !v.is_finite()) {
            e.nonfinite_pixels += 1;
            continue;
        }
        if !(0.0..=1.0).contains(&p[3]) {
            e.invalid_alpha_pixels += 1;
            continue;
        }
        if p[3] == 0.0 {
            continue;
        }
        e.visible_pixels += 1;
        let rgb = [p[0], p[1], p[2]].map(|v| v as f64 * reference_white);
        if rgb.iter().any(|v| *v < 0.0) {
            e.negative_rgb_pixels += 1;
        }
        if rgb.iter().any(|v| *v > 10000.0) {
            e.above_10000_nits_pixels += 1;
        }
        for v in rgb {
            max = max.max(v);
        }
        sum += rgb.into_iter().fold(0.0, f64::max);
    }
    // Invalid/negative samples make physical content-light metadata comparison
    // unavailable, rather than reporting a misleading partial frame average.
    if e.visible_pixels > 0
        && e.nonfinite_pixels == 0
        && e.invalid_alpha_pixels == 0
        && e.negative_rgb_pixels == 0
    {
        let avg = sum / e.visible_pixels as f64;
        e.max_rgb_nits = Some(max);
        e.frame_average_max_rgb_nits = Some(avg);
        if let Some(m) = metadata {
            if m.max_cll > 0 {
                e.max_cll_exceeded = Some(max > m.max_cll as f64 + 0.5);
            }
            if m.max_fall > 0 {
                e.max_fall_exceeded = Some(avg > m.max_fall as f64 + 0.5);
            }
            e.mastering_peak_exceeded = Some(max > m.max_nits + 0.00005);
        }
    }
    Ok(e)
}

/// Read-only MCP diagnostics. No project/transfer semantics are changed.
pub fn commands() -> Vec<crate::commands::Command> {
    use crate::commands::Command;
    use serde_json::json;
    vec![
        Command { name: "validate_hdr_transfer_math", description: "Fixed BT2100 PQ/HLG independent-reference grid evidence, not display calibration or codec validation.", mutates: false,
            schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            run: |_, _| serde_json::to_value(transfer_evidence()).map_err(|e| e.to_string()) },
        Command { name: "evaluate_hlg_reference_display", description: "Explicit BT2100 reference zero-black OOTF diagnostic for nominal Rec2020 scene RGB. Returns display-linear RGB nits. Peak400..2000 nits only. Does not change transfer7 or project.", mutates: false,
            schema: json!({"type":"object","properties":{"peak_nits":{"type":"number","minimum":400,"maximum":2000},"scene_rgb":{"type":"array","items":{"type":"number","minimum":0,"maximum":1},"minItems":3,"maxItems":3}},"required":["peak_nits","scene_rgb"],"additionalProperties":false}),
            run: |_, a| {
                let peak = a.get("peak_nits").and_then(|v| v.as_f64()).ok_or("numeric peak_nits required")?;
                let values = a.get("scene_rgb").and_then(|v| v.as_array()).ok_or("scene_rgb array required")?;
                if values.len() != 3 { return Err("scene_rgb requires3 values".into()); }
                let mut rgb = [0.0; 3];
                for j in 0..3 { rgb[j] = values[j].as_f64().ok_or("numeric scene_rgb required")?; }
                let target = HlgTarget::new(peak)?;
                Ok(json!({"display_rgb_nits":target.ootf(rgb)?,"gamma":target.gamma(),"peak_nits":peak,
                    "gamut":"Rec2020","black_nits":0,"surround":"reference","project_changed":false,
                    "note":"Separate nominal-domain numerical evaluator. Not calibrated display output or HLG encoding."}))
            } },
    ]
}
