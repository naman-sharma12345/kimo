//! Unscored pixel measurements from RGBA8 draft renders.
use super::r3;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, Default, PartialEq)]
pub struct Stats {
    /// Mean Rec.709 luma, 0..1.
    pub luma: f64,
    /// Share of pixels at or under 2% luma (crushed / black).
    pub crushed: f64,
    /// Share of pixels blown to white (every channel at or over 97%).
    pub clipped: f64,
    /// Mean saturation (max-min of RGB), 0..1.
    pub saturation: f64,
}

pub fn stats(rgba: &[u8]) -> Stats {
    let n = (rgba.len() / 4).max(1) as f64;
    let (mut l, mut cr, mut cl, mut sat) = (0.0, 0.0, 0.0, 0.0);
    for px in rgba.chunks_exact(4) {
        let (r, g, b) = (px[0] as f64 / 255.0, px[1] as f64 / 255.0, px[2] as f64 / 255.0);
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        l += y;
        if y <= 0.02 { cr += 1.0; }
        if r.min(g).min(b) >= 0.97 { cl += 1.0; } // blown to white; a saturated primary at full level is not clipping
        sat += r.max(g).max(b) - r.min(g).min(b);
    }
    Stats { luma: r3(l / n), crushed: r3(cr / n), clipped: r3(cl / n), saturation: r3(sat / n) }
}

/// Bounding box of pixels that changed by more than `thr` (0..255 on any channel) between two same-size RGBA8 images,
/// and the share of pixels that changed.
pub fn changed_box(a: &[u8], b: &[u8], w: usize, h: usize, thr: u8) -> (Option<[usize; 4]>, f64) {
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0usize, 0usize, 0usize);
    if a.len() != b.len() || a.len() != w * h * 4 { return (None, 0.0); }
    for y in 0..h { for x in 0..w {
        let i = (y * w + x) * 4;
        if (0..3).any(|k| a[i + k].abs_diff(b[i + k]) > thr) { n += 1; x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    } }
    if n == 0 { (None, 0.0) } else { (Some([x0, y0, x1, y1]), n as f64 / (w * h) as f64) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn img(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> { (0..w * h).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect() }
    #[test]
    fn extrema_are_measurements_not_errors() {
        assert_eq!(stats(&img(8, 8, [0, 0, 0])).crushed, 1.0);
        assert_eq!(stats(&img(8, 8, [255, 255, 255])).clipped, 1.0);
    }
    #[test]
    fn changed_box_finds_the_edited_region() {
        let a = img(10, 10, [0, 0, 0]);
        let mut b = a.clone();
        for y in 2..5 { for x in 6..9 { let i = (y * 10 + x) * 4; b[i] = 255; } }
        let (bx, share) = changed_box(&a, &b, 10, 10, 16);
        assert_eq!(bx, Some([6, 2, 8, 4]));
        assert!((share - 0.09).abs() < 1e-9);
    }
}
