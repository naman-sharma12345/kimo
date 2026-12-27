//! Fixed-pixel affine transmission C=P+tau B. The caller must supply
//! actually registered independently captured backing variants. A fit is
//! identified only from training pairs; the separate holdout is a gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Model {
    Scalar,
    Chromatic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    Matte,
    Cutout,
    Composite,
    Transmittance,
    AssociatedForeground,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Config {
    pub model: Model,
    pub output: Output,
    pub min_training_span: f64,
    pub min_holdout_separation: f64,
    pub max_training_residual: f64,
    pub max_holdout_residual: f64,
    pub min_positive_alpha: f64,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Pair {
    pub capture: [f32; 3],
    pub backing: [f32; 3],
}
const MAX_RGB: f64 = 1e6;
fn exact(a: [f32; 3], b: [f32; 3]) -> bool {
    a.map(f32::to_bits) == b.map(f32::to_bits)
}
fn validate_rgb(v: [f32; 3]) -> Result<(), String> {
    if v.iter()
        .any(|x| !x.is_finite() || f64::from(*x).abs() > MAX_RGB)
    {
        Err("requires finite signed scene-linear samples with magnitude <=1e6".into())
    } else {
        Ok(())
    }
}
fn diff(a: [f32; 3], b: [f32; 3]) -> [f64; 3] {
    std::array::from_fn(|i| f64::from(a[i]) - f64::from(b[i]))
}
fn norm(x: [f64; 3]) -> f64 {
    x[0].hypot(x[1]).hypot(x[2])
}
fn physical(s: f64) -> bool {
    s.is_finite() && (0. ..=1.).contains(&s)
}
fn measure(p: [f64; 3], tau: [f64; 3], pair: Pair) -> f64 {
    (0..3)
        .map(|i| (p[i] + tau[i] * f64::from(pair.backing[i]) - f64::from(pair.capture[i])).abs())
        .fold(0., f64::max)
}
fn rgba(x: [f32; 3], a: f32) -> [f32; 4] {
    [x[0], x[1], x[2], a]
}
fn finite_f32(v: f64) -> Result<f32, String> {
    let x = v as f32;
    if v.is_finite() && x.is_finite() {
        Ok(x)
    } else {
        Err("nonfinite output or FLOAT32 overflow".into())
    }
}
/// Output model is canonicalized to reusable FLOAT32 P and tau (alpha for
/// scalar). Sum in f64, cast once for composite. Never clamp model or RGB.
fn composite(p: [f32; 3], tau: [f32; 3], b: [f32; 3]) -> Result<[f32; 3], String> {
    let mut out = [0.; 3];
    for i in 0..3 {
        out[i] = if p[i] == 0. && tau[i] == 1. {
            b[i]
        } else if tau[i] == 0. {
            p[i]
        } else {
            finite_f32(f64::from(p[i]) + f64::from(tau[i]) * f64::from(b[i]))?
        };
    }
    Ok(out)
}
// Exact arithmetic of the native managed-linear Porter-Duff source-over
// node on an opaque backdrop. This catches straight-alpha FLOAT32 closure,
// rather than verifying only unpublished f64 coefficients.
fn cutout_over(f: [f32; 3], a: f32, b: [f32; 3]) -> [f32; 3] {
    if a == 0. {
        return b;
    }
    if a == 1. {
        return f;
    }
    let d = 1. - a;
    let coverage = a + d;
    let ws = a / coverage;
    let wd = d / coverage;
    std::array::from_fn(|i| f[i] * ws + b[i] * wd)
}
fn error(a: [f32; 3], b: [f32; 3]) -> f64 {
    diff(a, b).map(f64::abs).into_iter().fold(0., f64::max)
}
fn check_contrast(train: &[Pair], hold: Pair, s: Config) -> Result<(), String> {
    match s.model {
        Model::Scalar => {
            let span = train
                .iter()
                .enumerate()
                .flat_map(|(i, a)| {
                    train[..i]
                        .iter()
                        .map(move |b| norm(diff(a.backing, b.backing)))
                })
                .fold(0., f64::max);
            if span < s.min_training_span {
                return Err(format!("insufficient training backing contrast {span:.8}"));
            }
            let sep = train
                .iter()
                .map(|a| norm(diff(a.backing, hold.backing)))
                .fold(f64::INFINITY, f64::min);
            if sep < s.min_holdout_separation {
                return Err(format!(
                    "held-out backing is not independently contrasting ({sep:.8})"
                ));
            }
        }
        Model::Chromatic => {
            for i in 0..3 {
                let lo = train
                    .iter()
                    .map(|p| f64::from(p.backing[i]))
                    .fold(f64::INFINITY, f64::min);
                let hi = train
                    .iter()
                    .map(|p| f64::from(p.backing[i]))
                    .fold(f64::NEG_INFINITY, f64::max);
                if hi - lo < s.min_training_span {
                    return Err(format!(
                        "insufficient per-channel training backing contrast (channel {i})"
                    ));
                }
                let sep = train
                    .iter()
                    .map(|p| (f64::from(p.backing[i]) - f64::from(hold.backing[i])).abs())
                    .fold(f64::INFINITY, f64::min);
                if sep < s.min_holdout_separation {
                    return Err(format!(
                        "held-out backing lacks independent per-channel contrast (channel {i})"
                    ));
                }
            }
        }
    }
    Ok(())
}
fn coefficients(train: &[Pair], model: Model) -> Result<([f64; 3], [f64; 3]), String> {
    let n = train.len() as f64;
    // A centered regression avoids intercept-vs-HDR-background cancellation
    // in the normal equations. Explicit exact endpoints retain all words.
    let mut bm = [0.; 3];
    let mut cm = [0.; 3];
    for q in train {
        for j in 0..3 {
            bm[j] += f64::from(q.backing[j]) / n;
            cm[j] += f64::from(q.capture[j]) / n;
        }
    }
    let mut den = [0.; 3];
    let mut num = [0.; 3];
    for q in train {
        for j in 0..3 {
            let b = f64::from(q.backing[j]) - bm[j];
            let c = f64::from(q.capture[j]) - cm[j];
            den[j] += b * b;
            num[j] += b * c;
        }
    }
    let clear = train.iter().all(|q| exact(q.capture, q.backing));
    let opaque = train.iter().all(|q| exact(q.capture, train[0].capture));
    if clear {
        return Ok(([0.; 3], [1.; 3]));
    }
    if opaque {
        return Ok((train[0].capture.map(f64::from), [0.; 3]));
    }
    let mut p = [0.; 3];
    let mut tau = [0.; 3];
    match model {
        Model::Scalar => {
            let v = den.iter().sum::<f64>();
            if v <= 0. || !v.is_finite() {
                return Err("degenerate scalar backing regression".into());
            }
            let t = num.iter().sum::<f64>() / v;
            if !physical(t) {
                return Err(format!(
                    "nonphysical scalar transmission {t:.9}; no clamping"
                ));
            }
            tau.fill(t);
            for j in 0..3 {
                p[j] = cm[j] - t * bm[j];
            }
        }
        Model::Chromatic => {
            for j in 0..3 {
                // A channel can have independently exact transparent or opaque
                // endpoints even when the other two are fractional.
                if train
                    .iter()
                    .all(|q| q.capture[j].to_bits() == q.backing[j].to_bits())
                {
                    tau[j] = 1.;
                    p[j] = 0.;
                    continue;
                }
                if train
                    .iter()
                    .all(|q| q.capture[j].to_bits() == train[0].capture[j].to_bits())
                {
                    tau[j] = 0.;
                    p[j] = f64::from(train[0].capture[j]);
                    continue;
                }
                if den[j] <= 0. || !den[j].is_finite() {
                    return Err(format!("degenerate channel {j} backing regression"));
                }
                tau[j] = num[j] / den[j];
                if !physical(tau[j]) {
                    return Err(format!(
                        "nonphysical channel {j} transmission {:.9}; no clamping",
                        tau[j]
                    ));
                }
                p[j] = cm[j] - tau[j] * bm[j];
            }
        }
    }
    if p.iter().any(|p| !p.is_finite()) {
        return Err("nonfinite associated foreground".into());
    }
    Ok((p, tau))
}
pub(super) fn solve(
    train: &[Pair],
    held: Pair,
    target: Option<[f32; 3]>,
    s: Config,
) -> Result<[f32; 4], String> {
    if !(2..=3).contains(&train.len()) {
        return Err("requires 2 or 3 training capture/backing pairs".into());
    }
    for q in train.iter().chain(std::iter::once(&held)) {
        validate_rgb(q.capture)?;
        validate_rgb(q.backing)?;
    }
    if let Some(b) = target {
        validate_rgb(b)?;
    }
    check_contrast(train, held, s)?;
    let (p, tau) = coefficients(train, s.model)?;
    // Diagnostic intercepts may include signed working-space values. Scalar
    // opacity zero, however, cannot represent a nonzero additive foreground
    // with ordinary RGBA; do not disguise it as a transparent cutout.
    let alpha = if s.model == Model::Scalar {
        finite_f32(1. - tau[0])?
    } else {
        0.
    };
    if s.model == Model::Scalar && alpha == 0. && p.iter().any(|v| *v != 0.) {
        return Err("scalar zero alpha cannot represent nonzero associated foreground; use chromatic transmission/composite if appropriate".into());
    }
    let mut p32 = [0.; 3];
    let mut t32 = [0.; 3];
    for j in 0..3 {
        p32[j] = finite_f32(p[j])?;
        t32[j] = if s.model == Model::Scalar {
            1. - alpha
        } else {
            finite_f32(tau[j])?
        };
    }
    let cutout = if s.output == Output::Cutout {
        if s.model != Model::Scalar {
            return Err(
                "chromatic transmission cannot be represented by scalar RGBA cutout".into(),
            );
        }
        if alpha > 0. && f64::from(alpha) < s.min_positive_alpha {
            return Err("positive scalar alpha below reviewed stable cutout threshold; request matte or composite".into());
        }
        let mut f = [0.; 3];
        if alpha > 0. {
            for j in 0..3 {
                f[j] = finite_f32(p[j] / f64::from(alpha))?;
            }
        }
        Some(f)
    } else {
        None
    };
    let validate = |q: Pair, limit: f64, role: &str| -> Result<(), String> {
        let raw = measure(p, tau, q);
        if !raw.is_finite() || raw > limit {
            return Err(format!(
                "{role} recomposition residual {raw:.9} exceeds reviewed {limit:.9}"
            ));
        }
        let published = error(composite(p32, t32, q.backing)?, q.capture);
        let straight = cutout.map_or(0., |f| error(cutout_over(f, alpha, q.backing), q.capture));
        let closure = published.max(straight);
        if !closure.is_finite() || closure > limit {
            return Err(format!(
                "{role} FLOAT32 recomposition residual {closure:.9} exceeds reviewed {limit:.9}"
            ));
        }
        Ok(())
    };
    for (i, q) in train.iter().enumerate() {
        validate(
            *q,
            s.max_training_residual,
            if i == 0 {
                "training pair 0"
            } else if i == 1 {
                "training pair 1"
            } else {
                "training pair 2"
            },
        )?;
    }
    // Heldout is never consulted by the fit, intercept, endpoint selection,
    // FLOAT representation or model ranking; only this admission gate.
    validate(held, s.max_holdout_residual, "held-out pair")?;
    Ok(match s.output {
        Output::Matte if s.model == Model::Scalar => [alpha, alpha, alpha, 1.],
        Output::Cutout => rgba(cutout.ok_or("cutout model unavailable")?, alpha),
        Output::Composite => rgba(
            composite(
                p32,
                t32,
                target.ok_or("composite requires explicit target backing")?,
            )?,
            1.,
        ),
        Output::Transmittance => rgba(t32, 1.),
        Output::AssociatedForeground => rgba(p32, 1.),
        Output::Matte => return Err("chromatic transmission has no scalar alpha matte".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(model: Model, output: Output) -> Config {
        Config {
            model,
            output,
            min_training_span: 0.15,
            min_holdout_separation: 0.15,
            max_training_residual: 2e-6,
            max_holdout_residual: 2e-6,
            min_positive_alpha: 1e-5,
        }
    }
    const BACKINGS: [[f32; 3]; 4] = [
        [0.125, -0.25, 0.25],
        [0.875, 0.75, 1.25],
        [1.625, 1.5, 2.],
        [0.5, 0.25, 0.625],
    ];
    fn pair(p: [f32; 3], t: [f32; 3], b: [f32; 3]) -> Pair {
        Pair {
            capture: std::array::from_fn(|i| {
                (f64::from(p[i]) + f64::from(t[i]) * f64::from(b[i])) as f32
            }),
            backing: b,
        }
    }
    #[test]
    fn scalar_signed_hdr_all_coverage_and_actual_float_closure() {
        let mut max = 0f32;
        for i in 0..=128 {
            let a = i as f32 / 128.;
            let f = [-0.625, 2.75, 1.125];
            let p = f.map(|x| x * a);
            let t = [1. - a; 3];
            let pairs = BACKINGS.map(|b| pair(p, t, b));
            let cut = solve(
                &pairs[..3],
                pairs[3],
                None,
                config(Model::Scalar, Output::Cutout),
            )
            .unwrap();
            assert_eq!(cut[3], a);
            if i == 0 {
                assert_eq!(cut, [0.; 4]);
            } else {
                max = max
                    .max((cut[0] - f[0]).abs())
                    .max((cut[1] - f[1]).abs())
                    .max((cut[2] - f[2]).abs());
            }
            let target = [-0.75, 4.25, 0.6];
            let actual = solve(
                &pairs[..2],
                pairs[3],
                Some(target),
                config(Model::Scalar, Output::Composite),
            )
            .unwrap();
            let expected = pair(p, t, target).capture;
            assert_eq!(actual[3], 1.);
            for j in 0..3 {
                assert!((actual[j] - expected[j]).abs() < 2e-6);
            }
            if i == 0 {
                assert_eq!(
                    actual[..3].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    target.map(f32::to_bits)
                );
            }
        }
        assert!(max < 1e-5);
        println!("129 exact scalar alpha levels, max cutout straight channel error {max:e}");
    }
    #[test]
    fn chromatic_exact_rgb_tau_emission_and_refuses_fake_scalar() {
        let t = [0.25, 0.625, 0.875];
        let p = [-0.25, 2., 0.125];
        let pairs = BACKINGS.map(|b| pair(p, t, b));
        let target = [-0.5, 1.5, 2.];
        let c = solve(
            &pairs[..3],
            pairs[3],
            Some(target),
            config(Model::Chromatic, Output::Composite),
        )
        .unwrap();
        assert_eq!(c, rgba(pair(p, t, target).capture, 1.));
        assert_eq!(
            solve(
                &pairs[..2],
                pairs[3],
                None,
                config(Model::Chromatic, Output::Transmittance)
            )
            .unwrap(),
            rgba(t, 1.)
        );
        assert_eq!(
            solve(
                &pairs[..3],
                pairs[3],
                None,
                config(Model::Chromatic, Output::AssociatedForeground)
            )
            .unwrap(),
            rgba(p, 1.)
        );
        assert!(solve(
            &pairs[..3],
            pairs[3],
            None,
            config(Model::Scalar, Output::Cutout)
        )
        .unwrap_err()
        .contains("training"));
        assert!(solve(
            &pairs[..3],
            pairs[3],
            None,
            config(Model::Chromatic, Output::Cutout)
        )
        .unwrap_err()
        .contains("scalar"));
        // Full channel transmission with additive signal is legal in the
        // chromatic affine transport profile, but not in a zero-alpha RGBA.
        let p = [0.25, -0.125, 0.5];
        let a = BACKINGS.map(|b| pair(p, [1.; 3], b));
        assert_eq!(
            solve(
                &a[..2],
                a[3],
                Some(target),
                config(Model::Chromatic, Output::Composite)
            )
            .unwrap(),
            rgba(pair(p, [1.; 3], target).capture, 1.)
        );
        assert!(
            solve(&a[..2], a[3], None, config(Model::Scalar, Output::Matte))
                .unwrap_err()
                .contains("zero alpha")
        );
    }
    #[test]
    fn heldout_is_gate_not_fit_and_all_failure_domains() {
        let p = [0.125, 0.5, 0.75];
        let pairs = BACKINGS.map(|b| pair(p, [0.5; 3], b));
        let mut h = pairs[3];
        h.capture[0] += 1e-6;
        let s = config(Model::Scalar, Output::Matte);
        let a = solve(&pairs[..3], pairs[3], None, s).unwrap();
        assert_eq!(a, solve(&pairs[..3], h, None, s).unwrap());
        h.capture[0] += 0.01;
        assert!(solve(&pairs[..3], h, None, s)
            .unwrap_err()
            .contains("held-out pair"));
        assert!(solve(&[pairs[0], pairs[0]], pairs[3], None, s)
            .unwrap_err()
            .contains("training backing contrast"));
        assert!(solve(&pairs[..2], pairs[0], None, s)
            .unwrap_err()
            .contains("held-out backing"));
        let bad = BACKINGS.map(|b| pair(p, [1.1; 3], b));
        assert!(solve(&bad[..3], bad[3], None, s)
            .unwrap_err()
            .contains("nonphysical"));
        let too_thin = BACKINGS.map(|b| pair([0.00001; 3], [1. - 0.000005; 3], b));
        assert!(solve(
            &too_thin[..3],
            too_thin[3],
            None,
            config(Model::Scalar, Output::Cutout)
        )
        .unwrap_err()
        .contains("stable cutout"));
    }
}
