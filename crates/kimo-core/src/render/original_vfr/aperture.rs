//! Explicit source-aperture -> record aperture mapping for reviewed original
//! native media. Spatial filtering happens only after the exact source word
//! and clock proof, on the signed working-linear raster. The crop bounds the
//! reconstructed RGB texels (the native chroma reconstruction has already
//! happened on its original sample lattice).
use serde::{Deserialize, Serialize};

const MAX_DIM: usize = 4096;
const MAX_MAGNIFICATION: u64 = 4;
const MAX_FRAME_TAPS: usize = 640_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Filter {
    PixelArea,
    Lanczos3Magnify,
}

/// Rectangles are [left, top, width, height] in integer pixel EDGE
/// coordinates. Canvas is [width, height]. No implicit centre/fit, stretch,
/// output aspect inference, or source metadata rewrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reformat {
    pub canvas: [u32; 2],
    pub source_rect: [u32; 4],
    pub destination_rect: [u32; 4],
    pub filter: Filter,
}

fn rect_inside([x, y, w, h]: [u32; 4], width: u32, height: u32) -> bool {
    w > 0
        && h > 0
        && x.checked_add(w).is_some_and(|end| end <= width)
        && y.checked_add(h).is_some_and(|end| end <= height)
}

impl Reformat {
    pub(super) fn validate(self, width: u32, height: u32) -> Result<(), String> {
        let [cw, ch] = self.canvas;
        if cw == 0
            || ch == 0
            || cw as usize > MAX_DIM
            || ch as usize > MAX_DIM
            || width == 0
            || height == 0
            || width as usize > MAX_DIM
            || height as usize > MAX_DIM
        {
            return Err("native aperture reformat requires bounded nonzero source and record canvas dimensions <=4096".into());
        }
        if !rect_inside(self.source_rect, width, height)
            || !rect_inside(self.destination_rect, cw, ch)
        {
            return Err("native aperture rectangle must be nonempty and entirely inside its source or record raster".into());
        }
        let [_, _, sw, sh] = self.source_rect.map(u64::from);
        let [_, _, dw, dh] = self.destination_rect.map(u64::from);
        if sw * dh != sh * dw {
            return Err("native aperture requires exact square-pixel source/destination aspect; no implicit squeeze or stretch".into());
        }
        match self.filter {
            Filter::PixelArea if dw <= sw => {}
            Filter::Lanczos3Magnify if dw > sw && dw <= MAX_MAGNIFICATION * sw => {}
            Filter::PixelArea => {
                return Err("pixel_area aperture admits only unity or downsampling; explicitly select lanczos3_magnify for bounded enlargement".into())
            }
            Filter::Lanczos3Magnify => {
                return Err("lanczos3_magnify aperture requires enlargement >1 and <=4; use pixel_area for unity/shrink".into())
            }
        }
        Ok(())
    }

    /// Output frame (temporary, before it enters the window), checked row
    /// accumulators and axis tables. Native converter scratch is separate.
    pub(super) fn scratch_bytes(self, width: u32, height: u32) -> Result<usize, String> {
        self.validate(width, height)?;
        let [cw, ch] = self.canvas.map(|n| n as usize);
        let [_, _, sw, sh] = self.source_rect.map(|n| n as usize);
        let [_, _, dw, dh] = self.destination_rect.map(|n| n as usize);
        // For area overlap, each axis crosses at most source+destination
        // cell boundaries; for Lanczos there are six contributors per cell.
        let taps = match self.filter {
            Filter::PixelArea => sw + sh + dw + dh,
            Filter::Lanczos3Magnify => 6 * (dw + dh),
        };
        cw.checked_mul(ch)
            .and_then(|n| n.checked_mul(16))
            .and_then(|n| n.checked_add(dw.checked_mul(24)?))
            .and_then(|n| n.checked_add((dw + dh).checked_mul(std::mem::size_of::<Vec<Tap>>())?))
            .and_then(|n| n.checked_add(taps.checked_mul(std::mem::size_of::<Tap>())?))
            .ok_or("native aperture scratch accounting overflow".into())
    }
}

type Tap = (usize, f64);
type Axis = Vec<Vec<Tap>>;

fn sinc(x: f64) -> f64 {
    if x == 0. {
        1.
    } else {
        let t = std::f64::consts::PI * x;
        t.sin() / t
    }
}

