//! Bounded ideal linear-analyzer model in calibrated scene-linear RGB.
//! A measured polarization amplitude is not an estimate of all glare,
//! diffuse/specular transport, circular polarization or hidden imagery.
pub(super) const PROFILE: &str = "reviewed_linear_polarization_plate_v1";
const MAX_RADIANCE: f64 = 1e6;
pub(super) const ANGLES: [f64; 6] = [0., 45., 90., 135., 22.5, 67.5];
const DIAG: f64 = std::f64::consts::FRAC_1_SQRT_2;
const BASIS: [[f64; 2]; 6] = [
    [1., 0.],
    [0., 1.],
    [-1., 0.],
    [0., -1.],
    [DIAG, DIAG],
    [-DIAG, DIAG],
];
#[derive(Clone, Copy, Debug)]
pub(super) struct Calibration {
    pub dark: [f64; 3],
    pub throughput: [f64; 3],
    pub saturation: [f64; 3],
}
impl Calibration {
    pub(super) fn validate(self) -> Result<(), String> {
        for c in 0..3 {
            if !(-64. ..=64.).contains(&self.dark[c])
                || !(1. / 256. ..=64.).contains(&self.throughput[c])
                || !self.saturation[c].is_finite()
                || self.saturation[c] > MAX_RADIANCE
                || self.saturation[c] - self.dark[c] < 1e-5
            {
                return Err("polarization requires bounded finite calibrated dark, positive throughput and distinct saturation for every RGB channel".into());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub pair_abs_error: f64,
    pub heldout_abs_error: f64,
    pub residual_relative: f64,
    pub uncertainty_abs: f64,
    pub uncertainty_relative: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-8..=0.01).contains(&self.pair_abs_error)
            || !(1e-8..=0.01).contains(&self.heldout_abs_error)
            || !(0. ..=0.005).contains(&self.residual_relative)
            || !(1e-9..=0.001).contains(&self.uncertainty_abs)
            || !(0. ..=0.001).contains(&self.uncertainty_relative)
        {
            return Err("polarization requires strict finite residual and precision gates within the supported profile".into());
        }
        Ok(())
    }
    fn pair(self, i: f64) -> f64 {
        self.pair_abs_error + self.residual_relative * i
    }
    fn held(self, i: f64) -> f64 {
        self.heldout_abs_error + self.residual_relative * i
    }
    fn precision(self, i: f64) -> f64 {
        self.uncertainty_abs + self.uncertainty_relative * i
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Target {
    Remove { strength: f64 },
    Analyzer { angle_degrees: f64 },
}
impl Target {
    pub(super) fn validate(self) -> Result<(), String> {
        match self {
            Self::Remove{strength} if (0. ..=1.).contains(&strength)=>Ok(()),
            Self::Analyzer{angle_degrees} if (0. ..180.).contains(&angle_degrees)=>Ok(()),
            _=>Err("polarization target requires removal strength in [0,1] or analyzer angle in [0,180) degrees".into())
        }
    }
    fn basis(self) -> Option<[f64; 2]> {
        match self {
            Self::Remove { .. } => None,
            Self::Analyzer { angle_degrees } => {
                if let Some(k) = ANGLES.iter().position(|a| *a == angle_degrees) {
                    return Some(BASIS[k]);
                }
                // The authored virtual analyzer is modulo 180 degrees,
                // never an inferred orientation. Native cardinal/diagonal
                // calibration angles use exact constants, not trig residue.
                let (s, c) = (2. * angle_degrees.to_radians()).sin_cos();
                Some([c, s])
            }
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Capture<'a> {
    pub calibration: Calibration,
    pub capture: &'a [f32],
    pub visibility: &'a [f32],
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub active_pixels: usize,
    pub protected_pixels: usize,
    pub exact_dark_channels: usize,
    pub measured_channels: usize,
    pub max_intensity: f64,
    pub max_polarization: f64,
    pub max_degree: f64,
    pub min_physical_margin: Option<f64>,
    pub max_pair_residual: f64,
    pub max_pair_residual_bound: f64,
    pub max_heldout_residual: [f64; 2],
    pub max_heldout_residual_bound: [f64; 2],
    pub max_observation_uncertainty: f64,
    pub max_model_uncertainty: f64,
    pub max_output_uncertainty: f64,
}
fn half_ulp(x: f32) -> f64 {
    let a = x.abs();
    let b = f32::from_bits(a.to_bits() + 1);
    (f64::from(b) - f64::from(a)) * 0.5
}
fn round_bound(scale: f64) -> f64 {
    // Conservative arithmetic allowance for this fixed-size f64 model.
    // No uncertain orientation normalization, iterative fit or large sum.
    64. * f64::EPSILON * scale
}
#[derive(Clone, Copy, Debug)]
struct Observation {
    value: f64,
    uncertainty: f64,
}
fn observe(raw: f32, cal: Calibration, c: usize) -> Result<Observation, String> {
    let x = f64::from(raw);
    let d = cal.dark[c];
    let s = cal.throughput[c];
    let uncertainty = half_ulp(raw);
    if !x.is_finite() || !uncertainty.is_finite() || x < d {
        return Err("calibrated capture below reviewed black or nonfinite".into());
    }
    // Reject an admitted raw word whose quantization cell touches the
    // stated saturation threshold. No fabricated clipped radiance.
    if x + uncertainty >= cal.saturation[c] {
        return Err("calibrated capture at or unresolved against recorded saturation".into());
    }
    let value = (x - d) / s;
    let error = (uncertainty + round_bound(x.abs() + d.abs() + (x - d).abs())) / s;
    if !(0. ..=MAX_RADIANCE).contains(&value) || !error.is_finite() {
        return Err("calibrated capture exceeds bounded physical radiance".into());
    }
    Ok(Observation {
        value,
        uncertainty: error,
    })
}
fn gray(p: &[f32], binary: bool) -> Result<f64, String> {
    if p.len() != 4
        || p[3] != 1.
        || p[0] != p[1]
        || p[0] != p[2]
        || !(0. ..=1.).contains(&p[0])
        || (binary && p[0] != 0. && p[0] != 1.)
    {
        return Err(if binary {
            "visibility requires exact opaque canonical binary RGB masks"
        } else {
            "repair region requires exact opaque canonical scalar RGB coverage in [0,1]"
        }
        .into());
    }
    Ok(f64::from(p[0]))
}
#[derive(Clone, Copy, Debug)]
struct Stokes {
    i: f64,
    q: f64,
    u: f64,
    p: f64,
    ei: f64,
    eq: f64,
    eu: f64,
    ep: f64,
}
fn fit(o: [Observation; 6], gate: Gates, m: &mut Metrics) -> Result<Stokes, String> {
    let v = o.map(|x| x.value);
    let e = o.map(|x| x.uncertainty);
    m.max_observation_uncertainty = m
        .max_observation_uncertainty
        .max(e.into_iter().fold(0., f64::max));
    let s0 = v[0] + v[2];
    let s1 = v[1] + v[3];
    let i = 0.5 * (s0 + s1);
    let q = v[0] - v[2];
    let u = v[1] - v[3];
    let p = q.hypot(u);
    if !(0. ..=MAX_RADIANCE).contains(&i) || !p.is_finite() || p > i {
        return Err("measured linear Stokes requires finite physical I >= hypot(Q,U)".into());
    }
    let ar = round_bound(i);
    let ei = 0.5 * (e[0] + e[1] + e[2] + e[3]) + ar;
    let eq = e[0] + e[2] + ar;
    let eu = e[1] + e[3] + ar;
    // Norm is Lipschitz: measured |P - true P| no larger than
    // hypot of the independent component interval radii.
    let ep = eq.hypot(eu) + ar;
    let model = ei + ep;
    if !model.is_finite() || model > gate.precision(i) {
        return Err("measured polarization model exceeds reviewed FLOAT32 precision gate".into());
    }
    let dark = v.into_iter().all(|x| x == 0.);
    if dark {
        // All SIX independently calibrated observed words report black.
        // The admitted encoded result is zero, not a claimed measurable
        // orientation or hidden scattered signal below that recording.
        m.exact_dark_channels += 1;
    } else {
        // No repair/clamping of a Stokes vector near the physical cone.
        // An interval crossing the boundary cannot certify its residual
        // unpolarized intensity; refuse even if the point fit is physical.
        let margin = i - p - model;
        if !margin.is_finite() || margin < 0. {
            return Err(
                "measured physical linear Stokes margin unresolved at calibrated FLOAT32 precision"
                    .into(),
            );
        }
        m.min_physical_margin = Some(m.min_physical_margin.map_or(margin, |a| a.min(margin)));
        m.max_degree = m.max_degree.max(p / i);
    }
    let pair = (s0 - s1).abs();
    let pair_bound = pair + e.into_iter().take(4).sum::<f64>() + ar;
    if pair_bound > gate.pair(i) {
        return Err(
            "opposing calibrated analyzer pair intensity disagreement exceeds reviewed gate".into(),
        );
    }
    m.max_pair_residual = m.max_pair_residual.max(pair);
    m.max_pair_residual_bound = m.max_pair_residual_bound.max(pair_bound);
    for k in 0..2 {
        let [c, s] = BASIS[4 + k];
        let prediction = 0.5 * (i + q * c + u * s);
        if !prediction.is_finite() || prediction < 0. || prediction > i {
            return Err("heldout analyzer prediction outside physical Stokes intensity".into());
        }
        let r = (v[4 + k] - prediction).abs();
        let bound = r + e[4 + k] + 0.5 * (ei + c.abs() * eq + s.abs() * eu) + ar;
        if bound > gate.held(i) {
            return Err(format!(
                "independent heldout analyzer {} residual exceeds reviewed gate",
                ANGLES[k + 4]
            ));
        }
        m.max_heldout_residual[k] = m.max_heldout_residual[k].max(r);
        m.max_heldout_residual_bound[k] = m.max_heldout_residual_bound[k].max(bound);
    }
    m.measured_channels += 1;
    m.max_intensity = m.max_intensity.max(i);
    m.max_polarization = m.max_polarization.max(p);
    m.max_model_uncertainty = m.max_model_uncertainty.max(model);
    Ok(Stokes {
        i,
        q,
        u,
        p,
        ei,
        eq,
        eu,
        ep,
    })
}
fn target(s: Stokes, target: Target, basis: Option<[f64; 2]>) -> Result<(f64, f64), String> {
    let (value, error) = match target {
        Target::Remove { strength } => (s.i - strength * s.p, s.ei + strength * s.ep),
        Target::Analyzer { .. } => {
            let [c, t] = basis.ok_or("missing authored analyzer basis")?;
            (
                0.5 * (s.i + s.q * c + s.u * t),
                0.5 * (s.ei + c.abs() * s.eq + t.abs() * s.eu),
            )
        }
    };
    if !value.is_finite() || !(0. ..=s.i).contains(&value) {
        return Err(
            "authored ideal analyzer/removal target outside physical calibrated intensity".into(),
        );
    }
    Ok((value, error + round_bound(s.i)))
}
pub(super) fn render(
    captures: [Capture<'_>; 6],
    base: &[f32],
    region: &[f32],
    width: usize,
    height: usize,
    gates: Gates,
    requested: Target,
) -> Result<(Vec<f32>, Metrics), String> {
    gates.validate()?;
    requested.validate()?;
    let n = width
        .checked_mul(height)
        .filter(|x| *x > 0)
        .ok_or("polarization raster extent overflow")?;
    let len = n
        .checked_mul(4)
        .ok_or("polarization raster word extent overflow")?;
    if base.len() != len
        || region.len() != len
        || captures
            .iter()
            .any(|c| c.capture.len() != len || c.visibility.len() != len)
    {
        return Err("polarization registered role raster extent mismatch".into());
    }
    for cap in captures {
        cap.calibration.validate()?;
    }
    let basis = requested.basis();
    if basis
        .is_some_and(|b| b.iter().any(|v| !v.is_finite()) || (b[0].hypot(b[1]) - 1.).abs() > 1e-14)
    {
        return Err("polarization virtual analyzer basis unresolved".into());
    }
    let mut output = Vec::new();
    output.try_reserve_exact(len).map_err(|e| e.to_string())?;
    output.extend_from_slice(base);
    let mut metrics = Metrics::default();
    for j in 0..n {
        if j % 4096 == 0 {
            crate::guard::check();
        }
        let k = j * 4;
        let run = || -> Result<(f64, [bool; 6]), String> {
            let b = &base[k..k + 4];
            if b.iter().any(|v| !v.is_finite()) || !(0. ..=1.).contains(&b[3]) {
                return Err(
                    "base requires finite signed/HDR straight RGB and physical alpha".into(),
                );
            }
            let w = gray(&region[k..k + 4], false)?;
            let mut visible = [false; 6];
            for (i, c) in captures.iter().enumerate() {
                visible[i] = gray(&c.visibility[k..k + 4], true)? == 1.;
                let p = &c.capture[k..k + 4];
                if p.iter().any(|v| !v.is_finite()) || !(0. ..=1.).contains(&p[3]) {
                    return Err(format!(
                        "analyzer role {} requires finite capture and physical alpha",
                        ANGLES[i]
                    ));
                }
            }
            Ok((w, visible))
        };
        let (w, visible) =
            run().map_err(|e| format!("polarization pixel ({},{}): {e}", j % width, j / width))?;
        if w == 0. {
            metrics.protected_pixels += 1;
            continue;
        }
        if base[k + 3] != 1. {
            return Err(format!(
                "polarization active base pixel ({},{}) must be exactly opaque",
                j % width,
                j / width
            ));
        }
        for (i, c) in captures.iter().enumerate() {
            if !visible[i] || c.capture[k + 3] != 1. {
                return Err(format!("polarization pixel ({},{}) analyzer {} lacks independently visible opaque active evidence",j%width,j/width,ANGLES[i]));
            }
        }
        for c in 0..3 {
            let run = || -> Result<_, String> {
                let mut o = [Observation {
                    value: 0.,
                    uncertainty: 0.,
                }; 6];
                for (i, cap) in captures.iter().enumerate() {
                    o[i] = observe(cap.capture[k + c], cap.calibration, c)
                        .map_err(|e| format!("analyzer {}: {e}", ANGLES[i]))?;
                }
                Ok(o)
            };
            let result = (|| -> Result<_, String> {
                let s = fit(run()?, gates, &mut metrics)?;
                let (v, ev) = target(s, requested, basis)?;
                let b = f64::from(base[k + c]);
                let out = if w == 1. { v } else { b * (1. - w) + v * w };
                let word = out as f32;
                let uncertainty =
                    w * ev + round_bound((1. - w) * b.abs() + w * v.abs()) + half_ulp(word);
                if !word.is_finite()
                    || !uncertainty.is_finite()
                    || uncertainty > gates.precision(s.i)
                {
                    return Err(
                        "authored polarization output exceeds reviewed FLOAT32 precision gate"
                            .into(),
                    );
                }
                metrics.max_output_uncertainty = metrics.max_output_uncertainty.max(uncertainty);
                Ok(word)
            })();
            output[k + c] = result.map_err(|e| {
                format!(
                    "polarization pixel ({},{}) RGB channel {c}: {e}",
                    j % width,
                    j / width
                )
            })?;
        }
        metrics.active_pixels += 1;
    }
    Ok((output, metrics))
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: Gates = Gates {
        pair_abs_error: 2e-6,
        heldout_abs_error: 2e-6,
        residual_relative: 1e-5,
        uncertainty_abs: 2e-6,
        uncertainty_relative: 1e-5,
    };
    fn cal(i: usize) -> Calibration {
        Calibration {
            dark: [0.0625, 0.125, 0.25],
            throughput: [
                0.5 + 0.125 * i as f64,
                1. + 0.125 * i as f64,
                2. - 0.125 * i as f64,
            ],
            saturation: [64.; 3],
        }
    }
    fn raw(i: usize, c: usize, s: [f64; 3]) -> f32 {
        let theta = ANGLES[i] * std::f64::consts::PI / 90.;
        let k = cal(i);
        (k.dark[c] + k.throughput[c] * 0.5 * (s[0] + s[1] * theta.cos() + s[2] * theta.sin()))
            as f32
    }
    struct Fixture {
        photos: [Vec<f32>; 6],
        masks: [Vec<f32>; 6],
        base: Vec<f32>,
        region: Vec<f32>,
    }
    fn fixture() -> Fixture {
        let stokes = [
            [[2., 0.6, 0.8], [3., -0.5, -0.3], [5., 0.75, -0.6]],
            [[4., 1.2, 1.6], [0., 0., 0.], [1.5, 0.25, -0.25]],
        ];
        let photos = std::array::from_fn(|i| {
            let mut v = Vec::new();
            for s in stokes {
                v.extend((0..3).map(|c| raw(i, c, s[c])));
                v.push(1.);
            }
            v.extend([123., -99., 7., 0.]);
            v
        });
        let masks = std::array::from_fn(|_| vec![1., 1., 1., 1., 1., 1., 1., 1., 0., 0., 0., 1.]);
        Fixture {
            photos,
            masks,
            base: vec![8., -2., 3., 1., 8., -3., 2., 1., -0., -88., 777., 0.],
            region: vec![1., 1., 1., 1., 0.5, 0.5, 0.5, 1., 0., 0., 0., 1.],
        }
    }
    fn run(f: &Fixture, t: Target, g: Gates) -> Result<(Vec<f32>, Metrics), String> {
        render(
            std::array::from_fn(|i| Capture {
                calibration: cal(i),
                capture: &f.photos[i],
                visibility: &f.masks[i],
            }),
            &f.base,
            &f.region,
            3,
            1,
            g,
            t,
        )
    }
    #[test]
    fn measured_linear_component_blend_and_exact_exterior() {
        let f = fixture();
        let (a, m) = run(&f, Target::Remove { strength: 1. }, G).unwrap();
        assert!((a[0] - 1.).abs() < 2e-6);
        assert!((a[1] - (3. - 0.5f32.hypot(0.3))).abs() < 2e-6);
        assert!((a[2] - (5. - 0.75f32.hypot(0.6))).abs() < 2e-6);
        assert!((a[4] - 5.).abs() < 2e-6);
        assert_eq!(a[5], -1.5); // all six exact calibrated black.
        assert!((a[6] - (2. + 1.5 - 0.25f32.hypot(0.25)) / 2.).abs() < 2e-6);
        assert_eq!(
            a[8..].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            f.base[8..].iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(
            (
                m.active_pixels,
                m.protected_pixels,
                m.measured_channels,
                m.exact_dark_channels
            ),
            (2, 1, 6, 1)
        );
        assert!(
            m.min_physical_margin.unwrap() > 0.
                && m.max_model_uncertainty < 2e-6
                && m.max_heldout_residual.iter().all(|v| *v < 1e-6)
        );
    }
    #[test]
    fn independent_virtual_analyzer_matches_arbitrary_angle_and_calibrated_cardinal() {
        let f = fixture();
        for v in [0., 22.5, 45., 67.5, 90., 135., 31.25, 179.5] {
            let (a, _) = run(&f, Target::Analyzer { angle_degrees: v }, G).unwrap();
            let theta = v * std::f64::consts::PI / 90.;
            let expected = (2. + 0.6 * theta.cos() + 0.8 * theta.sin()) * 0.5;
            assert!((f64::from(a[0]) - expected).abs() < 2e-6);
            assert_eq!(a[3], 1.);
        }
        assert!(run(
            &f,
            Target::Analyzer {
                angle_degrees: 180.
            },
            G
        )
        .is_err());
        assert!(run(&f, Target::Remove { strength: -0.01 }, G).is_err());
    }
    #[test]
    fn opposing_and_both_heldout_checks_are_independent() {
        for i in [0, 4, 5] {
            let mut f = fixture();
            f.photos[i][0] += 0.025;
            let e = run(&f, Target::Remove { strength: 1. }, G).unwrap_err();
            let needle = match i {
                0 => "opposing",
                4 => "heldout analyzer 22.5",
                _ => "heldout analyzer 67.5",
            };
            assert!(e.contains(needle), "{e}");
        }
    }
    #[test]
    fn physical_cone_and_underresolved_boundary_refused_not_clamped() {
        let mut m = Metrics::default();
        let vals = [1.75, 1.75, 0.25, 0.25, 1., 1.]; // I=2,Q=U=1.5: P>I.
        let o = vals.map(|value| Observation {
            value,
            uncertainty: 1e-8,
        });
        assert!(fit(o, G, &mut m).unwrap_err().contains("physical I"));
        let vals = [1., 0.5, 0., 0.5, 0.5 * (1. + DIAG), 0.5 * (1. - DIAG)];
        let o = vals.map(|value| Observation {
            value,
            uncertainty: 1e-8,
        }); // I=P, unresolved quantization margin.
        assert!(fit(o, G, &mut m)
            .unwrap_err()
            .contains("physical linear Stokes margin"));
        let o = [Observation {
            value: 0.,
            uncertainty: 1e-8,
        }; 6];
        let z = fit(o, G, &mut m).unwrap();
        assert_eq!((z.i, z.q, z.u, z.p), (0., 0., 0., 0.));
    }
    #[test]
    fn calibration_precision_and_visibility_refusal() {
        let mut f = fixture();
        f.photos[2][0] = 64.;
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("saturation"));
        f = fixture();
        f.photos[2][0] = 0.;
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("below reviewed black"));
        f = fixture();
        f.masks[5][0..3].fill(0.);
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("lacks independently visible"));
        f = fixture();
        f.masks[0][8..11].fill(0.5);
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("canonical binary"));
        f = fixture();
        f.base[3] = 0.5;
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("active base"));
        f = fixture();
        f.photos[3][3] = 0.5;
        assert!(run(&f, Target::Remove { strength: 1. }, G)
            .unwrap_err()
            .contains("opaque active evidence"));
        f = fixture();
        let strict = Gates {
            uncertainty_abs: 1e-9,
            uncertainty_relative: 0.,
            ..G
        };
        assert!(run(&f, Target::Remove { strength: 1. }, strict)
            .unwrap_err()
            .contains("precision gate"));
        assert!(Calibration {
            throughput: [0., 1., 1.],
            ..cal(0)
        }
        .validate()
        .is_err());
    }
}
