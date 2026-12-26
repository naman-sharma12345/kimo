//! A direct, independent reference (not a second running-sum implementation).
//! Values in RGB are finite scene-linear light, not display-clamped colors.
use kimo_ec::{Buf, EffectCtx, Image, Params, Value, apply, find};
use kimo_ec::raster::box_blur;

fn pass(src: &Image, r: i64, vertical: bool, repeat: bool) -> Image {
    let mut dst = Image::new(src.width, src.height);
    for y in 0..i64::from(src.height) {
        for x in 0..i64::from(src.width) {
            let mut sum = [0.0f64; 4];
            for i in -r..=r {
                let (sx, sy) = if vertical { (x, y + i) } else { (x + i, y) };
                let q = if repeat { src.get_clamped(sx, sy) } else { src.get(sx, sy) };
                for c in 0..4 { sum[c] += f64::from(q[c]); }
            }
            dst.set(x as u32, y as u32, sum.map(|v| (v / (2 * r + 1) as f64) as f32));
        }
    }
    dst
}

fn fixture(w: u32, h: u32) -> Image {
    let mut img = Image::filled(w, h, [1.0 / 8192.0, -1.0 / 4096.0, 1.0 / 1024.0, 0.5]);
    for (x, y) in [(0, 0), (w / 2, h / 2), (w - 1, h - 1)] {
        img.set(x, y, [65_504.0, -32_752.0, 4080.0, 1.0]);
    }
    img
}

fn assert_pixels(actual: &Image, expect: &Image) {
    assert_eq!((actual.width, actual.height), (expect.width, expect.height));
    assert_eq!(actual.data.len(), expect.data.len());
    for (i, (a, b)) in actual.data.iter().zip(&expect.data).enumerate() {
        for c in 0..4 {
            let err = (a[c] - b[c]).abs();
            // Divide vs multiply by reciprocal may change f32 rounding at a tie.
            assert!(err <= 2.0 * f32::EPSILON * b[c].abs() + 2e-9,
                "pixel {i} channel {c}: {} vs {} (error {err})", a[c], b[c]);
        }
    }
}

fn registered(id: &str, img: Image, args: &[(&str, Value)]) -> Image {
    let params = Params { values: args.iter().map(|(k, v)| ((*k).into(), v.clone())).collect() };
    let ctx = EffectCtx {
        params: &params, layer_size: [img.width.into(), img.height.into()],
        time: 0.0, seed: 1, adjustment: false, env: Default::default(),
    };
    apply(find(id).expect("registered effect"), &ctx, Buf { img, scale: 1.0, offset: [0.0; 2] }).img
}

#[test]
fn box_matches_direct_hdr_oracle_across_edges_axes_and_worker_blocks() {
    // The vertical pass crosses both sides of a parallel block boundary.
    let img = fixture(73, 71);
    for repeat in [false, true] {
        for (rx, ry) in [(3, 0), (0, 3), (2, 4), (80, 0), (0, 78)] {
            let actual = box_blur(&img, rx, ry, 1, repeat);
            let expected = pass(&pass(&img, rx as i64, false, repeat), ry as i64, true, repeat);
            assert_pixels(&actual, &expected);
        }
    }
}

#[test]
fn fast_box_render_reuses_owned_storage_and_keeps_background() {
    let img = fixture(73, 71);
    let expected = pass(&pass(&img, 3, false, true), 3, true, true);
    let input_ptr = img.data.as_ptr();
    let actual = registered("ec.blur.fastbox", img, &[
        ("radius", Value::Scalar(3.0)), ("iterations", Value::Scalar(1.0)), ("repeatEdge", Value::Bool(true)),
    ]);
    // Two non-identity passes: the input is the second pass's output, not a third 4K image.
    assert_eq!(actual.data.as_ptr(), input_ptr);
    assert_pixels(&actual, &expected);
}

#[test]
fn fractional_box_interpolates_both_hdr_radii() {
    let img = fixture(63, 8);
    let mut expected = pass(&img, 2, false, true);
    let upper = pass(&img, 3, false, true);
    for (a, b) in expected.data.iter_mut().zip(upper.data) {
        for c in 0..4 { a[c] += (b[c] - a[c]) * 0.25; }
    }
    let actual = registered("ec.blur.fastbox", img, &[
        ("radius", Value::Scalar(2.25)), ("dimensions", Value::Enum(1)),
        ("iterations", Value::Scalar(1.0)), ("repeatEdge", Value::Bool(true)),
    ]);
    assert_pixels(&actual, &expected);
}

#[test]
fn gaussian_hdr_passes_match_independent_convolutions() {
    let img = fixture(47, 41);
    let mut expected = img.clone();
    // Blurriness 8 -> sigma 4, approximated by boxes of widths 7, 7 and 9 on each axis.
    for vertical in [false, true] {
        for r in [3, 3, 4] { expected = pass(&expected, r, vertical, true); }
    }
    let input_ptr = img.data.as_ptr();
    let actual = registered("ec.blur.gaussian", img, &[
        ("blurriness", Value::Scalar(8.0)), ("repeatEdge", Value::Bool(true)),
    ]);
    assert_eq!(actual.data.as_ptr(), input_ptr);
    assert_pixels(&actual, &expected);
}

#[test]
fn box_preserves_finite_constant_even_if_intermediate_sum_exceeds_f32_max() {
    let img = Image::filled(3, 2, [f32::MAX, -f32::MAX, 42.0, 1.0]);
    assert_eq!(box_blur(&img, 4, 5, 2, true).data, img.data);
}

#[test]
fn fractional_box_interpolates_extreme_finite_colors_without_overflow() {
    let mut img = Image::filled(3, 1, [-f32::MAX, 0.0, 0.0, 1.0]);
    img.set(1, 0, [f32::MAX, 0.0, 0.0, 1.0]);
    let upper = pass(&img, 1, false, true);
    let center = (0.5 * f64::from(f32::MAX) + 0.5 * f64::from(upper.get(1, 0)[0])) as f32;
    let actual = registered("ec.blur.fastbox", img, &[
        ("radius", Value::Scalar(0.5)), ("dimensions", Value::Enum(1)),
        ("iterations", Value::Scalar(1.0)), ("repeatEdge", Value::Bool(true)),
    ]);
    assert!(actual.data.iter().flatten().all(|v| v.is_finite()));
    assert_eq!(actual.get(1, 0)[0], center);
}
