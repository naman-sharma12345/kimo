//! Non-blind Gaussian PSF deconvolution. No color-space conversion is implied: for optical
//! restoration the caller should select a scene-linear working space. Alpha is coverage, not
//! a fourth color to sharpen. The solver is unconstrained so scene-linear negatives survive.
use crate::effects::{Frame, Params};

fn kernel(sigma: f64) -> Vec<f64> {
    if sigma <= 1e-3 { return vec![1.0]; }
    let r = (3.0 * sigma).ceil() as i64;
    let mut taps: Vec<_> = (-r..=r).map(|x| (-0.5 * (x as f64 / sigma).powi(2)).exp()).collect();
    let sum = taps.iter().sum::<f64>();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps
}

// Half-sample-symmetric reflection, unlike edge replication, makes this normalized,
// symmetric convolution H self-adjoint even at the boundary (including one-pixel axes).
fn reflect(i: isize, n: usize) -> usize {
    let n = n as isize;
    let k = i.rem_euclid(2 * n);
    if k < n { k as usize } else { (2 * n - 1 - k) as usize }
}

fn convolve(signal: &mut [f64], scratch: &mut [f64], w: usize, h: usize, kx: &[f64], ky: &[f64]) {
    let rx = kx.len() / 2;
    crate::par::rows_mut(scratch, w, |y, dst| {
        crate::guard::check();
        let src = &signal[y * w..(y + 1) * w];
        if rx == 0 { dst.copy_from_slice(src); return; }
        for (x, out) in dst.iter_mut().enumerate() {
            *out = if x >= rx && x + rx < w {
                src[x-rx..=x+rx].iter().zip(kx).map(|(s, k)| s * k).sum()
            } else {
                kx.iter().enumerate().map(|(j, k)| k * src[reflect(x as isize + j as isize - rx as isize, w)]).sum()
            };
        }
    });
    let ry = ky.len() / 2;
    crate::par::rows_mut(signal, w, |y, dst| {
        crate::guard::check();
        if ry == 0 { dst.copy_from_slice(&scratch[y * w..(y + 1) * w]); return; }
        dst.fill(0.0);
        for (j, wt) in ky.iter().enumerate() {
            let sy = reflect(y as isize + j as isize - ry as isize, h);
            let src = &scratch[sy * w..(sy + 1) * w];
            for (out, s) in dst.iter_mut().zip(src) { *out += wt * s; }
        }
    });
}

fn buffer(n: usize) -> Result<Vec<f64>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| format!("psf_deconvolve work buffer: {e}"))?;
    v.resize(n, 0.0);
    Ok(v)
}

pub(crate) fn apply(params: &Params, strings: &std::collections::BTreeMap<String,String>, f: &mut Frame, t: f64) -> Result<(), String> {
    // Direct dispatch and generic VFX graph nodes can carry parameters not validated by add_effect.
    // The application must never silently ignore a misspelling. Existing wrappers remove their
    // active marker but retain the auxiliary strings when they call this method recursively.
    for key in params.keys() {
        if !["sigma_x","sigma_y","iterations","regularization","amount"].contains(&key.as_str()) {
            return Err(format!("psf_deconvolve unknown parameter {key}"));
        }
    }
    for key in strings.keys() {
        if !["mask_layer","wrapper_gamut","wrapper_transfer","wrapper_reference_white",
            "ocio_config","ocio_working_space","ocio_linear_space","ocio_display_space"].contains(&key.as_str()) {
            return Err(format!("psf_deconvolve unknown string parameter {key}"));
        }
    }
    let param = |key: &str, def: f64, lo: f64, hi: f64| {
        let v = params.get(key).map_or(def, |p| p.at(t));
        if (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("psf_deconvolve {key} must be finite in {lo}..{hi}")) }
    };
    let sx = param("sigma_x", 1.2, 0.0, 8.0)?;
    let sy = param("sigma_y", 1.2, 0.0, 8.0)?;
    let it = param("iterations", 5.0, 1.0, 24.0)?.round() as usize;
    let lambda = param("regularization", 0.03, 0.0, 1.0)?;
    let mix = param("amount", 1.0, 0.0, 1.0)?;
    let (w, h) = (f.w, f.h);
    let n = w.checked_mul(h).ok_or("psf_deconvolve frame size overflow")?;
    if n.checked_mul(4) != Some(f.d.len()) { return Err("psf_deconvolve invalid RGBA frame".into()); }
    if mix == 0.0 || n == 0 || (sx <= 1e-3 && sy <= 1e-3) { return Ok(()); }
    if n as u64 > crate::resource_limits::current().max_pixels { return Err("psf_deconvolve exceeds max_pixels".into()); }
    if !f.d.iter().all(|v| v.is_finite()) { return Err("psf_deconvolve requires finite input".into()); }
    // Four scalar work planes, reused across all channels and iterations (32 bytes/pixel).
    crate::resource_limits::reserve(n.checked_mul(32).ok_or("psf_deconvolve scratch size overflow")?)?;
    let (kx, ky) = (kernel(sx), kernel(sy));
    let (mut coverage, mut x, mut work, mut scratch) = (buffer(n)?, buffer(n)?, buffer(n)?, buffer(n)?);
    let a = |p: &[f32]| f64::from(p[3].clamp(0.0, 1.0));
    for (d, p) in coverage.iter_mut().zip(f.d.chunks_exact(4)) { *d = a(p); }
    convolve(&mut coverage, &mut scratch, w, h, &kx, &ky);

    // Model Bx = H(alpha*x)/d, d=H(alpha). In visible straight-color coordinates the
    // coverage-weighted residual gradient is H(alpha*(y-Bx)). This is preconditioned
    // least squares with data weight alpha*d and diagonal preconditioner 1/alpha.
    // H preserves constants, so the nonnegative update operator H diag(alpha) B has
    // row sums <=1. Shrinking the step by 1/(1+lambda) accounts for the ridge toward y.
    let step = 1.0 / (1.0 + lambda);
    for c in 0..3 {
        for (xi, p) in x.iter_mut().zip(f.d.chunks_exact(4)) { *xi = f64::from(p[c]); }
        for _ in 0..it {
            for ((o, xi), p) in work.iter_mut().zip(&x).zip(f.d.chunks_exact(4)) { *o = a(p) * xi; }
            convolve(&mut work, &mut scratch, w, h, &kx, &ky);
            for ((v, &d), p) in work.iter_mut().zip(&coverage).zip(f.d.chunks_exact(4)) {
                *v = if d > 0.0 { a(p) * (f64::from(p[c]) - *v / d) } else { 0.0 };
            }
            convolve(&mut work, &mut scratch, w, h, &kx, &ky);
            for ((xi, &update), p) in x.iter_mut().zip(&work).zip(f.d.chunks_exact(4)) {
                if a(p) > 0.0 { *xi += step * (update - lambda * (*xi - f64::from(p[c]))); }
            }
        }
        for (&xi, p) in x.iter().zip(f.d.chunks_exact_mut(4)) {
            if a(p) > 0.0 {
                let y = f64::from(p[c]);
                p[c] = (y + mix * (xi - y)).clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32;
            }
        }
    }
    Ok(())
}
