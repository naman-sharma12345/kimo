//! CPU draft resampling for the stream and the range preview. Both routes
//! use the same nearest-rounded box filter. The stream writes BGRA directly
//! into the BMP payload; it never materializes a draft-sized RGBA image.
#[path = "pack.rs"]
mod pack;

#[inline]
fn store<const BGRA: bool>(dst: &mut [u8], rgba: [u8; 4]) {
    let [r, g, b, a] = rgba;
    let pixel = if BGRA { [b, g, r, a] } else { rgba };
    dst.copy_from_slice(&pixel);
}

// Common viewer scales. Keeping the dimensions constant folds division into
// shifts and lets the compiler unroll the tiny blocks. All four channels,
// including alpha, are averaged independently just as in the generic filter.
fn square<const K: usize, const BGRA: bool>(src: &[u8], w: usize, dst: &mut [u8], nw: usize) {
    for (band, out) in src.chunks_exact(w * 4 * K).zip(dst.chunks_exact_mut(nw * 4)) {
        for (x, pixel) in out.chunks_exact_mut(4).enumerate() {
            let mut sum = [0u16; 4]; // K is 2 or 4; largest sum is 4080
            for dy in 0..K {
                let start = (dy * w + x * K) * 4;
                for p in band[start..start + K * 4].chunks_exact(4) {
                    for ch in 0..4 { sum[ch] += u16::from(p[ch]); }
                }
            }
            let n = (K * K) as u16;
            store::<BGRA>(pixel, sum.map(|v| ((v + n / 2) / n) as u8));
        }
    }
}

fn resample<const BGRA: bool>(src: &[u8], w: usize, h: usize, dst: &mut [u8], nw: usize, nh: usize) {
    debug_assert_eq!(src.len(), w * h * 4);
    debug_assert_eq!(dst.len(), nw * nh * 4);
    if nw == w && nh == h {
        if !BGRA { dst.copy_from_slice(src); return; }
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            store::<BGRA>(d, [s[0], s[1], s[2], s[3]]);
        }
        return;
    }
    if w % nw == 0 && h % nh == 0 {
        let (fx, fy) = (w / nw, h / nh);
        match (fx, fy) {
            (2, 2) => return square::<2, BGRA>(src, w, dst, nw),
            (4, 4) => return square::<4, BGRA>(src, w, dst, nw),
            _ => {}
        }
        // An unusually small preview may sum a very large source footprint.
        let n = (fx * fy) as u64;
        for (y, row) in dst.chunks_exact_mut(nw * 4).enumerate() {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let mut sum = [0u64; 4];
                for dy in 0..fy {
                    let at = ((y * fy + dy) * w + x * fx) * 4;
                    for p in src[at..at + fx * 4].chunks_exact(4) {
                        for ch in 0..4 { sum[ch] += u64::from(p[ch]); }
                    }
                }
                store::<BGRA>(pixel, sum.map(|v| ((v + n / 2) / n) as u8));
            }
        }
        return;
    }
    let (sx, sy) = (w as f64 / nw as f64, h as f64 / nh as f64);
    for (y, row) in dst.chunks_exact_mut(nw * 4).enumerate() {
        let (y0, y1) = (y as f64 * sy, (y + 1) as f64 * sy);
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let (x0, x1) = (x as f64 * sx, (x + 1) as f64 * sx);
            let mut acc = [0f64; 4]; let mut wsum = 0f64;
            for iy in (y0.floor() as usize)..((y1.ceil() as usize).min(h)) {
                let wy = (y1.min(iy as f64 + 1.0) - y0.max(iy as f64)).max(0.0);
                for ix in (x0.floor() as usize)..((x1.ceil() as usize).min(w)) {
                    let wx = (x1.min(ix as f64 + 1.0) - x0.max(ix as f64)).max(0.0);
                    let wt = wx * wy;
                    for ch in 0..4 { acc[ch] += src[(iy * w + ix) * 4 + ch] as f64 * wt; }
                    wsum += wt;
                }
            }
            store::<BGRA>(pixel, acc.map(|v| if wsum > 0.0 { (v / wsum + 0.5).floor().clamp(0.0, 255.0) as u8 } else { 0 }));
        }
    }
}

/// Integer box filter on exact grids, otherwise area-weighted; RGBA8.
pub fn box_downscale(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    if nw == w && nh == h { return src.to_vec(); }
    let mut out = vec![0u8; nw * nh * 4];
    resample::<false>(src, w, h, &mut out, nw, nh);
    out
}

