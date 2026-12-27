//! Explicit visible bilinear donor samples and deterministic whole-RGB medoid.
//! No inpainting, extrapolation, alpha-as-color, or per-channel median fusion.
use crate::{
    effects::Frame,
    guard, resource_limits,
    trackmath::{apply, H3},
};

pub(super) struct Donor {
    pub(super) frame: usize,
    pub(super) image: Frame,
    pub(super) visible: Vec<u8>,
    pub(super) target_to_donor: H3,
    pub(super) donor_to_reference: H3,
}
pub(super) struct Stats {
    pub(super) selected: usize,
    pub(super) collar: usize,
    pub(super) min_visible: usize,
    pub(super) max_pair_disagreement: f64,
    pub(super) max_collar_disagreement: f64,
    pub(super) chosen: Vec<usize>,
}
const MAX_SELECTED: usize = 524_288;
const MAX_EVALUATED: usize = 1_048_576;

fn spread(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0., f64::max)
}
fn opaque(p: &[f32]) -> bool {
    p.len() == 4 && p[3] == 1. && p[..3].iter().all(|v| v.is_finite())
}
fn registered(image: &Frame, w: usize, h: usize) -> Result<(), String> {
    if image.w != w
        || image.h != h
        || image.d.len()
            != w.checked_mul(h)
                .and_then(|n| n.checked_mul(4))
                .ok_or("donor size overflow")?
    {
        return Err("donor plate requires exact matching full RGBA rasters".into());
    }
    for (i, p) in image.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            guard::check();
        }
        if !opaque(p) {
            return Err(format!("donor plate requires finite scene-linear RGB and exactly opaque source pixels; invalid at {i}"));
        }
    }
    Ok(())
}
fn sample(d: &Donor, q: &[(f64, f64); 4], x: usize, y: usize) -> Option<[f64; 3]> {
    let (w, h) = (d.image.w, d.image.h);
    // KLT/H_px works in integer sample-center coordinates.
    let (u, v) = apply(&d.target_to_donor, (x as f64, y as f64))?;
    if !(0. ..=(w - 1) as f64).contains(&u) || !(0. ..=(h - 1) as f64).contains(&v) {
        return None;
    }
    let i = u.floor() as usize;
    let j = v.floor() as usize;
    let fx = u - i as f64;
    let fy = v - j as f64;
    let mut rgb = [0.; 3];
    for (xx, wx) in [(i, 1. - fx), (i + 1, fx)] {
        for (yy, wy) in [(j, 1. - fy), (j + 1, fy)] {
            // Every nonzero-weight sample must be both in-raster and explicitly
            // visible. Never renormalize a partially occluded interpolation.
            let k = wx * wy;
            if wx == 0. || wy == 0. {
                continue;
            }
            if xx >= w
                || yy >= h
                || d.visible[yy * w + xx] != 1
                || !footprint_inside(q, &d.donor_to_reference, xx, yy)
            {
                return None;
            }
            let p = &d.image.d[(yy * w + xx) * 4..][..4];
            for c in 0..3 {
                rgb[c] += k * f64::from(p[c]);
            }
        }
    }
    if rgb
        .iter()
        .any(|v| !v.is_finite() || v.abs() > f64::from(f32::MAX))
    {
        return None;
    }
    Some(rgb)
}
fn in_plane(q: &[(f64, f64); 4], p: (f64, f64)) -> bool {
    (0..4).all(|i| {
        let a = q[i];
        let b = q[(i + 1) % 4];
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) >= 0.
    })
}
fn footprint_inside(q: &[(f64, f64); 4], target_to_reference: &H3, x: usize, y: usize) -> bool {
    let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
    // A projective denominator is affine over a cell. Certify that none of
    // the four corners approaches a pole and that their signs agree.
    let den = corners.map(|(dx, dy)| {
        target_to_reference[2][0] * (x as f64 + dx)
            + target_to_reference[2][1] * (y as f64 + dy)
            + target_to_reference[2][2]
    });
    if den
        .iter()
        .any(|z| !z.is_finite() || z.abs() < 1e-10 || z.signum() != den[0].signum())
    {
        return false;
    }
    corners.into_iter().all(|(dx, dy)| {
        apply(target_to_reference, (x as f64 + dx, y as f64 + dy)).is_some_and(|p| in_plane(q, p))
    })
}
pub(super) fn assemble(
    target: Frame,
    region: &[u8],
    donors: &[Donor],
    q: &[(f64, f64); 4],
    target_to_reference: &H3,
    min_visible: usize,
    max_disagreement: f64,
) -> Result<(Frame, Stats), String> {
    let (w, h) = (target.w, target.h);
    let n = w.checked_mul(h).ok_or("donor plate size overflow")?;
    if w < 3
        || h < 3
        || n as u64 > resource_limits::current().max_pixels
        || region.len() != n
        || region.iter().any(|x| *x > 1)
        || !(2..=8).contains(&donors.len())
        || !(2..=donors.len()).contains(&min_visible)
        || !max_disagreement.is_finite()
        || max_disagreement <= 0.
        || max_disagreement > 16.
    {
        return Err("invalid donor plate region/quorum/disagreement profile".into());
    }
    registered(&target, w, h)?;
    for (i, d) in donors.iter().enumerate() {
        registered(&d.image, w, h)?;
        if d.visible.len() != n
            || d.visible.iter().any(|v| *v > 1)
            || donors[..i].iter().any(|a| a.frame == d.frame)
        {
            return Err(
                "donors require distinct frame indices and exact binary visibility rasters".into(),
            );
        }
    }
    // Let the one-pixel 8-neighbor collar certify alignment to existing
    // target pixels, never replace them. A selected region cannot touch the
    // canvas edge and thereby bypass its independent collar.
    resource_limits::reserve(n)?;
    let mut required = vec![0u8; n];
    let mut selected = 0;
    for (i, &v) in region.iter().enumerate() {
        if i % 65536 == 0 {
            guard::check()
        }
        if v == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
            return Err(
                "donor plate selected region must leave an explicit one-pixel collar".into(),
            );
        }
        selected += 1;
        if selected > MAX_SELECTED {
            return Err("donor plate selected area exceeds 524288 pixels".into());
        }
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                required[yy * w + xx] = 1;
            }
        }
    }
    let total = required.iter().filter(|&&v| v == 1).count();
    if selected == 0 || total > MAX_EVALUATED {
        return Err("donor plate requires a nonempty bounded region and collar".into());
    }
    let mut stats = Stats {
        selected,
        collar: total - selected,
        min_visible: donors.len(),
        max_pair_disagreement: 0.,
        max_collar_disagreement: 0.,
        chosen: vec![0; donors.len()],
    };
    // Own the original frame and modify only selected pixels. No output
    // exists on disk until *every* coverage and agreement check has passed.
    let mut out = target;
    for (i, required) in required.into_iter().enumerate() {
        if i % 256 == 0 {
            guard::check()
        }
        if required == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        if !footprint_inside(q, target_to_reference, x, y) {
            return Err(format!("donor plate pixel footprint ({x},{y}) outside the reviewed measured reference plane"));
        }
        let mut rgb = [[0.; 3]; 8];
        let mut slots = [0usize; 8];
        let mut k = 0;
        for (j, d) in donors.iter().enumerate() {
            if let Some(v) = sample(d, q, x, y) {
                rgb[k] = v;
                slots[k] = j;
                k += 1;
            }
        }
        if k < min_visible {
            return Err(format!("donor plate insufficient visible donor coverage at ({x},{y}): {k} < {min_visible}; no invented fill"));
        }
        stats.min_visible = stats.min_visible.min(k);
        let mut costs = [0.; 8];
        for a in 0..k {
            for b in a + 1..k {
                let v = spread(rgb[a], rgb[b]);
                stats.max_pair_disagreement = stats.max_pair_disagreement.max(v);
                if v > max_disagreement {
                    return Err(format!("donor plate visible RGB disagreement at ({x},{y}): {v:.6} > {max_disagreement:.6}"));
                }
                let l1 = (0..3).map(|c| (rgb[a][c] - rgb[b][c]).abs()).sum::<f64>();
                costs[a] += l1;
                costs[b] += l1;
            }
        }
        let dst = &mut out.d[i * 4..i * 4 + 4];
        if region[i] == 0 {
            let t = [f64::from(dst[0]), f64::from(dst[1]), f64::from(dst[2])];
            for v in &rgb[..k] {
                let d = spread(t, *v);
                stats.max_collar_disagreement = stats.max_collar_disagreement.max(d);
                if d > max_disagreement {
                    return Err(format!("donor plate original-target collar disagreement at ({x},{y}): {d:.6} > {max_disagreement:.6}"));
                }
            }
        } else {
            // Stable tie break by source frame ordinal, not caller's donor
            // order. RGB comes from one mapped physical donor sample.
            let j = (0..k)
                .min_by(|&a, &b| {
                    costs[a]
                        .total_cmp(&costs[b])
                        .then_with(|| donors[slots[a]].frame.cmp(&donors[slots[b]].frame))
                })
                .unwrap();
            for c in 0..3 {
                dst[c] = rgb[j][c] as f32;
            }
            stats.chosen[slots[j]] += 1;
        }
    }
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trackmath::IDENT;
    const W: usize = 32;
    const H: usize = 28;
    const Q: [(f64, f64); 4] = [(2., 2.), (29., 2.), (29., 25.), (2., 25.)];
    fn color(x: f64, y: f64) -> [f32; 4] {
        [
            (x / 32. + y / 16. - 1.) as f32,
            (2. + x / 16. - y / 32.) as f32,
            (-x / 32. + y / 8.) as f32,
            1.,
        ]
    }
    fn image(dx: f64, dy: f64) -> Frame {
        let mut f = Frame::try_new(W, H).unwrap();
        for y in 0..H {
            for x in 0..W {
                f.d[(y * W + x) * 4..][..4].copy_from_slice(&color(x as f64 - dx, y as f64 - dy));
            }
        }
        f
    }
    fn shift(x: f64, y: f64) -> H3 {
        [[1., 0., x], [0., 1., y], [0., 0., 1.]]
    }
    fn donor(frame: usize, dx: f64, dy: f64) -> Donor {
        Donor {
            frame,
            image: image(dx, dy),
            visible: vec![1; W * H],
            target_to_donor: shift(dx, dy),
            donor_to_reference: shift(-dx, -dy),
        }
    }
    fn region() -> Vec<u8> {
        let mut m = vec![0; W * H];
        for y in 10..18 {
            for x in 10..20 {
                m[y * W + x] = 1;
            }
        }
        m
    }
    fn damage(mut f: Frame, m: &[u8]) -> Frame {
        for (i, &v) in m.iter().enumerate() {
            if v == 1 {
                f.d[i * 4..][..4].copy_from_slice(&[9., -9., 8., 1.]);
            }
        }
        f
    }
    #[test]
    fn incomplete_visible_donors_restore_exact_signed_hdr_and_unchanged_complement() {
        let m = region();
        let clean = image(0., 0.);
        let mut ds = [donor(1, 1., 2.), donor(2, -2., 1.), donor(3, 2., -1.)];
        // Each donor is truly incomplete within a *different* selected stripe;
        // at every cell, at least two physically visible pictures remain.
        for (j, (dx, dy)) in [(1, 2), (-2, 1), (2, -1)].into_iter().enumerate() {
            for y in 10..18 {
                for x in 10..20 {
                    if (x - 10) % 3 == j {
                        let i = (y as isize + dy) as usize * W + (x as isize + dx) as usize;
                        ds[j].visible[i] = 0;
                        ds[j].image.d[i * 4..][..4].copy_from_slice(&[-400., 100., -99., 1.]);
                    }
                }
            }
        }
        let (f, stats) =
            assemble(damage(image(0., 0.), &m), &m, &ds, &Q, &IDENT, 2, 0.00001).unwrap();
        assert_eq!(f.d, clean.d);
        assert_eq!(stats.selected, 80);
        assert_eq!(stats.collar, 40);
        assert_eq!(stats.min_visible, 2);
        assert_eq!(stats.max_pair_disagreement, 0.);
        assert_eq!(stats.max_collar_disagreement, 0.);
        assert_eq!(stats.chosen.iter().sum::<usize>(), 80);
        ds.reverse();
        let (g, _) = assemble(damage(image(0., 0.), &m), &m, &ds, &Q, &IDENT, 2, 0.00001).unwrap();
        assert_eq!(f.d, g.d);
    }
    #[test]
    fn partial_footprints_never_renormalize_and_all_agreement_gates_refuse() {
        let mut m = vec![0; W * H];
        let i = 14 * W + 14;
        m[i] = 1;
        let mut ds = [
            donor(5, 0.25, 0.75),
            donor(2, -0.5, 0.25),
            donor(3, 0.5, -0.25),
        ];
        // One nonzero-weight tap is visibly occluded; reject the entire sample.
        ds[0].visible[15 * W + 15] = 0;
        assert!(sample(&ds[0], &Q, 14, 14).is_none());
        assert_eq!(
            sample(&ds[1], &Q, 14, 14).unwrap(),
            [
                color(14., 14.)[0] as f64,
                color(14., 14.)[1] as f64,
                color(14., 14.)[2] as f64
            ]
        );
        let (f, _) = assemble(damage(image(0., 0.), &m), &m, &ds, &Q, &IDENT, 2, 0.00001).unwrap();
        assert_eq!(f.d, image(0., 0.).d);
        ds[1].visible[14 * W + 13] = 0;
        assert!(
            assemble(damage(image(0., 0.), &m), &m, &ds, &Q, &IDENT, 2, 0.00001)
                .err()
                .unwrap()
                .contains("insufficient")
        );
        ds[1].visible.fill(1);
        ds[1].image.d[(14 * W + 13) * 4] += 10.;
        assert!(
            assemble(damage(image(0., 0.), &m), &m, &ds, &Q, &IDENT, 2, 0.00001)
                .err()
                .unwrap()
                .contains("disagreement")
        );
        ds[1] = donor(2, -0.5, 0.25);
        let mut bad = damage(image(0., 0.), &m);
        bad.d[(13 * W + 13) * 4] += 1.;
        assert!(assemble(bad, &m, &ds, &Q, &IDENT, 2, 0.00001)
            .err()
            .unwrap()
            .contains("collar disagreement"));
        let mut outside = m.clone();
        outside[W + 1] = 1;
        assert!(assemble(
            damage(image(0., 0.), &outside),
            &outside,
            &ds,
            &Q,
            &IDENT,
            2,
            0.00001
        )
        .err()
        .unwrap()
        .contains("outside"));
    }
}
