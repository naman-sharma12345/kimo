//! Native renderer identities. Word order is assigned explicitly, not inferred
//! from channel names or the lexicographic order in an EXR channel table.
use super::*;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Domain {
    Uint32,
    Float32Bits,
    Uint64Pair,
}
impl Domain {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Uint32 => "uint32",
            Self::Float32Bits => "float32_bits",
            Self::Uint64Pair => "uint64_pair",
        }
    }
    fn kind(self) -> i32 {
        match self {
            Self::Uint32 | Self::Uint64Pair => 0,
            Self::Float32Bits => 2,
        }
    }
    pub(super) fn parse(self, s: &str) -> Res<u64> {
        let b = s.as_bytes();
        let digits = if self == Self::Uint64Pair { 16 } else { 8 };
        if b.len() != 2 + digits || &b[..2] != b"0x" || !b[2..].iter().all(u8::is_ascii_hexdigit) {
            return err(if digits == 16 {
                "paired deep ID must be exact 0xXXXXXXXXXXXXXXXX 64-bit hexadecimal string"
            } else {
                "deep ID must be exact 0xXXXXXXXX 32-bit hexadecimal string"
            });
        }
        Ok(u64::from_str_radix(&s[2..], 16)?)
    }
    pub(super) fn format(self, id: u64) -> String {
        if self == Self::Uint64Pair {
            format!("0x{id:016x}")
        } else {
            format!("0x{id:08x}")
        }
    }
    pub(super) fn validate_route(self, low: &str, high: Option<&str>) -> Res<()> {
        if low.is_empty() || low.len() > 255 {
            return err("invalid deep ID channel name");
        }
        match (self, high) {
            (Self::Uint64Pair, Some(h)) if h != low && !h.is_empty() && h.len() <= 255 => Ok(()),
            (Self::Uint64Pair, _) => err("uint64_pair requires two distinct explicit native UINT channels: id_channel (low) and id_high_channel (high)"),
            (_, Some(_)) => err("id_high_channel is only valid for uint64_pair"),
            (_, None) => Ok(()),
        }
    }
    pub(super) fn bind(self, channels: &[Channel], low: &str, high: Option<&str>) -> Res<Slots> {
        self.validate_route(low, high)?;
        let resolve = |name: &str| -> Res<usize> {
            let i = channels
                .iter()
                .position(|c| c.name == name.as_bytes())
                .ok_or_else(|| format!("missing selected native deep ID channel {name}"))?;
            if channels[i].size != 4 || channels[i].kind != self.kind() {
                return err("native EXR identity channel type does not match explicit ID domain");
            }
            Ok(i)
        };
        Ok(Slots {
            low: resolve(low)?,
            high: high.map(resolve).transpose()?,
        })
    }
}
#[derive(Clone, Copy)]
pub(super) struct Slots {
    low: usize,
    high: Option<usize>,
}
impl Slots {
    pub(super) fn word_count(self) -> usize {
        1 + usize::from(self.high.is_some())
    }
    pub(super) fn contains(self, i: usize) -> bool {
        self.low == i || self.high == Some(i)
    }
    /// Retain the single-word matte invariant for both halves of a pair. A
    /// decoded native row may have neither fewer *nor extra* identity words.
    pub(super) fn validate_row(self, row: &RawRow) -> Res<()> {
        let n = row
            .n()
            .checked_mul(4)
            .ok_or("deep ID row length overflow")?;
        for slot in Some(self.low).into_iter().chain(self.high) {
            if row.planes.get(slot).map(Vec::len) != Some(n) {
                return err("invalid native ID row plane length");
            }
        }
        Ok(())
    }
    /// Decode word bytes, never a numeric FLOAT. Signed zero, infinities,
    /// NaN payloads and UINTs above binary64's exact range remain distinct.
    pub(super) fn read(self, row: &RawRow, j: usize) -> Res<u64> {
        let offset = j.checked_mul(4).ok_or("native deep ID offset overflow")?;
        let word = |i| -> Res<u64> {
            let plane: &Vec<u8> = row.planes.get(i).ok_or("missing native deep ID plane")?;
            let bytes = plane
                .get(offset..)
                .and_then(|b| b.get(..4))
                .ok_or("short native deep ID plane")?;
            Ok(u64::from(u32::from_le_bytes(bytes.try_into()?)))
        };
        let lo = word(self.low)?;
        Ok(match self.high {
            Some(i) => (word(i)? << 32) | lo,
            None => lo,
        })
    }
}
