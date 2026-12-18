//! Time-continuous light fields and depth-sorted dust. Particle positions
//! are analytic so seeking and shutter sub-frames need no simulation cache.
use super::{clone_frame, composite, studio::scalar, Frame, Value};
use crate::{par::rows_mut, transitions::hash};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Embers,
    Snow,
    Sparkle,
    Aurora,
    Sun,
    Haze,
    Chrome,
    Tape,
}

pub(super) struct Settings {
    kind: Kind,
    amount: f32,
    speed: f32,
    seed: u32,
}
fn bell(x: f32) -> f32 {
    (-x * x).exp()
}

impl Settings {
    pub(super) fn read(p: &Value, t: f64) -> Result<Self, String> {
        let kind = match p["kind"].as_str() {
            Some("embers") => Kind::Embers,
            Some("snow") => Kind::Snow,
            Some("sparkle") => Kind::Sparkle,
            Some("aurora") => Kind::Aurora,
            Some("sun") => Kind::Sun,
            Some("haze") => Kind::Haze,
            Some("chrome") => Kind::Chrome,
            Some("tape") => Kind::Tape,
            _ => return Err("unknown atmosphere kind".into()),
        };
        Ok(Self {
            kind,
            amount: scalar(p, "amount", 1., t)?.clamp(0., 1.),
            speed: scalar(p, "speed", 1., t)?.clamp(-100., 100.),
            seed: scalar(p, "seed", 31., t)? as u32,
        })
    }

