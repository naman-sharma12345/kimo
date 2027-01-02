//! Reviewed native 8-bit/10-bit BT.709 limited-range left-sited planar YUV.
//! Native code words are already content/ordinal verified by the caller.
//! Interpolate chroma in the encoded domain at its actual sample centers,
//! then apply the signed inverse BT.709 OETF and working-gamut transform.
//! No intermediate unsigned RGB, clamp, implicit transfer or display map.
use super::{Layout, SourceColor};
use crate::color::managed as color;

const TAPS: usize = 6;
// Normalized Lanczos3, x = phase - k, k in -2..=3, support |x| < 3.
// Fixed phases avoid hot-loop trigonometry. Exact cosited phase is a delta;
// the 3/4 phase is the reflection of the 1/4 phase.
const ZERO: [f64; TAPS] = [0., 0., 1., 0., 0., 0.];
const QUARTER: [f64; TAPS] = [
    0.030112285361897657,
    -0.1332746355359615,
    0.89277077408532735,
    0.27101056825707892,
    -0.067997263028551816,
    0.0073782708602093353,
];
const HALF: [f64; TAPS] = [
    0.024456521739130432,
    -0.1358695652173913,
    0.61141304347826086,
    0.61141304347826086,
    -0.1358695652173913,
    0.024456521739130432,
];
const THREE_QUARTERS: [f64; TAPS] = [
    QUARTER[5], QUARTER[4], QUARTER[3], QUARTER[2], QUARTER[1], QUARTER[0],
];
#[derive(Clone, Copy)]
struct Tap {
    at: [usize; TAPS],
    weight: &'static [f64; TAPS],
}
fn tap(base: i64, extent: usize, weight: &'static [f64; TAPS]) -> Tap {
    Tap {
        at: std::array::from_fn(|k| (base + k as i64 - 2).clamp(0, extent as i64 - 1) as usize),
        weight,
    }
}
fn product(w: usize, h: usize) -> Result<usize, String> {
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || w > 4096 || h > 4096 {
        return Err("managed native VFR requires bounded even native 4:2:0 canvas".into());
    }
    w.checked_mul(h)
        .ok_or_else(|| "managed native VFR canvas size overflow".into())
}
/// Owned converter scratch: two horizontal chroma planes, interpolation
/// coordinate tables, one working float frame and the decoder's raw frame
/// spools. The result window allocation is separately accounted by caller.
pub(super) fn scratch_bytes(w: usize, h: usize, layout: Layout) -> Result<usize, String> {
    let n = product(w, h)?;
    n.checked_mul(if layout.highbit() { 64 } else { 32 })
        .and_then(|v| v.checked_add((w + h).checked_mul(std::mem::size_of::<Tap>())?))
        .ok_or_else(|| "managed native VFR scratch bound overflow".into())
}
pub(super) struct Converter {
    w: usize,
    h: usize,
    xs: Vec<Tap>,
    ys: Vec<Tap>,
    horizontal: Vec<[f64; 2]>,
    matrix: color::Mat,
    layout: Layout,
    source_color: SourceColor,
}
impl Converter {
    #[cfg(test)]
    pub(super) fn new(w: usize, h: usize, working_gamut: usize) -> Result<Self, String> {
        Self::new_layout(w, h, working_gamut, Layout::Yuv420p)
    }
    #[cfg(test)]
    pub(super) fn new_layout(
        w: usize,
        h: usize,
        working_gamut: usize,
        layout: Layout,
    ) -> Result<Self, String> {
        Self::new_profile(w, h, working_gamut, layout, SourceColor::Bt709Sdr)
    }
    pub(super) fn new_profile(
        w: usize,
        h: usize,
        working_gamut: usize,
        layout: Layout,
        source_color: SourceColor,
    ) -> Result<Self, String> {
        product(w, h)?;
        if source_color.hlg() && !layout.highbit() {
            return Err("explicit native HLG converter requires 10-bit planar layout".into());
        }
        if ![0, 3].contains(&working_gamut) {
            return Err("managed native VFR working gamut must be Rec.709 or ACEScg".into());
        }
        let (mut xs, mut ys, mut horizontal) = (Vec::new(), Vec::new(), Vec::new());
        xs.try_reserve_exact(w)
            .map_err(|_| "managed native VFR horizontal coordinate allocation refused")?;
        ys.try_reserve_exact(h)
            .map_err(|_| "managed native VFR vertical coordinate allocation refused")?;
        let chroma_rows = layout.chroma_rows(h);
        horizontal
            .try_reserve_exact(w * chroma_rows)
            .map_err(|_| "managed native VFR chroma scratch allocation refused")?;
        // Chroma location 'left' is horizontally cosited, vertically
        // centered between the two luma rows. In luma-centered coordinates:
        // x_chroma = x/2, y_chroma = (y-0.5)/2.
        for x in 0..w {
            xs.push(tap(
                (x / 2) as i64,
                w / 2,
                if x % 2 == 0 { &ZERO } else { &HALF },
            ));
        }
        if !layout.is_422() {
            for y in 0..h {
                ys.push(if y % 2 == 0 {
                    tap((y / 2) as i64 - 1, h / 2, &THREE_QUARTERS)
                } else {
                    tap((y / 2) as i64, h / 2, &QUARTER)
                });
            }
        }
        horizontal.resize(w * chroma_rows, [0.; 2]);
        Ok(Self {
            w,
            h,
            xs,
            ys,
            horizontal,
            matrix: color::conversion(source_color.gamut(), working_gamut),
            layout,
            source_color,
        })
    }
    /// Complete straight opaque working-linear RGBA. Signed and >1 values
    /// are intentional, including legal-range video excursions and chroma
    /// reconstruction overshoots. Numeric source white is not measured nits.
    pub(super) fn decode(&mut self, raw: &[u8]) -> Result<Vec<f32>, String> {
        let n = product(self.w, self.h)?;
        let layout = self.layout;
        if raw.len() != layout.frame_bytes(self.w, self.h)? {
            return Err("incomplete managed native planar YUV words".into());
        }
        layout.validate_words(raw)?;
        let word = layout.bytes_per_word();
        let (y, uv) = raw.split_at(n * word);
        let cw = self.w / 2;
        let ch = layout.chroma_rows(self.h);
        let (cb, cr) = uv.split_at(cw * ch * word);
        for cy in 0..ch {
            crate::guard::check();
            let row = cy * cw;
            for (x, a) in self.xs.iter().enumerate() {
                let mut uv = [0.; 2];
                for k in 0..TAPS {
                    let src = row + a.at[k];
                    uv[0] += layout.chroma(cb, src) * a.weight[k];
                    uv[1] += layout.chroma(cr, src) * a.weight[k];
                }
                self.horizontal[cy * self.w + x] = uv;
            }
        }
        let mut out = Vec::new();
        out.try_reserve_exact(
            n.checked_mul(4)
                .ok_or("managed native VFR frame overflow")?,
        )
        .map_err(|_| "managed native VFR working frame allocation refused")?;
        for ly in 0..self.h {
            crate::guard::check();
            for x in 0..self.w {
                let uv = if layout.is_422() {
                    // In native 4:2:2 each luma row has its own chroma row.
                    // Copy it exactly: no 4:2:0 vertical phase or row blur.
                    self.horizontal[ly * self.w + x]
                } else {
                    let a = &self.ys[ly];
                    let mut uv = [0.; 2];
                    for k in 0..TAPS {
                        let c = self.horizontal[a.at[k] * self.w + x];
                        uv[0] += c[0] * a.weight[k];
                        uv[1] += c[1] * a.weight[k];
                    }
                    uv
                };
                let luma = layout.luma(y, ly * self.w + x);
                let (u, v) = (uv[0], uv[1]);
                let encoded = self.source_color.encoded_rgb(luma, u, v);
                // Source color is reviewed, content-bound metadata. BT709
                // stays unchanged; HLG is scene-relative with a documented
                // signed extension, never display OOTF or reference-white scaling.
                let rgb = color::mv(self.matrix, encoded.map(|q| self.source_color.scene(q)));
                if rgb
                    .iter()
                    .any(|q| !q.is_finite() || q.abs() > f64::from(f32::MAX))
                {
                    return Err("managed native VFR linear color overflow".into());
                }
                out.extend([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.]);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Independent direct (not separable-intermediate) sampled Lanczos
    /// reconstruction from analytic distances, edge-extended in both axes.
    fn ref_chroma(raw: &[u8], cw: usize, ch: usize, x: f64, y: f64) -> f64 {
        fn kernel(d: f64) -> f64 {
            let sinc = |v: f64| {
                if v == 0. {
                    1.
                } else {
                    let q = std::f64::consts::PI * v;
                    q.sin() / q
                }
            };
            if d.abs() >= 3. {
                0.
            } else {
                sinc(d) * sinc(d / 3.)
            }
        }
        let (mut value, mut norm) = (0., 0.);
        for j in y.floor() as i64 - 2..=y.floor() as i64 + 3 {
            for i in x.floor() as i64 - 2..=x.floor() as i64 + 3 {
                let w = kernel(x - i as f64) * kernel(y - j as f64);
                let code = raw
                    [j.clamp(0, ch as i64 - 1) as usize * cw + i.clamp(0, cw as i64 - 1) as usize];
                value += w * (f64::from(code) - 128.) / 224.;
                norm += w;
            }
        }
        value / norm
    }
    fn ref_transfer(v: f64) -> f64 {
        if v.abs() < 0.081 {
            v / 4.5
        } else {
            v.signum() * ((v.abs() + 0.099) / 1.099).powf(1. / 0.45)
        }
    }
    #[test]
    fn left_sited_chroma_all_phases_edges_and_signed_excursions() {
        let (w, h) = (8, 6);
        let n = w * h;
        let mut raw = (0..n)
            .map(|i| ((i * 41 + 7) % 256) as u8)
            .collect::<Vec<_>>();
        let cb = [0, 255, 60, 128, 37, 198, 17, 238, 132, 203, 90, 127];
        let cr = [255, 20, 128, 6, 60, 180, 230, 70, 129, 0, 255, 133];
        raw.extend(cb);
        raw.extend(cr);
        let mut decoder = Converter::new(w, h, 0).unwrap();
        let got = decoder.decode(&raw).unwrap();
        assert_eq!(got.len(), n * 4);
        assert!(got.iter().any(|x| *x < 0.) && got.iter().any(|x| *x > 1.));
        for yy in 0..h {
            for xx in 0..w {
                let px = yy * w + xx;
                let u = ref_chroma(&cb, w / 2, h / 2, xx as f64 / 2., (yy as f64 - 0.5) / 2.);
                let v = ref_chroma(&cr, w / 2, h / 2, xx as f64 / 2., (yy as f64 - 0.5) / 2.);
                let y = (f64::from(raw[px]) - 16.) / 219.;
                // Independently derive green from weighted luminance.
                let r = y + 1.5748 * v;
                let b = y + 1.8556 * u;
                let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
                for (channel, q) in [r, g, b].into_iter().enumerate() {
                    let err = (f64::from(got[4 * px + channel]) - ref_transfer(q)).abs();
                    assert!(err < 1e-6, "pixel {xx},{yy} channel {channel}: {err}");
                }
                assert_eq!(got[4 * px + 3], 1.);
            }
        }
        assert!(decoder.decode(&raw[..raw.len() - 1]).is_err());
    }
    #[test]
    fn neutral_code_extents_and_white_adaptation() {
        // Neutral chroma remains neutral at every left-sited boundary.
        let (w, h) = (4, 4);
        let raw = [0u8, 16, 235, 255].repeat(h);
        let mut words = raw.clone();
        words.extend([128u8; 8]);
        for gamut in [0, 3] {
            let mut c = Converter::new(w, h, gamut).unwrap();
            let q = c.decode(&words).unwrap();
            for (i, p) in q.chunks_exact(4).enumerate() {
                let expect = ref_transfer((f64::from(raw[i]) - 16.) / 219.);
                for got in &p[..3] {
                    assert!((f64::from(*got) - expect).abs() < 5e-7);
                }
            }
        }
        assert!(Converter::new(3, 4, 0).is_err());
        assert!(Converter::new(4, 4, 1).is_err());
    }
}

#[cfg(test)]
mod highbit_tests {
    use super::*;

    fn bytes(layout: Layout, w: usize, h: usize) -> Vec<u8> {
        let mut v = Vec::<u16>::new();
        for j in 0..h {
            for i in 0..w {
                v.push(280 + (i % 4) as u16 + 8 * j as u16);
            }
        }
        for j in 0..layout.chroma_rows(h) {
            for _ in 0..w / 2 {
                v.push(if j % 2 == 0 { 160 } else { 864 });
            }
        }
        for j in 0..layout.chroma_rows(h) {
            for _ in 0..w / 2 {
                v.push(if j % 2 == 0 { 896 } else { 128 });
            }
        }
        v.into_iter().flat_map(u16::to_le_bytes).collect()
    }
    #[test]
    fn exact_ten_bit_luma_low_words_and_422_chroma_rows() {
        let (w, h) = (8, 6);
        let raw = bytes(Layout::Yuv422p10le, w, h);
        let mut dec = Converter::new_layout(w, h, 0, Layout::Yuv422p10le).unwrap();
        let got = dec.decode(&raw).unwrap();
        let inv = |q: f64| {
            if q.abs() < 0.081 {
                q / 4.5
            } else {
                q.signum() * ((q.abs() + 0.099) / 1.099).powf(1. / 0.45)
            }
        };
        for y in 0..h {
            for x in 0..w {
                let l = (280. + (x % 4) as f64 + 8. * y as f64 - 64.) / 876.;
                let u = if y % 2 == 0 {
                    (160. - 512.) / 896.
                } else {
                    (864. - 512.) / 896.
                };
                let v = if y % 2 == 0 {
                    (896. - 512.) / 896.
                } else {
                    (128. - 512.) / 896.
                };
                let r = l + 1.5748 * v;
                let b = l + 1.8556 * u;
                let g = (l - 0.2126 * r - 0.0722 * b) / 0.7152;
                let i = (y * w + x) * 4;
                for (j, q) in [r, g, b].into_iter().enumerate() {
                    assert!((f64::from(got[i + j]) - inv(q)).abs() < 1e-6);
                }
                assert_eq!(got[i + 3], 1.);
            }
        }
        assert_ne!(
            got[0].to_bits(),
            got[4].to_bits(),
            "low two luma bits must not become an 8-bit staircase"
        );
        assert_ne!(
            got[0].to_bits(),
            got[w * 4].to_bits(),
            "4:2:2 alternating chroma row is retained"
        );
        assert!(got.iter().any(|q| *q < 0.));
        let mut bad = raw.clone();
        bad[1] |= 4;
        assert!(dec.decode(&bad).unwrap_err().contains("upper padding"));
        assert!(dec.decode(&raw[..raw.len() - 2]).is_err());
        let mut d420 = Converter::new_layout(w, h, 0, Layout::Yuv420p10le).unwrap();
        assert!(d420.decode(&raw).is_err());
        assert_ne!(d420.decode(&bytes(Layout::Yuv420p10le, w, h)).unwrap(), got);
    }
}
