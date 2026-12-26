//! Two-surface Z compositing on registered, straight RGBA pictures and data maps.
//! This is a per-pixel ordering decision, not a dissolve between the pictures.
//! Only the overlapping coverage changes hands when the depth order changes.
use super::{composite, studio::scalar, Frame, GNode, Value};
use crate::par::rows_mut;

#[derive(Clone, Copy)]
enum Channel {
    Red,
    Green,
    Blue,
    Alpha,
    Luma,
}

impl Channel {
    fn read(s: &str) -> Result<Self, String> {
        match s {
            "red" => Ok(Self::Red),
            "green" => Ok(Self::Green),
            "blue" => Ok(Self::Blue),
            "alpha" => Ok(Self::Alpha),
            "luma" => Ok(Self::Luma),
            _ => Err("depth channel must be red, green, blue, alpha or luma".into()),
        }
    }
    fn value(self, p: &[f32]) -> Option<f64> {
        // Alpha may itself encode depth, in which case zero is a valid sample.
        if !matches!(self, Self::Alpha) && !(p[3] > 0.) {
            return None;
        }
        let z = match self {
            Self::Red => p[0],
            Self::Green => p[1],
            Self::Blue => p[2],
            Self::Alpha => p[3],
            Self::Luma => super::luma(p),
        };
        z.is_finite().then_some(z as f64)
    }
}

struct Settings {
    channel_a: Channel,
    channel_b: Channel,
    near_dark: bool,
    bias: f64,
    softness: f64,
    matte: bool,
}

impl Settings {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        let p_obj = p
            .as_object()
            .ok_or("depth_merge params must be an object")?;
        for k in p_obj.keys() {
            if !matches!(
                k.as_str(),
                "channel_a" | "channel_b" | "near" | "bias" | "softness" | "output"
            ) {
                return Err(format!("unknown depth_merge parameter '{k}'"));
            }
        }
        let string = |k: &str, default| {
            p.get(k)
                .map(|v| v.as_str().ok_or_else(|| format!("{k} must be a string")))
                .unwrap_or(Ok(default))
        };
        let near_dark = match string("near", "dark")? {
            "dark" => true,
            "bright" => false,
            _ => return Err("near must be dark or bright".into()),
        };
        let matte = match string("output", "composite")? {
            "composite" => false,
            "order" => true,
            _ => return Err("output must be composite or order".into()),
        };
        let softness = scalar(p, "softness", 0., t)? as f64;
        if softness < 0. {
            return Err("softness must be nonnegative".into());
        }
        Ok(Self {
            channel_a: Channel::read(string("channel_a", "red")?)?,
            channel_b: Channel::read(string("channel_b", "red")?)?,
            bias: scalar(p, "bias", 0., t)? as f64,
            near_dark,
            softness,
            matte,
        })
    }
    /// Fraction of the overlap where B is in front. Missing depth sorts behind
    /// known depth. Ties choose B in hard mode and equal weights in soft mode.
    #[inline]
    fn order(&self, a: &[f32], b: &[f32]) -> f32 {
        match (self.channel_a.value(a), self.channel_b.value(b)) {
            (None, _) => 1.,
            (Some(_), None) => 0.,
            (Some(a), Some(b)) => {
                let d = (if self.near_dark { a - b } else { b - a }) + self.bias;
                if self.softness == 0. {
                    return if d >= 0. { 1. } else { 0. };
                }
                let q = (d / self.softness + 0.5).clamp(0., 1.);
                (q * q * (3. - 2. * q)) as f32
            }
        }
    }
}

pub(super) fn validate(n: &GNode) -> Result<(), String> {
    for key in n.inputs.keys() {
        if !super::required_inputs(&n.kind).contains(&key.as_str()) {
            return Err(format!("unexpected input '{key}'"));
        }
    }
    Settings::read(&n.params, 0.).map(|_| ())
}

pub(super) fn apply(
    a: &Frame,
    b: &Frame,
    za: &Frame,
    zb: &Frame,
    p: &Value,
    t: f64,
) -> Result<Frame, String> {
    let s = Settings::read(p, t)?;
    if [b, za, zb].iter().any(|f| (f.w, f.h) != (a.w, a.h)) {
        return Err("depth_merge needs matching picture and depth map dimensions".into());
    }
    let mut out = Frame::new(a.w, a.h);
    let encoded = crate::quality::encoded();
    rows_mut(&mut out.d, a.w * 4, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = (y * a.w + x) * 4;
            let front = s.order(&za.d[i..i + 4], &zb.d[i..i + 4]);
            if s.matte {
                d.copy_from_slice(&[front, front, front, 1.]);
                continue;
            }
            let (a, b) = (&a.d[i..i + 4], &b.d[i..i + 4]);
            let (aa, ba) = (a[3].clamp(0., 1.), b[3].clamp(0., 1.));
            // Blend the two Porter-Duff orderings in premultiplied linear light.
            let wa = aa * (1. - front * ba);
            let wb = ba * (1. - (1. - front) * aa);
            let coverage = aa + (1. - aa) * ba;
            if !(coverage > 0.) {
                d.fill(0.);
                continue;
            }
            if wa == 0. {
                d[..3].copy_from_slice(&b[..3]);
            } else if wb == 0. {
                d[..3].copy_from_slice(&a[..3]);
            } else {
                for c in 0..3 {
                    d[c] = composite::encode(
                        (composite::decode(a[c], encoded) * wa
                            + composite::decode(b[c], encoded) * wb)
                            / coverage,
                        encoded,
                    );
                }
            }
            d[3] = coverage;
        }
    });
    Ok(out)
}