    pub(super) fn apply(&self, src: &Frame, time: f64) -> Frame {
        let mut out = clone_frame(src);
        if self.amount == 0. {
            return out;
        }
        let t = (time.clamp(-1e7, 1e7) * self.speed as f64) as f32;
        let (w, h) = (src.w as f32, src.h as f32);
        let encoded = crate::quality::working_space().0;
        let phase = TAU * hash(3, 7, self.seed);
        let pan = 0.5 + 0.5 * (0.91 * t + phase).sin();
        rows_mut(&mut out.d, src.w * 4, |y, row| {
            let v = (y as f32 + 0.5) / h;
            let tracking = bell(((v - 0.26 * t).rem_euclid(1.) - 0.5) / 0.048);
            let scan = 0.5 + 0.5 * ((y as f32 + 0.5) * TAU / (h / 168.).max(2.4) + t * 2.).sin();
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                if p[3] <= 0. {
                    continue;
                }
                let u = (x as f32 + 0.5) / w;
                let side = (u * 2. - 1.).abs();
                let light = match self.kind {
                    Kind::Sun => {
                        let dx = (u - 0.71 - 0.12 * pan) * w / h;
                        let dy = v - 0.12 - 0.05 * (t * 0.72).sin();
                        let r = dx.hypot(dy);
                        let theta = dy.atan2(dx);
                        let rays = (0.5
                            + 0.5 * (theta * 31. + 1.7 * (theta * 7. + 0.32 * t).sin()).sin())
                        .powi(5);
                        let warm = 0.93 * bell(r / 0.125)
                            + 0.42 * bell(r / 0.53) * (0.72 + 0.46 * rays)
                            + 0.32 * bell(dy / 0.009) * bell(dx / 0.69);
                        let ghost = bell(
                            (((u - 0.24 + 0.09 * pan) * w / h).hypot(v - 0.82) - 0.072) / 0.014,
                        );
                        [
                            warm,
                            warm * 0.63 + 0.055 * ghost,
                            warm * 0.25 + 0.076 * ghost,
                        ]
                    }
                    Kind::Aurora => {
                        let fold = (u * 6. + t * 0.61 + 0.75 * (u * 12. - t * 0.46).sin()).sin();
                        let crest = 0.52 + 0.22 * fold + 0.11 * (u * 4. - t * 0.88).cos();
                        let strand = 0.7 + 0.3 * (u * 74. + fold * 4. + t).sin();
                        let curtain = bell((v - crest + 0.17) / 0.29) * strand;
                        let ridge = bell((v - crest) / 0.045);
                        let violet = bell((v - crest + 0.36) / 0.32);
                        [
                            0.16 * violet,
                            0.42 * curtain + 0.19 * ridge,
                            0.38 * violet + 0.23 * curtain + 0.14 * ridge,
                        ]
                    }
                    Kind::Snow => {
                        let rim = (side.powi(4) + (2. * v - 1.).powi(6)).min(1.);
                        let ice =
                            rim * (0.20 + 0.08 * (u * 37. + (v * 25.).cos() + t * 0.63).sin());
                        [ice * 0.68, ice * 0.89, ice]
                    }
                    Kind::Embers => {
                        let g = bell((v - 1.13) / 0.35) * (0.32 + 0.13 * (t * 1.9 + u * 7.).sin());
                        [g, 0.21 * g, 0.026 * g]
                    }
                    Kind::Sparkle => {
                        let g = side.powi(3) * (0.14 + 0.06 * (t + v * 4.).cos());
                        [g, 0.52 * g, (0.34 + u) * g]
                    }
                    Kind::Haze => {
                        let g = bell((u - 0.17 - 0.66 * pan + 0.27 * v) / 0.53)
                            * (0.052 + 0.14 * (1. - v).powi(2));
                        [g, 0.69 * g, 0.84 * g]
                    }
                    Kind::Chrome => {
                        let g = bell((u + 0.32 * v - 1.7 * pan + 0.19) / 0.17);
                        [0.027 * g, 0.065 * g, 0.135 * g]
                    }
                    Kind::Tape => {
                        let noise =
                            hash(x as i32, y as i32, self.seed ^ (t * 30.).floor().to_bits()) - 0.5;
                        let gain = 1. - self.amount * (0.21 * scan + tracking * 0.26);
                        for c in &mut p[..3] {
                            *c = *c * gain
                                + self.amount * (noise * (0.088 + 0.32 * tracking) + 0.035);
                        }
                        continue;
                    }
                };
                for j in 0..3 {
                    let c = composite::decode(p[j], encoded);
                    p[j] = composite::encode(
                        c + (1. - c.clamp(0., 1.)) * light[j] * self.amount,
                        encoded,
                    );
                }
            }
        });
        if matches!(
            self.kind,
            Kind::Embers | Kind::Sparkle | Kind::Snow | Kind::Aurora | Kind::Haze
        ) {
            self.dust(&mut out, t, encoded);
        }
        out
    }

    fn dust(&self, out: &mut Frame, t: f32, encoded: bool) {
        let (w, h) = (out.w as f32, out.h as f32);
        let snow = self.kind == Kind::Snow;
        let ember = self.kind == Kind::Embers;
        let magic = self.kind == Kind::Sparkle;
        let count = if ember {
            186
        } else if snow || magic {
            126
        } else {
            48
        };
        for i in 0..count {
            let rand = |slot| hash(i, slot, self.seed);
            let z = (i as f32 + 0.5) / count as f32;
            let phase = rand(1) * TAU;
            let speed = (0.055 + 0.29 * z * z) * (0.67 + 0.54 * rand(3));
            let life = (rand(2) + t * speed * if ember || snow { 1. } else { 0.45 }).rem_euclid(1.);
            let v = if snow { life } else { 1. - life };
            let drift = phase + t * (0.43 + z) + v * 3.;
            let mut u = rand(4) + 0.053 * drift.sin() + 0.028 * (2. * drift).sin();
            if magic || snow {
                u = if u < 0.5 {
                    u * 0.61
                } else {
                    1. - (1. - u) * 0.61
                };
            }
            let color = if ember {
                [1., 0.18 + 0.54 * v, 0.038]
            } else if snow {
                [0.78, 0.88, 1.]
            } else if magic && u > 0.5 {
                [0.75, 0.45, 1.]
            } else {
                [1., 0.83, 0.39]
            };
            let sparkle = (0.5 + 0.5 * (phase + t * (1.4 + 3. * rand(5))).sin()).powi(5);
            let intensity =
                self.amount * (PI * life).sin() * (if snow { 0.54 } else { 0.29 + 0.71 * sparkle });
            let r = (h * (0.00095 + 0.003 * z * z + 0.009 * z.powi(14))).max(0.68);
            let (cx, cy) = (w * u, h * v);
            let extent = if magic { r * 6. } else { r * 4. };
            for y in (cy - extent).max(0.) as usize..((cy + extent).ceil() as usize).min(out.h) {
                for x in (cx - extent).max(0.) as usize..((cx + extent).ceil() as usize).min(out.w)
                {
                    let p = &mut out.d[4 * (y * out.w + x)..][..4];
                    if p[3] <= 0. {
                        continue;
                    }
                    let dy = (y as f32 + 0.5 - cy) / r;
                    let dx = (x as f32 + 0.5 - cx) / r
                        + if ember { 0.32 * dy * drift.cos() } else { 0. };
                    let d = dx * dx + dy * dy * if ember { 0.37 } else { 1. };
                    let glint = if magic {
                        sparkle
                            * 0.68
                            * (bell(dx * 3.) * bell(dy / 3.) + bell(dy * 3.) * bell(dx / 3.))
                    } else {
                        0.
                    };
                    let g = intensity * ((-d).exp() + 0.17 * (-d / 5.).exp() + glint);
                    for j in 0..3 {
                        let c = composite::decode(p[j], encoded);
                        p[j] = composite::encode(
                            c + (1. - c.clamp(0., 1.)) * (g * color[j]).min(1.),
                            encoded,
                        );
                    }
                }
            }
        }
    }
}
