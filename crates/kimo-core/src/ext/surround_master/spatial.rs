//! Sample-clock horizontal vector-base amplitude panning of one or two
//! stereo-ingress objects into the explicitly declared 5.1(side) geometry.
//! Each point uses only its bracketing speakers and normalized gains;
//! no hidden crossfeed or cumulative angle wrapping at export crops.
use crate::audio::surround_graph::{SpatialMode, SpatialPose};

/// FL, FR, FC, LFE, SL, SR. The horizontal ring uses conventional cinema
/// monitor azimuths; the independent LFE is not a horizontal direction.
const RING: [(f64, usize); 6] = [
    (-110., 4),
    (-30., 0),
    (0., 2),
    (30., 1),
    (110., 5),
    (250., 4),
];
type PanMatrix = [[f64; 2]; 6];
pub(super) fn vbap(azimuth: f64) -> [f64; 6] {
    let theta = (azimuth + 110.).rem_euclid(360.) - 110.;
    let mut result = [0.; 6];
    for pair in RING.windows(2) {
        let (left, i) = pair[0];
        let (right, j) = pair[1];
        if theta < left || theta > right {
            continue;
        }
        if theta == left {
            result[i] = 1.;
            return result;
        }
        if theta == right {
            result[j] = 1.;
            return result;
        }
        // Solve for the two vectors in the speaker basis. The
        // common sin(right-left) factor cancels on energy normalization.
        let a = (right - theta).to_radians().sin().max(0.);
        let b = (theta - left).to_radians().sin().max(0.);
        let norm = a.hypot(b);
        result[i] = a / norm;
        result[j] = b / norm;
        return result;
    }
    // Finite validated azimuths wrap into this ring. Fail via nonfinite
    // output if an impossible geometry ever reaches the render.
    [f64::NAN; 6]
}
pub(super) fn matrix(mode: SpatialMode, pose: SpatialPose) -> PanMatrix {
    let mut m = [[0.; 2]; 6];
    match mode {
        SpatialMode::MonoObject => {
            let g = vbap(pose.azimuth_deg);
            for ch in 0..6 {
                m[ch] = [0.5 * g[ch]; 2];
            }
        }
        SpatialMode::StereoObjects => {
            let half = pose.spread_deg.unwrap_or(60.) / 2.;
            let l = vbap(pose.azimuth_deg - half);
            let r = vbap(pose.azimuth_deg + half);
            for ch in 0..6 {
                m[ch] = [l[ch], r[ch]];
            }
        }
    }
    // Explicit independent send of the average stereo signal. No implicit
    // full-band bass management / automatic lowpass in an object panner.
    m[3] = [pose.lfe * 0.5; 2];
    m
}
pub(super) fn frame(m: &PanMatrix, left: f32, right: f32) -> Result<[f32; 6], String> {
    let y = m.map(|r| (r[0] * left as f64 + r[1] * right as f64) as f32);
    if y.iter().any(|x| !x.is_finite()) {
        Err("spatial panner produced nonfinite PCM".into())
    } else {
        Ok(y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speaker_basis_hits_exact_anchors_and_independent_vector_direction_over_full_ring() {
        for (az, ch) in [
            (-110., 4),
            (-30., 0),
            (0., 2),
            (30., 1),
            (110., 5),
            (250., 4),
            (330., 0),
        ] {
            let mut want = [0.; 6];
            want[ch] = 1.;
            assert_eq!(vbap(az), want);
        }
        let angles = [-30.0f64, 30., 0., 0., -110., 110.];
        let mut power_error = 0.0f64;
        let mut direction_error = 0.0f64;
        for i in 0..=3600 {
            let az = -180. + i as f64 / 10.;
            let g = vbap(az);
            assert_eq!(g[3], 0.);
            assert!(g.iter().all(|v| v.is_finite() && *v >= 0.));
            assert!(g.iter().filter(|v| **v > 0.).count() <= 2);
            power_error = power_error.max((g.iter().map(|x| x * x).sum::<f64>() - 1.).abs());
            // Independent speaker-vector sum must be parallel and codirectional
            // with the point's unit vector, not merely normalized gains.
            let x = (0..6)
                .map(|ch| g[ch] * angles[ch].to_radians().cos())
                .sum::<f64>();
            let y = (0..6)
                .map(|ch| g[ch] * angles[ch].to_radians().sin())
                .sum::<f64>();
            let (s, c) = az.to_radians().sin_cos();
            direction_error = direction_error.max((x * s - y * c).abs());
            assert!(x * c + y * s > 0.);
            assert!(g
                .iter()
                .zip(vbap(az + 360.))
                .all(|(a, b)| (a - b).abs() < 1e-13));
        }
        eprintln!("spatial basis maximum energy error {power_error:e}, direction cross-product error {direction_error:e}");
        assert!(power_error < 1e-14 && direction_error < 1e-13);
    }
    #[test]
    fn mono_average_stereo_separate_sources_and_explicit_lfe() {
        let a = matrix(SpatialMode::StereoObjects, SpatialPose::default());
        assert_eq!(
            frame(&a, 0.25, -0.125).unwrap(),
            [0.25, -0.125, 0., 0., 0., 0.]
        );
        let b = matrix(
            SpatialMode::MonoObject,
            SpatialPose {
                azimuth_deg: 110.,
                spread_deg: None,
                lfe: 0.25,
            },
        );
        let y = frame(&b, 0.25, -0.125).unwrap();
        assert_eq!(y, [0., 0., 0., 0.015625, 0., 0.0625]);
        let c = matrix(
            SpatialMode::StereoObjects,
            SpatialPose {
                azimuth_deg: 180.,
                spread_deg: Some(140.),
                lfe: 0.,
            },
        );
        assert_eq!(
            frame(&c, 0.25, -0.125).unwrap(),
            [0., 0., 0., 0., -0.125, 0.25]
        );
    }
}