fn axis(source: usize, dest: usize, filter: Filter) -> Result<Axis, String> {
    let mut out = Vec::new();
    out.try_reserve_exact(dest)
        .map_err(|_| "native aperture axis allocation refused")?;
    for j in 0..dest {
        let mut taps = Vec::new();
        if filter == Filter::PixelArea {
            // Destination footprint [j*S/D,(j+1)*S/D). Intersection
            // numerators here are exact integers in units of 1/D source
            // texel. The total weight numerator must equal S, not D.
            let lo = j * source;
            let hi = (j + 1) * source;
            let first = lo / dest;
            let end = hi.div_ceil(dest);
            taps.try_reserve_exact(end - first)
                .map_err(|_| "native aperture area allocation refused")?;
            let mut sum = 0;
            for i in first..end {
                let overlap = hi.min((i + 1) * dest) - lo.max(i * dest);
                if overlap == 0 || i >= source {
                    return Err("native aperture overlap inventory invalid".into());
                }
                sum += overlap;
                taps.push((i, overlap as f64 / source as f64));
            }
            if sum != source {
                return Err(
                    "native aperture area weights do not cover exact destination footprint".into(),
                );
            }
        } else {
            // Explicit magnification: centre-sited separable Lanczos3,
            // normalized, with all edge replication strictly inside crop.
            let center = (j as f64 + 0.5) * source as f64 / dest as f64 - 0.5;
            let base = center.floor() as isize;
            taps.try_reserve_exact(6)
                .map_err(|_| "native aperture reconstruction allocation refused")?;
            for k in -2..=3 {
                let i = base + k;
                let d = center - i as f64;
                let w = if d.abs() < 3. {
                    sinc(d) * sinc(d / 3.)
                } else {
                    0.
                };
                if w != 0. {
                    taps.push((i.clamp(0, source as isize - 1) as usize, w));
                }
            }
            let sum: f64 = taps.iter().map(|v| v.1).sum();
            if !sum.is_finite() || sum <= 0. {
                return Err("native aperture reconstruction normalization invalid".into());
            }
            for v in &mut taps {
                v.1 /= sum;
            }
        }
        out.push(taps);
    }
    Ok(out)
}

pub(super) struct Mapper {
    spec: Reformat,
    source_size: [usize; 2],
    xs: Axis,
    ys: Axis,
    row: Vec<[f64; 3]>,
}

impl Mapper {
    pub(super) fn new(spec: Reformat, w: u32, h: u32) -> Result<Self, String> {
        spec.validate(w, h)?;
        let [_, _, sw, sh] = spec.source_rect.map(|n| n as usize);
        let [_, _, dw, dh] = spec.destination_rect.map(|n| n as usize);
        let xs = axis(sw, dw, spec.filter)?;
        let ys = axis(sh, dh, spec.filter)?;
        let xt: usize = xs.iter().map(Vec::len).sum();
        let yt: usize = ys.iter().map(Vec::len).sum();
        if xt.checked_mul(yt).is_none_or(|v| v > MAX_FRAME_TAPS) {
            return Err("native aperture reconstruction exceeds bounded per-frame tap work".into());
        }
        let mut row = Vec::new();
        row.try_reserve_exact(dw)
            .map_err(|_| "native aperture row allocation refused")?;
        row.resize(dw, [0.; 3]);
        Ok(Self {
            spec,
            source_size: [w as usize, h as usize],
            xs,
            ys,
            row,
        })
    }