const HEADER: usize = 54;
fn bmp_header(w: usize, h: usize) -> Vec<u8> {
    let len = HEADER + w * h * 4;
    let mut b = Vec::with_capacity(len);
    b.extend(b"BM"); b.extend((len as u32).to_le_bytes()); b.extend(0u32.to_le_bytes()); b.extend((HEADER as u32).to_le_bytes());
    b.extend(40u32.to_le_bytes()); b.extend((w as i32).to_le_bytes()); b.extend((-(h as i32)).to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(32u16.to_le_bytes());
    b.extend(0u32.to_le_bytes()); b.extend(((len - HEADER) as u32).to_le_bytes()); b.extend(2835u32.to_le_bytes()); b.extend(2835u32.to_le_bytes()); b.extend(0u32.to_le_bytes()); b.extend(0u32.to_le_bytes());
    b
}

/// Uncompressed top-down 32-bit BMP. Preserve the original public standalone
/// function's short-input behavior; composed frames always contain all pixels.
pub fn bmp(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut b = bmp_header(w, h);
    for px in rgba[..(w * h * 4).min(rgba.len())].chunks_exact(4) { b.extend([px[2], px[1], px[0], px[3]]); }
    b
}

#[cfg(test)]
fn draft_bmp(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut file = bmp_header(nw, nh);
    file.resize(HEADER + nw * nh * 4, 0);
    resample::<true>(src, w, h, &mut file[HEADER..], nw, nh);
    file
}

/// Quantize before averaging, exactly as the 8-bit export route does.
/// At normal playback scales the only allocation is the final output.
fn from_float<const BGRA: bool>(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    assert_eq!(src.len(), w * h * 4);
    let (mut file, offset) = if BGRA { (bmp_header(nw, nh), HEADER) } else { (Vec::new(), 0) };
    file.resize(offset + nw * nh * 4, 0);
    let dst = &mut file[offset..];
    if w == nw && h == nh {
        pack::square::<1, BGRA>(src, w, dst, nw);
    } else if w == nw * 2 && h == nh * 2 {
        pack::square::<2, BGRA>(src, w, dst, nw);
    } else if w == nw * 4 && h == nh * 4 {
        pack::square::<4, BGRA>(src, w, dst, nw);
    } else {
        // Keep the same f64 area weights and rounding for fractional ratios.
        let rgba = src.iter().map(|&v| pack::channel(v)).collect::<Vec<_>>();
        resample::<BGRA>(&rgba, w, h, dst, nw, nh);
    }
    file
}

pub(crate) fn stream_bmp(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    from_float::<true>(src, w, h, nw, nh)
}

pub(crate) fn range_rgba(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    from_float::<false>(src, w, h, nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quantize(src: &[f32]) -> Vec<u8> {
        src.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect()
    }

    #[test]
    fn quantization_matches_export_before_box_filtering() {
        let mut values = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0., 0., -1., 2., 1.];
        for i in 0..255 {
            let bits = ((i as f32 + 0.5) / 255.).to_bits();
            values.extend([f32::from_bits(bits - 1), f32::from_bits(bits), f32::from_bits(bits + 1)]);
        }
        for nw in 1..=19 {
            for k in [1,2,3,4] {
                let (w,h,nh) = (nw*k, 13*k, 13);
                let src:Vec<_>=(0..w*h*4).map(|i| values[(i*137+nw) % values.len()]).collect();
                let bytes = quantize(&src);
                for dims in [(nw,nh), (nw+1,nh+1)] {
                    let (x,y)=dims;
                    assert_eq!(stream_bmp(&src,w,h,x,y), draft_bmp(&bytes,w,h,x,y));
                    assert_eq!(range_rgba(&src,w,h,x,y), reference(&bytes,w,h,x,y));
                }
            }
        }
    }

    #[test]
    #[ignore = "isolated packing benchmark, no decode, effects or IO"]
    fn bench_float_pack() {
        use std::{hint::black_box, time::Instant};
        for (w,h,k) in [(1920usize,1080usize,2usize),(3840,2160,4),(3840,2160,2),(1920,1080,1)] {
            let (nw,nh)=(w/k,h/k);
            let src:Vec<f32>=(0..w*h*4).map(|i| (((i^i>>5)*73%311) as f32-23.) / 255.).collect();
            assert_eq!(draft_bmp(&quantize(&src),w,h,nw,nh),stream_bmp(&src,w,h,nw,nh));
            let mut times=[vec![],vec![]];
            for trial in 0..11 {
                for path in [trial%2, 1-trial%2] {
                    let start=Instant::now();
                    if path==0 {
                        black_box(draft_bmp(&quantize(black_box(&src)),w,h,nw,nh));
                    } else {
                        black_box(stream_bmp(black_box(&src),w,h,nw,nh));
                    }
                    if trial>=2 { times[path].push(start.elapsed()); }
                }
            }
            let [a,b]=times.map(|mut t| { t.sort(); t[4].as_secs_f64()*1000.0 });
            println!("{w}x{h} to {nw}x{nh}: {a:.3} ms -> {b:.3} ms ({:.2}x)",a/b);
        }
    }

    // Independent pre-fusion contract, in output-pixel/channel order. Keep
    // integer and fractional reference arithmetic separate: using float
    // arithmetic on exact integer grids can change threshold rounding.
    fn reference(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
        if (w, h) == (nw, nh) { return src.to_vec(); }
        let mut out = vec![0; nw * nh * 4];
        if w % nw == 0 && h % nh == 0 {
            let (fx, fy) = (w / nw, h / nh);
            for y in 0..nh { for x in 0..nw { for ch in 0..4 {
                let mut sum = 0u32;
                for dy in 0..fy { for dx in 0..fx {
                    sum += u32::from(src[((y * fy + dy) * w + x * fx + dx) * 4 + ch]);
                }}
                let n = (fx * fy) as u32;
                out[(y * nw + x) * 4 + ch] = ((sum + n / 2) / n) as u8;
            }}}
        } else {
            let (sx, sy) = (w as f64 / nw as f64, h as f64 / nh as f64);
            for y in 0..nh { for x in 0..nw {
                let (x0, x1) = (x as f64 * sx, (x + 1) as f64 * sx);
                let (y0, y1) = (y as f64 * sy, (y + 1) as f64 * sy);
                let mut acc = [0.; 4]; let mut weight = 0.;
                for iy in y0.floor() as usize..(y1.ceil() as usize).min(h) {
                    for ix in x0.floor() as usize..(x1.ceil() as usize).min(w) {
                        let a = (x1.min((ix + 1) as f64) - x0.max(ix as f64)).max(0.) *
                                (y1.min((iy + 1) as f64) - y0.max(iy as f64)).max(0.);
                        for ch in 0..4 { acc[ch] += a * f64::from(src[(iy * w + ix) * 4 + ch]); }
                        weight += a;
                    }
                }
                for ch in 0..4 { out[(y * nw + x) * 4 + ch] = (acc[ch] / weight + 0.5).floor() as u8; }
            }}
        }
        out
    }

    #[test]
    fn stream_and_range_match_reference_for_every_channel_and_layout() {
        for w in 1..=11 { for h in 1..=9 {
            let src: Vec<u8> = (0..w*h*4).map(|i| (i * 67 + i*i*3 + w*11) as u8).collect();
            for nw in 1..=w+1 { for nh in 1..=h+1 {
                let expected = reference(&src, w, h, nw, nh);
                assert_eq!(box_downscale(&src, w, h, nw, nh), expected, "RGBA {w}x{h} to {nw}x{nh}");
                assert_eq!(draft_bmp(&src, w, h, nw, nh), bmp(&expected, nw, nh), "BMP {w}x{h} to {nw}x{nh}");
            }}
        }}
        for k in [2, 4] { // largest possible channels and exact n/2 ties
            let n = k*k;
            let mut src = vec![255u8; n*4];
            for i in 0..n { src[i*4] = u8::from(i < n / 2); src[i*4+1] = 0; }
            assert_eq!(&draft_bmp(&src, k, k, 1, 1)[HEADER..], &[255, 0, 1, 255]);
        }
    }

    /// Standalone CPU packing microbenchmark (no decoder, effects or disk):
    /// rustc --edition=2021 -O --test pixels.rs -o bench && ./bench --ignored --nocapture
    #[test]
    #[ignore = "timing probe; run on an idle machine, not a CI performance threshold"]
    fn bench_draft_pack() {
        use std::{hint::black_box, time::Instant};
        for (w, h, k) in [(1920usize,1080usize,2usize), (1920,1080,4), (3840,2160,2), (3840,2160,4)] {
            let (nw, nh) = (w/k, h/k);
            let src: Vec<u8> = (0..w*h*4).map(|i| ((i ^ (i >> 7)).wrapping_mul(67)) as u8).collect();
            let run = |old| {
                let start = Instant::now();
                let out = if old { bmp(&reference(black_box(&src), w,h,nw,nh), nw,nh) }
                          else { draft_bmp(black_box(&src), w,h,nw,nh) };
                black_box(out);
                start.elapsed()
            };
            assert_eq!(bmp(&reference(&src,w,h,nw,nh),nw,nh), draft_bmp(&src,w,h,nw,nh));
            let (mut before, mut after) = (vec![], vec![]);
            for i in 0..13 {
                let (b, a) = if i % 2 == 0 { (run(true),run(false)) }
                             else { let a = run(false); (run(true),a) };
                if i > 1 { before.push(b); after.push(a); }
            }
            before.sort(); after.sort();
            eprintln!("{w}x{h} -> {nw}x{nh}: two-pass {:.3} ms; fused {:.3} ms; intermediate {} bytes eliminated",
                before[before.len()/2].as_secs_f64()*1000., after[after.len()/2].as_secs_f64()*1000., nw*nh*4);
        }
    }
}
