//! Quantize display-ready floats to 8-bit channels and box-filter them
//! directly into a stream BMP or a range encoder's RGBA buffer.

#[inline]
pub(super) fn channel(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

pub(super) fn square<const K: usize, const BGRA: bool>(
    src: &[f32],
    width: usize,
    dst: &mut [u8],
    out_width: usize,
) {
    assert!(matches!(K, 1 | 2 | 4) && width == K * out_width);
    let stride = width * 4;
    let rows = src
        .chunks_exact(stride * K)
        .zip(dst.chunks_exact_mut(out_width * 4));
    for (band, out) in rows {
        #[cfg(target_arch = "x86_64")]
        let first = sse2::prefix::<K, BGRA>(band, stride, out);
        #[cfg(not(target_arch = "x86_64"))]
        let first = 0;
        for x in first..out_width {
            let mut sum = [0u16; 4];
            for y in 0..K {
                let at = y * stride + x * K * 4;
                for p in band[at..at + K * 4].chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += u16::from(channel(p[c]));
                    }
                }
            }
            let n = (K * K) as u16;
            super::store::<BGRA>(&mut out[x * 4..][..4], sum.map(|v| ((v + n / 2) / n) as u8));
        }
    }
}

// SSE2 is part of the x86-64 baseline. All other targets use the portable
// path above. Process four output pixels per store, including alpha.
#[cfg(target_arch = "x86_64")]
mod sse2 {
    use std::arch::x86_64::*;

    #[inline(always)]
    fn pair(src: &[f32]) -> __m128i {
        let src = &src[..8];
        // SAFETY: two unaligned four-float reads from the checked slice.
        unsafe {
            let convert = |v| {
                // MAXPS selects the second operand on NaN, matching NaN as u8.
                let unit = _mm_min_ps(_mm_max_ps(v, _mm_setzero_ps()), _mm_set1_ps(1.0));
                _mm_cvttps_epi32(_mm_add_ps(
                    _mm_mul_ps(unit, _mm_set1_ps(255.0)),
                    _mm_set1_ps(0.5),
                ))
            };
            _mm_packs_epi32(
                convert(_mm_loadu_ps(src.as_ptr())),
                convert(_mm_loadu_ps(src.as_ptr().add(4))),
            )
        }
    }

    #[inline(always)]
    fn two_pixels<const K: usize, const BGRA: bool>(
        band: &[f32],
        stride: usize,
        at: usize,
    ) -> __m128i {
        // SAFETY: register operations only. Each lane sums at most 16 * 255.
        unsafe {
            let block = |x| {
                let mut sum = _mm_setzero_si128();
                for y in 0..K {
                    for dx in 0..K / 2 {
                        sum = _mm_add_epi16(sum, pair(&band[y * stride + x + dx * 8..]));
                    }
                }
                _mm_add_epi16(sum, _mm_srli_si128::<8>(sum))
            };
            let rgba = if K == 1 {
                pair(&band[at..])
            } else {
                let combined = _mm_unpacklo_epi64(block(at), block(at + K * 4));
                if K == 2 {
                    _mm_srli_epi16::<2>(_mm_add_epi16(combined, _mm_set1_epi16(2)))
                } else {
                    _mm_srli_epi16::<4>(_mm_add_epi16(combined, _mm_set1_epi16(8)))
                }
            };
            if BGRA {
                _mm_shufflehi_epi16::<0xc6>(_mm_shufflelo_epi16::<0xc6>(rgba))
            } else {
                rgba
            }
        }
    }

    #[inline]
    pub(super) fn prefix<const K: usize, const BGRA: bool>(
        band: &[f32],
        stride: usize,
        out: &mut [u8],
    ) -> usize {
        for (i, dst) in out.chunks_exact_mut(16).enumerate() {
            let a = two_pixels::<K, BGRA>(band, stride, i * 16 * K);
            let b = two_pixels::<K, BGRA>(band, stride, (i * 16 + 8) * K);
            // SAFETY: the destination chunk contains exactly 16 writable bytes.
            unsafe {
                _mm_storeu_si128(dst.as_mut_ptr().cast(), _mm_packus_epi16(a, b));
            }
        }
        out.len() / 16 * 4
    }
}