    pub(super) fn apply(&mut self, source: &[f32]) -> Result<Vec<f32>, String> {
        let [w, h] = self.source_size;
        let [sx, sy, sw, sh] = self.spec.source_rect.map(|n| n as usize);
        let [tx, ty, dw, dh] = self.spec.destination_rect.map(|n| n as usize);
        let [cw, ch] = self.spec.canvas.map(|n| n as usize);
        if source.len() != w * h * 4 {
            return Err("native aperture source frame is incomplete".into());
        }
        // The sole input is the admitted opaque native YUV->linear converter,
        // not an arbitrary RGBA frame, premultiplication mode, or matte.
        if source
            .chunks_exact(4)
            .any(|p| p[3] != 1. || !p[..3].iter().all(|v| v.is_finite()))
        {
            return Err(
                "native aperture requires finite opaque source working-linear texels".into(),
            );
        }
        let n = cw * ch * 4; // validated <=4096^2
        let mut out = Vec::new();
        out.try_reserve_exact(n)
            .map_err(|_| "native aperture record frame allocation refused")?;
        out.resize(n, 0f32);
        if sw == dw && sh == dh {
            // Pure integer optical extraction/placement preserves even the
            // exact source FLOAT32 words. The exterior stays transparent zero.
            for y in 0..dh {
                crate::guard::check();
                let src = ((sy + y) * w + sx) * 4;
                let dst = ((ty + y) * cw + tx) * 4;
                out[dst..dst + dw * 4].copy_from_slice(&source[src..src + dw * 4]);
            }
            return Ok(out);
        }

        for (dy, yt) in self.ys.iter().enumerate() {
            crate::guard::check();
            self.row.fill([0.; 3]);
            for &(iy, wy) in yt {
                let line = ((sy + iy) * w + sx) * 4;
                for (dx, xt) in self.xs.iter().enumerate() {
                    let mut sum = [0f64; 3];
                    for &(ix, wx) in xt {
                        let at = line + ix * 4;
                        for k in 0..3 {
                            sum[k] += f64::from(source[at + k]) * wx;
                        }
                    }
                    for k in 0..3 {
                        self.row[dx][k] += sum[k] * wy;
                    }
                }
            }
            // FLOAT64 both axes, one final FLOAT32 store. Do not quantize,
            // clamp signed RGB, soften the optical edge, or import a tap
            // from outside the explicitly cropped reconstructed raster.
            let start = ((ty + dy) * cw + tx) * 4;
            for (dx, v) in self.row.iter().enumerate() {
                if v.iter()
                    .any(|v| !v.is_finite() || v.abs() > f64::from(f32::MAX))
                {
                    return Err("native aperture reconstructed RGB exceeds finite FLOAT32".into());
                }
                let at = start + dx * 4;
                out[at..at + 4].copy_from_slice(&[v[0] as f32, v[1] as f32, v[2] as f32, 1.]);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(w: usize, h: usize, fill: [f32; 4]) -> Vec<f32> {
        fill.repeat(w * h)
    }

    #[test]
    fn aperture_exact_partial_pixel_area_and_signed_crop_exterior() {
        let spec = Reformat {
            canvas: [4, 4],
            source_rect: [1, 1, 3, 3],
            destination_rect: [1, 1, 2, 2],
            filter: Filter::PixelArea,
        };
        let mut src = raster(5, 5, [10000., -10000., 3000., 1.]);
        // Separable nonuniform piecewise-constant field. In the first 1.5
        // pixel footprint the weights are 2/3 and 1/3; last are 1/3,2/3.
        for y in 0..3 {
            for x in 0..3 {
                let v = [0., 3., 9.][x] + [0., 6., 18.][y];
                let i = ((y + 1) * 5 + x + 1) * 4;
                src[i..i + 4].copy_from_slice(&[v, -v, 2. * v, 1.]);
            }
        }
        let mut m = Mapper::new(spec, 5, 5).unwrap();
        let got = m.apply(&src).unwrap();
        let mut want = raster(4, 4, [0.; 4]);
        for (x, y, v) in [(1, 1, 3.), (2, 1, 9.), (1, 2, 15.), (2, 2, 21.)] {
            want[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].copy_from_slice(&[v, -v, 2. * v, 1.]);
        }
        assert_eq!(got, want);
        // Mutating every texel outside the aperture cannot affect a single
        // output bit in this reconstructed-raster optical crop.
        for y in 0..5 {
            for x in 0..5 {
                if !(1..4).contains(&x) || !(1..4).contains(&y) {
                    src[(y * 5 + x) * 4] = -9900.;
                }
            }
        }
        assert_eq!(m.apply(&src).unwrap(), got);
    }

    #[test]
    fn aperture_magnification_is_explicit_bounded_crop_isolated_and_constant() {
        let spec = Reformat {
            canvas: [9, 8],
            source_rect: [1, 1, 2, 2],
            destination_rect: [2, 1, 6, 6],
            filter: Filter::Lanczos3Magnify,
        };
        let mut src = raster(4, 4, [3200., 1700., 5000., 1.]);
        for y in 1..3 {
            for x in 1..3 {
                src[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].copy_from_slice(&[-3., 0.125, 12., 1.]);
            }
        }
        let out = Mapper::new(spec, 4, 4).unwrap().apply(&src).unwrap();
        for y in 0..8 {
            for x in 0..9 {
                let p = &out[(y * 9 + x) * 4..(y * 9 + x) * 4 + 4];
                if (2..8).contains(&x) && (1..7).contains(&y) {
                    assert_eq!(p, &[-3., 0.125, 12., 1.]);
                } else {
                    assert_eq!(p, &[0.; 4]);
                }
            }
        }
        let mut bad = spec;
        bad.filter = Filter::PixelArea;
        assert!(bad.validate(4, 4).is_err());
        bad = spec;
        bad.destination_rect = [0, 0, 5, 6];
        assert!(bad.validate(4, 4).is_err());
        bad = spec;
        bad.source_rect[0] = u32::MAX;
        assert!(bad.validate(4, 4).is_err());
        bad = spec;
        bad.destination_rect = [0, 0, 10, 10];
        bad.canvas = [12, 12];
        assert!(bad.validate(4, 4).is_err());
    }
}
