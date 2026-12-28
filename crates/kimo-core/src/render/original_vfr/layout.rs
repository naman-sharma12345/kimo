//! Explicit native planar sample layout. Version 1 is precisely the old
//! 8-bit 4:2:0 profile. Version 2 admits only little-endian 10-bit 4:2:0
//! or 4:2:2 with the same reviewed BT.709 limited-range left siting.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Layout {
    #[serde(rename = "yuv420p")]
    Yuv420p,
    #[serde(rename = "yuv420p10le")]
    Yuv420p10le,
    #[serde(rename = "yuv422p10le")]
    Yuv422p10le,
}
impl Layout {
    pub(super) fn parse(s: &str) -> Result<Self, String> {
        match s {
            "yuv420p" => Ok(Self::Yuv420p),
            "yuv420p10le" => Ok(Self::Yuv420p10le),
            "yuv422p10le" => Ok(Self::Yuv422p10le),
            _ => Err(
                "native original VFR requires explicit yuv420p, yuv420p10le or yuv422p10le layout"
                    .into(),
            ),
        }
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Yuv420p => "yuv420p",
            Self::Yuv420p10le => "yuv420p10le",
            Self::Yuv422p10le => "yuv422p10le",
        }
    }
    // FFmpeg's '+' requests the exact format and disables automatic
    // conversion filters. Preserve the historical v1 invocation.
    pub(super) fn ffmpeg_exact(self) -> &'static str {
        match self {
            Self::Yuv420p => "yuv420p",
            Self::Yuv420p10le => "+yuv420p10le",
            Self::Yuv422p10le => "+yuv422p10le",
        }
    }
    pub(super) fn highbit(self) -> bool {
        self != Self::Yuv420p
    }
    pub(super) fn is_422(self) -> bool {
        self == Self::Yuv422p10le
    }
    pub(super) fn bytes_per_word(self) -> usize {
        if self.highbit() {
            2
        } else {
            1
        }
    }
    pub(super) fn chroma_rows(self, h: usize) -> usize {
        if self.is_422() {
            h
        } else {
            h / 2
        }
    }
    pub(super) fn frame_bytes(self, w: usize, h: usize) -> Result<usize, String> {
        w.checked_mul(h)
            .and_then(|n| {
                (w / 2)
                    .checked_mul(self.chroma_rows(h))
                    .and_then(|c| c.checked_mul(2))
                    .and_then(|c| n.checked_add(c))
            })
            .and_then(|n| n.checked_mul(self.bytes_per_word()))
            .ok_or_else(|| "native VFR planar frame size overflow".into())
    }
    pub(super) fn validate_words(self, raw: &[u8]) -> Result<(), String> {
        if self.highbit() {
            // A 10-bit planar word is NOT a P010 left-aligned 16-bit word.
            // Reject any unexpected padding bits, never mask or normalize them.
            if raw.len() % 2 != 0 {
                return Err("incomplete native 10-bit little-endian planar sample".into());
            }
            for chunk in raw.chunks(131072) {
                crate::guard::check();
                if chunk.chunks_exact(2).any(|v| v[1] & 0xfc != 0) {
                    return Err(
                        "native 10-bit little-endian planar sample has nonzero upper padding bits"
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }
    pub(super) fn read(self, bytes: &[u8], i: usize) -> f64 {
        if self.highbit() {
            f64::from(u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]))
        } else {
            f64::from(bytes[i])
        }
    }
    pub(super) fn luma(self, bytes: &[u8], i: usize) -> f64 {
        let x = self.read(bytes, i);
        if self.highbit() {
            (x - 64.) / 876.
        } else {
            (x - 16.) / 219.
        }
    }
    pub(super) fn chroma(self, bytes: &[u8], i: usize) -> f64 {
        let x = self.read(bytes, i);
        if self.highbit() {
            (x - 512.) / 896.
        } else {
            (x - 128.) / 224.
        }
    }
}
