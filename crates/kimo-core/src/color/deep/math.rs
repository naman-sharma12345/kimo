//! Optical-depth integration of OpenEXR point and homogeneous volume samples.
//! All working arithmetic is f64; round only when storing an output channel.
use super::{err, Res, Sample, PER_PIXEL};
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy)]
struct Sum {
    total: f64,
    low: f64,
}
impl Sum {
    fn add(&mut self, x: f64) {
        let t = self.total + x;
        self.low += if self.total.abs() >= x.abs() {
            (self.total - t) + x
        } else {
            (x - t) + self.total
        };
        self.total = t;
    }
    fn get(self) -> f64 {
        self.total + self.low
    }
}
#[derive(Default)]
struct Medium {
    tau: Sum,
    emission: [Sum; 4],
    opaque: usize,
    opaque_values: [Sum; 4],
}
impl Medium {
    // Fourth auxiliary contribution measures *beauty* opacity; a holdout absorbs
    // incident light but emits neither RGB nor that auxiliary contribution.
    fn add(&mut self, s: &Sample, fraction: f64, matte: bool) {
        let rgba = if matte {
            [0.; 4]
        } else {
            s.rgba.map(f64::from)
        };
        let alpha = f64::from(s.rgba[3]);
        if alpha == 1. {
            self.opaque += 1;
            for (sum, v) in self.opaque_values.iter_mut().zip(rgba) {
                sum.add(v);
            }
        } else {
            let tau = -(-alpha).ln_1p();
            self.tau.add(tau * fraction);
            let scale = if alpha == 0. {
                fraction
            } else {
                (tau / alpha) * fraction
            };
            for (sum, v) in self.emission.iter_mut().zip(rgba) {
                sum.add(v * scale);
            }
        }
    }
    // Derivative of a bin's emitted contribution with respect to one
    // original associated source sample. A concurrent opaque sample shares
    // the same explicit equal-weight limiting rule as finish().
    fn visibility_factor(&self) -> f64 {
        if self.opaque > 0 {
            return 1. / self.opaque as f64;
        }
        let tau = self.tau.get();
        if tau == 0. {
            1.
        } else {
            -(-tau).exp_m1() / tau
        }
    }
    fn visibility(&self, alpha: f64, fraction: f64, blend: f64) -> f64 {
        if self.opaque > 0 {
            return if alpha == 1. { blend } else { 0. };
        }
        let sample_tau = -(-alpha).ln_1p();
        let scale = if alpha == 0. {
            fraction
        } else {
            (sample_tau / alpha) * fraction
        };
        blend * scale
    }
    fn finish(self) -> Bin {
        if self.opaque > 0 {
            return Bin {
                alpha: 1.,
                trans: 0.,
                rgba: self.opaque_values.map(|c| c.get() / self.opaque as f64),
            };
        }
        let tau = self.tau.get();
        let alpha = -(-tau).exp_m1();
        let scale = if tau == 0. { 1. } else { alpha / tau };
        Bin {
            alpha,
            trans: (-tau).exp(),
            rgba: self.emission.map(|c| c.get() * scale),
        }
    }
}
pub(super) struct Bin {
    pub alpha: f64,
    trans: f64,
    pub rgba: [f64; 4],
}
#[derive(Default)]
pub(super) struct Flat {
    channels: [Sum; 4],
    optical_trans: Option<f64>,
}
impl Flat {
    pub fn add(&mut self, bin: &Bin) {
        let t = self.optical_trans.unwrap_or(1.);
        for (s, c) in self.channels.iter_mut().zip(bin.rgba) {
            s.add(t * c);
        }
        self.optical_trans = Some(t * bin.trans);
    }
    pub fn finish(self) -> Res<[f32; 4]> {
        checked(self.channels.map(Sum::get))
    }
}
pub(super) fn checked(rgba: [f64; 4]) -> Res<[f32; 4]> {
    let p = rgba.map(|c| c as f32);
    if p.iter().all(|c| c.is_finite()) && (0.0..=1.0).contains(&p[3]) {
        Ok(p)
    } else {
        err("deep composite exceeds finite float32 RGBA range")
    }
}
// Endpoint sweep: ending volumes, then coincident points, then starting
// volumes. A point at the start of an interval is in front of that interval.
pub(super) fn sweep(
    a: &[Sample],
    b: &[Sample],
    holdout: bool,
    budget: &mut usize,
    emit: impl FnMut(f32, f32, Bin) -> Res<()>,
) -> Res<()> {
    sweep_stack(&[(a, false), (b, holdout)], budget, emit)
}
/// Sweep original samples from every input at once. This preserves the
/// multiplicity of coincident opaque samples and does not round intermediate
/// color/alpha bins to float32 (unlike successive binary deep writes).
pub(super) fn sweep_stack(
    inputs: &[(&[Sample], bool)],
    budget: &mut usize,
    emit: impl FnMut(f32, f32, Bin) -> Res<()>,
) -> Res<()> {
    sweep_impl(inputs, budget, None, emit).map(|_| ())
}
/// Add original associated sample contribution weights using the identical
/// endpoint ordering and homogeneous-medium limit as the optical compositor.
/// Only primary source samples receive weights; a secondary matte absorbs.
/// Output retains original (possibly unsorted) sample order.
pub(super) fn visibility_weights(
    primary: &[Sample],
    holdout: &[Sample],
    budget: &mut usize,
    out: &mut Vec<f64>,
) -> Res<()> {
    if primary.is_empty() {
        out.clear();
        return Ok(());
    }
    visibility_weights_and_transmission(primary, holdout, budget, out).map(|_| ())
}
/// Original-sample visibility and full remaining optical transmission from
/// the SAME solve. Do not reconstruct T by subtracting a rounded alpha.
pub(super) fn visibility_weights_and_transmission(
    primary: &[Sample],
    holdout: &[Sample],
    budget: &mut usize,
    out: &mut Vec<f64>,
) -> Res<f64> {
    out.clear();
    if primary.is_empty() && holdout.is_empty() {
        return Ok(1.);
    }
    if primary.len() == 1 && holdout.is_empty() {
        out.push(1.);
        return Ok(1. - f64::from(primary[0].rgba[3]));
    }
    let mut weights = vec![Sum::default(); primary.len()];
    let t = sweep_impl(
        &[(primary, false), (holdout, true)],
        budget,
        Some(Attribution::Primary(&mut weights)),
        |_, _, _| Ok(()),
    )?;
    for w in weights {
        let v = w.get();
        // Exact weights are bounded by unity; tolerate floating summation of
        // many adjacent homogeneous fractions, not invalid model output.
        if !v.is_finite() || !(-1e-12..=1. + 1e-12).contains(&v) {
            return err("invalid deep sample visibility contribution");
        }
        out.push(v.clamp(0., 1.));
    }
    Ok(t)
}
/// Accumulate each *original plate's* contribution without tidying or
/// writing intermediate deep samples. Holdout alpha measures absorbed ray
/// coverage, separate from beauty alpha; it contributes no emitted RGB.
pub(super) fn stack_contributions(
    inputs: &[(&[Sample], bool)],
    budget: &mut usize,
    out: &mut Vec<[f64; 4]>,
    include_total: bool,
) -> Res<(f64, Option<[f32; 4]>)> {
    if inputs.is_empty() || inputs.len() > 16 {
        return err("deep contribution stack requires 1..16 original layers");
    }
    let mut sums = [[Sum::default(); 4]; 16];
    // The independently rounded plate totals can lose a small but exactly
    // representable residual of cross-plate signed HDR cancellation, even
    // when retained as f64. Accumulate the real native Flat in the SAME bin
    // callback as ordinary flatten, not a second sweep or sum of layer sums.
    let mut total = include_total.then(Flat::default);
    let t = sweep_impl(
        inputs,
        budget,
        Some(Attribution::Plates(&mut sums[..inputs.len()])),
        |_, _, bin| {
            if let Some(f) = total.as_mut() {
                f.add(&bin);
            }
            Ok(())
        },
    )?;
    out.clear();
    let mut mass = Sum::default();
    mass.add(t);
    for s in sums[..inputs.len()].iter().copied() {
        let mut v = s.map(Sum::get);
        if !v.iter().all(|v| v.is_finite()) || !(-1e-12..=1. + 1e-12).contains(&v[3]) {
            return err("invalid deep plate contribution");
        }
        v[3] = v[3].clamp(0., 1.);
        mass.add(v[3]);
        out.push(v);
    }
    if !t.is_finite() || !(0. ..=1.).contains(&t) || (mass.get() - 1.).abs() > 1e-10 {
        return err("deep plate optical contribution coverage does not conserve ray opacity");
    }
    Ok((t, total.map(Flat::finish).transpose()?))
}
enum Attribution<'a> {
    Primary(&'a mut [Sum]),
    Plates(&'a mut [[Sum; 4]]),
}
impl Attribution<'_> {
    fn wants(&self, layer: usize) -> bool {
        match self {
            Self::Primary(_) => layer == 0,
            Self::Plates(_) => true,
        }
    }
    fn add(&mut self, layer: usize, index: usize, s: &Sample, matte: bool, weight: f64) {
        match self {
            Self::Primary(w) => w[index].add(weight),
            Self::Plates(p) => {
                if !matte {
                    for (sum, value) in p[layer][..3].iter_mut().zip(s.rgba[..3].iter()) {
                        sum.add(weight * f64::from(*value));
                    }
                }
                p[layer][3].add(weight * f64::from(s.rgba[3]));
            }
        }
    }
}
fn sweep_impl(
    inputs: &[(&[Sample], bool)],
    budget: &mut usize,
    mut attribution: Option<Attribution<'_>>,
    mut emit: impl FnMut(f32, f32, Bin) -> Res<()>,
) -> Res<f64> {
    let count = inputs.iter().try_fold(0usize, |n, (s, _)| {
        n.checked_add(s.len()).ok_or("deep pixel count overflow")
    })?;
    if count > PER_PIXEL {
        return err("combined deep pixel exceeds sample limit");
    }
    if count < 2 {
        if let Some((layer, s, matte)) = inputs
            .iter()
            .enumerate()
            .find_map(|(l, (samples, matte))| samples.first().map(|s| (l, s, *matte)))
        {
            if let Some(a) = attribution.as_mut() {
                if a.wants(layer) {
                    a.add(layer, 0, s, matte, 1.);
                }
            }
            let alpha = f64::from(s.rgba[3]);
            let rgba = if matte {
                [0.; 4]
            } else {
                s.rgba.map(f64::from)
            };
            emit(
                s.z,
                s.back,
                Bin {
                    alpha,
                    trans: 1. - alpha,
                    rgba,
                },
            )?;
            return Ok(1. - alpha);
        }
        return Ok(1.);
    }
    let mut ev = Vec::with_capacity(count * 2);
    let key = |z: f32| if z == 0. { 0 } else { z.to_bits() };
    for (l, (samples, _)) in inputs.iter().enumerate() {
        for (i, s) in samples.iter().enumerate() {
            let id = (l, i);
            if s.back > s.z {
                ev.push((key(s.z), 2, id));
                ev.push((key(s.back), 0, id));
            } else {
                ev.push((key(s.z), 1, id));
            }
        }
    }
    ev.sort_unstable();
    let src = |(l, i): (usize, usize)| (&inputs[l].0[i], inputs[l].1);
    let mut active = BTreeSet::new();
    let mut i = 0;
    let mut groups = 0;
    let mut trans = 1.;
    while i < ev.len() {
        groups += 1;
        if groups % 32 == 0 {
            crate::guard::check();
        }
        let z = ev[i].0;
        let mut points = Medium::default();
        let mut has_point = false;
        let first = i;
        while i < ev.len() && ev[i].0 == z {
            match ev[i].1 {
                0 => {
                    active.remove(&ev[i].2);
                }
                1 => {
                    let (s, m) = src(ev[i].2);
                    points.add(s, 1., m);
                    has_point = true;
                }
                _ => {
                    active.insert(ev[i].2);
                }
            }
            i += 1;
        }
        let front = f32::from_bits(z);
        if has_point {
            if let Some(a) = attribution.as_mut() {
                *budget = budget
                    .checked_sub(i - first)
                    .ok_or("deep visibility work limit exceeded")?;
                if trans != 0. {
                    let blend = points.visibility_factor();
                    for &(_, event, (l, j)) in &ev[first..i] {
                        if event == 1 && a.wants(l) {
                            let (s, matte) = src((l, j));
                            a.add(
                                l,
                                j,
                                s,
                                matte,
                                trans * points.visibility(f64::from(s.rgba[3]), 1., blend),
                            );
                        }
                    }
                }
            }
            let bin = points.finish();
            trans *= bin.trans;
            emit(front, front, bin)?;
        }
        if i == ev.len() || active.is_empty() {
            continue;
        }
        *budget = budget
            .checked_sub(active.len())
            .ok_or("deep overlap work limit exceeded")?;
        let back = f32::from_bits(ev[i].0);
        let span = f64::from(back) - f64::from(front);
        let mut segment = Medium::default();
        for &j in &active {
            let (s, m) = src(j);
            segment.add(s, span / (f64::from(s.back) - f64::from(s.z)), m);
        }
        if let Some(a) = attribution.as_mut() {
            *budget = budget
                .checked_sub(active.len())
                .ok_or("deep visibility work limit exceeded")?;
            if trans != 0. {
                let blend = segment.visibility_factor();
                for &(layer, j) in &active {
                    if a.wants(layer) {
                        let (s, matte) = src((layer, j));
                        let fraction = span / (f64::from(s.back) - f64::from(s.z));
                        a.add(
                            layer,
                            j,
                            s,
                            matte,
                            trans * segment.visibility(f64::from(s.rgba[3]), fraction, blend),
                        );
                    }
                }
            }
        }
        let bin = segment.finish();
        trans *= bin.trans;
        emit(front, back, bin)?;
    }
    Ok(trans)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn vol(z: f32, back: f32, c: [f32; 4]) -> Sample {
        Sample { z, back, rgba: c }
    }
    #[test]
    fn plate_breakdown_maximum_stack_exact_opaque_tie_and_empty_ray() {
        let a = [vol(2., 2., [16., -8., 4., 1.])];
        let empty: &[Sample] = &[];
        let mut out = Vec::new();
        let mut work = 1000;
        let layers = [(a.as_slice(), false); 16];
        assert_eq!(
            stack_contributions(&layers, &mut work, &mut out, true).unwrap(),
            (0., Some([16., -8., 4., 1.]))
        );
        assert_eq!(out, vec![[1., -0.5, 0.25, 1. / 16.]; 16]);
        assert!(
            stack_contributions(&[(a.as_slice(), false); 17], &mut work, &mut out, true).is_err()
        );
        assert!(stack_contributions(&layers, &mut 0, &mut out, true).is_err());
        assert_eq!(
            stack_contributions(&[(empty, false), (empty, true)], &mut work, &mut out, true)
                .unwrap(),
            (1., Some([0.; 4]))
        );
        assert_eq!(out, vec![[0.; 4]; 2]);
        let matte = [vol(0., 3., [7., 8., 9., 0.25])];
        assert_eq!(
            stack_contributions(&[(empty, false), (&matte, true)], &mut work, &mut out, true)
                .unwrap(),
            (0.75, Some([0.; 4]))
        );
        assert_eq!(out, vec![[0.; 4], [0., 0., 0., 0.25]]);
    }
    #[test]
    fn stack_contribution_total_preserves_native_cross_plate_signed_cancellation() {
        // Exact result 1; neither individual f32 nor collapsed f64 plate
        // sums can represent f32::MAX + 1. The Flat accumulator must retain
        // its compensation across all original optical bins.
        let a = [
            vol(1., 1., [f32::MAX, 0., 0., 0.]),
            vol(2., 2., [1., 0., 0., 0.]),
        ];
        let b = [vol(3., 3., [-f32::MAX, 0., 0., 0.])];
        let inputs = [(a.as_slice(), false), (b.as_slice(), false)];
        let mut parts = Vec::new();
        let mut work = 100;
        let (t, total) = stack_contributions(&inputs, &mut work, &mut parts, true).unwrap();
        assert_eq!(t, 1.);
        assert_eq!(parts[0][0], f64::from(f32::MAX));
        assert_eq!(parts[1][0], -f64::from(f32::MAX));
        assert_eq!(parts[0][0] + parts[1][0], 0.); // irrecoverable plate rounding
        let mut flat = Flat::default();
        sweep_stack(&inputs, &mut work, |_, _, bin| {
            flat.add(&bin);
            Ok(())
        })
        .unwrap();
        assert_eq!(total.unwrap(), [1., 0., 0., 0.]);
        assert_eq!(total.unwrap(), flat.finish().unwrap());
        assert_eq!(
            stack_contributions(&inputs, &mut work, &mut parts, false).unwrap(),
            (1., None)
        );
    }
    #[test]
    fn original_visibility_matches_independent_ray_integrals_and_optical_flatten() {
        let primary = [
            vol(1., 4., [-3., 2., 5., 0.875]),
            vol(0., 3., [4., -6., 1., 0.75]),
            vol(1.5, 5., [2., 3., -2., 0.]),
        ];
        let matte = [vol(2., 4.5, [0., 0., 0., 0.625])];
        let mut weights = Vec::new();
        let mut work = 1000;
        visibility_weights(&primary, &matte, &mut work, &mut weights).unwrap();
        // Independent midpoint integration in physical depth for each
        // original source contribution, with exact analytical total optical
        // depth to each midpoint (no production event sweep or splitter).
        let count = 131072;
        let dz = 5. / f64::from(count);
        let mut oracle = [0.; 3];
        for k in 0..count {
            let z = (f64::from(k) + 0.5) * dz;
            let tau: f64 = primary
                .iter()
                .chain(&matte)
                .map(|s| {
                    let f = ((z - f64::from(s.z)) / f64::from(s.back - s.z)).clamp(0., 1.);
                    -(1. - f64::from(s.rgba[3])).ln() * f
                })
                .sum();
            let t = (-tau).exp();
            for (j, s) in primary.iter().enumerate() {
                if z >= f64::from(s.z) && z < f64::from(s.back) {
                    let a = f64::from(s.rgba[3]);
                    let emission = if a == 0. { 1. } else { -(1. - a).ln() / a };
                    oracle[j] += t * emission * dz / f64::from(s.back - s.z);
                }
            }
        }
        for (w, r) in weights.iter().zip(oracle) {
            assert!((w - r).abs() < 2e-5, "{w} {r}");
        }
        let mut flat = Flat::default();
        sweep(&primary, &matte, true, &mut work, |_, _, bin| {
            flat.add(&bin);
            Ok(())
        })
        .unwrap();
        let mut reconstruct = [0.; 4];
        for (w, s) in weights.iter().zip(&primary) {
            for (sum, c) in reconstruct.iter_mut().zip(s.rgba) {
                *sum += w * f64::from(c);
            }
        }
        for (a, b) in flat.finish().unwrap().iter().zip(reconstruct) {
            assert!((f64::from(*a) - b).abs() < 2e-6);
        }
    }
    #[test]
    fn original_visibility_coincident_opaque_points_and_volumes() {
        let p = [
            vol(5., 5., [1., 0., 0., 0.]),
            vol(2., 2., [0., 0., 0., 1.]),
            vol(2., 2., [0., 0., 0., 1.]),
            vol(1., 1., [0., 0., 0., 0.5]),
            vol(2., 2., [0., 0., 0., 0.5]),
        ];
        let m = [vol(2., 2., [0., 0., 0., 1.])];
        let mut w = Vec::new();
        visibility_weights(&p, &m, &mut 100, &mut w).unwrap();
        assert_eq!(w, vec![0., 1. / 6., 1. / 6., 1., 0.]);
        let p = [
            vol(1., 4., [0., 0., 0., 1.]),
            vol(1., 1., [0., 0., 0., 0.5]),
            vol(1., 3., [0., 0., 0., 0.75]),
        ];
        let m = [vol(1., 2., [0., 0., 0., 1.])];
        visibility_weights(&p, &m, &mut 100, &mut w).unwrap();
        assert_eq!(w, vec![0.25, 1., 0.]);
        assert!(visibility_weights(&p, &m, &mut 0, &mut w).is_err());
        let too_many = vec![p[0]; PER_PIXEL];
        assert!(visibility_weights(&too_many, &m, &mut 100, &mut w).is_err());
    }
    #[test]
    fn independently_marched_two_absorbers_with_and_without_holdout() {
        // Constant source radiance per unit optical depth and a partly
        // overlapping second medium. Independent midpoint ray march, not
        // the production sample splitter, merge rules or alpha recurrence.
        let a = [vol(0., 2., [1.5, -0.75, 3., 0.75])];
        let b = [vol(0.5, 3.5, [0., 7., -0.875, 0.875])];
        let steps = 16384;
        let dz = 4. / f64::from(steps);
        for hold in [false, true] {
            let mut optical = 0.;
            let mut ref_px = [0.; 4];
            for j in 0..steps {
                let z = (f64::from(j) + 0.5) * dz;
                let mut rho = 0.;
                let mut source = [0.; 4];
                for (s, m) in [(&a[0], false), (&b[0], hold)] {
                    if z >= f64::from(s.z) && z < f64::from(s.back) {
                        let alpha = f64::from(s.rgba[3]);
                        let density = (1. / (1. - alpha)).ln() / f64::from(s.back - s.z);
                        rho += density;
                        if !m {
                            for (v, c) in source.iter_mut().zip(s.rgba) {
                                *v += density * f64::from(c) / alpha;
                            }
                        }
                    }
                }
                let trans = (-optical - rho * dz / 2.).exp();
                for (p, source) in ref_px.iter_mut().zip(source) {
                    *p += trans * source * dz;
                }
                optical += rho * dz;
            }
            let mut flat = Flat::default();
            let mut budget = 100;
            sweep(&a, &b, hold, &mut budget, |_, _, b| {
                flat.add(&b);
                Ok(())
            })
            .unwrap();
            for (c, r) in flat.finish().unwrap().iter().zip(ref_px) {
                assert!((f64::from(*c) - r).abs() < 2e-6);
            }
        }
    }
    #[test]
    fn original_stack_agrees_with_independent_five_medium_ray_march() {
        let red = [vol(0., 4., [3., -1., 2., 0.75])];
        let green = [vol(1., 3., [-2., 4., 0.5, 0.875])];
        // Pure radiance in a volume, no extinction.
        let glow = [vol(2., 5., [2., -0.5, 5., 0.])];
        let matte1 = [vol(0.5, 3.5, [0., 0., 0., 0.5])];
        let matte2 = [vol(2.5, 4.5, [0., 0., 0., 0.75])];
        let inputs: &[(&[Sample], bool)] = &[
            (&red, false),
            (&green, false),
            (&glow, false),
            (&matte1, true),
            (&matte2, true),
        ];
        let steps = 32768;
        let dz = 8. / f64::from(steps);
        let mut depth = 0f64;
        let mut expected = [0f64; 4];
        // Midpoint quadrature of physical radiance source/density. Independent
        // of all event sorting and production interval splitting.
        for i in 0..steps {
            let z = (f64::from(i) + 0.5) * dz;
            let mut rho = 0.;
            let mut source = [0.; 4];
            for &(samples, matte) in inputs {
                for s in samples {
                    if f64::from(s.z) <= z && z < f64::from(s.back) {
                        let length = f64::from(s.back - s.z);
                        let a = f64::from(s.rgba[3]);
                        let density = (1. / (1. - a)).ln() / length;
                        rho += density;
                        if !matte {
                            let scale = if a == 0. { 1. / length } else { density / a };
                            for (v, c) in source.iter_mut().zip(s.rgba) {
                                *v += f64::from(c) * scale;
                            }
                        }
                    }
                }
            }
            let t = (-depth - rho * dz / 2.).exp();
            for (p, c) in expected.iter_mut().zip(source) {
                *p += t * c * dz;
            }
            depth += rho * dz;
        }
        let mut flat = Flat::default();
        sweep_stack(inputs, &mut 100, |_, _, bin| {
            flat.add(&bin);
            Ok(())
        })
        .unwrap();
        for (got, want) in flat.finish().unwrap().iter().zip(expected) {
            assert!((f64::from(*got) - want).abs() < 2e-6, "{got} vs {want}");
        }
    }

    #[test]
    fn overlapping_opaque_group_is_symmetric_and_work_is_bounded() {
        let a = [vol(2., 4., [3., 0., 0., 1.]), vol(2., 4., [0., 6., 0., 1.])];
        let b = [vol(2., 4., [0., 0., 9., 1.])];
        let mut pixels = Vec::new();
        let mut budget = 3;
        sweep(&a, &b, false, &mut budget, |_, _, bin| {
            pixels.push(bin.rgba);
            Ok(())
        })
        .unwrap();
        assert_eq!(pixels, [[1., 2., 3., 1.]]);
        assert!(sweep(&a, &b, false, &mut 2, |_, _, _| Ok(())).is_err());
    }
}
