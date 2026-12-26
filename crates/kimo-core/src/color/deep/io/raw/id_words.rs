//! Exact renderer-provided native UINT/FLOAT word identities. Never decode
//! a FLOAT identity numerically or normalize signed zero/NaN payloads.
use super::*;
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Domain {
    Uint32,
    Float32Bits,
}
impl Domain {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Uint32 => "uint32",
            Self::Float32Bits => "float32_bits",
        }
    }
    pub(super) fn kind(self) -> i32 {
        match self {
            Self::Uint32 => 0,
            Self::Float32Bits => 2,
        }
    }
}
pub(super) fn parse_id(s: &str) -> Res<u32> {
    let b = s.as_bytes();
    if b.len() != 10 || &b[..2] != b"0x" || !b[2..].iter().all(u8::is_ascii_hexdigit) {
        return err("deep ID must be exact 0xXXXXXXXX 32-bit hexadecimal string");
    }
    Ok(u32::from_str_radix(&s[2..], 16)?)
}
