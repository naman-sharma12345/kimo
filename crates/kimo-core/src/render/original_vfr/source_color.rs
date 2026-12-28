//! Deliberately explicit source signal interpretation for reviewed original
//! native VFR. HLG here is only the inverse scene OETF, not the display
//! OOTF, PQ, luminance calibration or an automatic camera transform.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SourceColor {
    #[serde(rename = "bt709_sdr")]
    Bt709Sdr,
    #[serde(rename = "bt2020_hlg_scene")]
    Bt2020HlgScene,
}
impl SourceColor {
    pub(crate) fn parse(s: &str) -> Result<Self, String> {
        match s {
            "bt709_sdr" => Ok(Self::Bt709Sdr),
            "bt2020_hlg_scene" => Ok(Self::Bt2020HlgScene),
            _ => Err(
                "native VFR source_color must be bt709_sdr or explicitly bt2020_hlg_scene".into(),
            ),
        }
    }
    pub(super) fn hlg(self) -> bool {
        self == Self::Bt2020HlgScene
    }
    pub(super) fn tags(self) -> (&'static str, &'static str, &'static str) {
        // matrix, primaries, transfer
        match self {
            Self::Bt709Sdr => ("bt709", "bt709", "bt709"),
            Self::Bt2020HlgScene => ("bt2020nc", "bt2020", "arib-std-b67"),
        }
    }
    pub(super) fn gamut(self) -> usize {
        if self.hlg() {
            1
        } else {
            0
        }
    }
    pub(super) fn encoded_rgb(self, l: f64, u: f64, v: f64) -> [f64; 3] {
        match self {
            Self::Bt709Sdr => [
                l + 2. * (1. - 0.2126) * v,
                l - 2. * 0.0722 * (1. - 0.0722) / 0.7152 * u
                    - 2. * 0.2126 * (1. - 0.2126) / 0.7152 * v,
                l + 2. * (1. - 0.0722) * u,
            ],
            Self::Bt2020HlgScene => [
                l + 2. * (1. - 0.2627) * v,
                l - 2. * 0.0593 * (1. - 0.0593) / 0.6780 * u
                    - 2. * 0.2627 * (1. - 0.2627) / 0.6780 * v,
                l + 2. * (1. - 0.0593) * u,
            ],
        }
    }
    pub(super) fn scene(self, q: f64) -> f64 {
        match self {
            // Preserve the exact historical SDR evaluation.
            Self::Bt709Sdr => crate::color::managed::decode(8, q, 100.),
            Self::Bt2020HlgScene => signed_hlg_scene_inverse(q),
        }
    }
}
/// BT.2100 inverse HLG OETF for nonnegative scene signal. For reconstructed
/// negative RGB undershoot, use its explicit odd extension (not an extra
/// code range specified by BT.2100). Above-nominal signal is extrapolated
/// through the same continuous function. No display gamma/OOTF or nits.
fn signed_hlg_scene_inverse(q: f64) -> f64 {
    const A: f64 = 0.17883277;
    const B: f64 = 1. - 4. * A;
    // c = 1/2 - a ln(4 a), evaluated to binary64 from A.
    const C: f64 = 0.559910729529562;
    let x = q.abs();
    (if x <= 0.5 {
        x * x / 3.
    } else {
        (((x - C) / A).exp() + B) / 12.
    })
    .copysign(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_hlg_scene_endpoints_signed_extension_and_monotonicity() {
        let s = SourceColor::Bt2020HlgScene;
        assert_eq!(s.scene(0.).to_bits(), 0.0f64.to_bits());
        assert_eq!(s.scene(-0.).to_bits(), (-0.0f64).to_bits());
        assert_eq!(s.scene(0.5), 1. / 12.);
        assert!((s.scene(1.) - 1.).abs() < 1e-7);
        assert!(s.scene(1.1) > 1.);
        for i in 0..=2048 {
            let x = i as f64 / 1024.;
            let y = s.scene(x);
            assert_eq!(s.scene(-x).to_bits(), (-y).to_bits());
            assert!(s.scene(x + 1. / 1024.) > y);
        }
    }
}
