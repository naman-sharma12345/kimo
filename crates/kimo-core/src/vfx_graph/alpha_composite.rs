//! Porter–Duff coverage operators. Unlike a blend mode, an operator decides
//! which parts of the two silhouettes survive; it does not modify their RGB.
use super::{composite, studio::scalar, Frame, GNode, PictureView, Value};

#[derive(Clone, Copy)]
enum Op {
    Clear,
    Source,
    Destination,
    Over,
    Under,
    In,
    DstIn,
    Out,
    DstOut,
    Atop,
    DstAtop,
    Xor,
}

impl Op {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "clear" => Self::Clear,
            "source" => Self::Source,
            "destination" => Self::Destination,
            "source_over" => Self::Over,
            "destination_over" => Self::Under,
            "source_in" => Self::In,
            "destination_in" => Self::DstIn,
            "source_out" => Self::Out,
            "destination_out" => Self::DstOut,
            "source_atop" => Self::Atop,
            "destination_atop" => Self::DstAtop,
            "xor" => Self::Xor,
            _ => return Err(format!("unknown alpha_composite op '{s}'")),
        })
    }
    #[inline]
    fn weights(self, s: f32, d: f32) -> (f32, f32) {
        match self {
            Self::Clear => (0., 0.),
            Self::Source => (s, 0.),
            Self::Destination => (0., d),
            Self::Over => (s, d * (1. - s)),
            Self::Under => (s * (1. - d), d),
            Self::In => (s * d, 0.),
            Self::DstIn => (0., s * d),
            Self::Out => (s * (1. - d), 0.),
            Self::DstOut => (0., d * (1. - s)),
            Self::Atop => (s * d, d * (1. - s)),
            Self::DstAtop => (s * (1. - d), s * d),
            Self::Xor => (s * (1. - d), d * (1. - s)),
        }
    }
}

struct Settings {
    op: Op,
    linear: bool,
    opacity: f32,
}

impl Settings {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        let obj = p
            .as_object()
            .ok_or("alpha_composite params must be an object")?;
        for k in obj.keys() {
            if !matches!(k.as_str(), "op" | "space" | "source_opacity") {
                return Err(format!("unknown alpha_composite parameter '{k}'"));
            }
        }
        let string = |k: &str, def| match obj.get(k) {
            Some(v) => v
                .as_str()
                .ok_or_else(|| format!("alpha_composite {k} must be a string")),
            None => Ok(def),
        };
        let op = Op::parse(string("op", "source_over")?)?;
        let linear = match string("space", "linear")? {
            "linear" => true,
            "native" => false,
            _ => return Err("alpha_composite space must be linear or native".into()),
        };
        if obj.get("source_opacity").is_some_and(Value::is_null) {
            return Err("source_opacity cannot be null".into());
        }
        let opacity = scalar(p, "source_opacity", 1., t)?;
        if !(0.0..=1.).contains(&opacity) {
            return Err("source_opacity must be in 0..1".into());
        }
        Ok(Self {
            op,
            linear,
            opacity,
        })
    }
}

pub(super) fn validate(n: &GNode) -> Result<(), String> {
    if let Some(key) = n
        .inputs
        .keys()
        .find(|k| !matches!(k.as_str(), "source" | "backdrop"))
    {
        return Err(format!("unexpected alpha_composite input '{key}'"));
    }
    Settings::read(&n.params, 0.).map(|_| ())
}

#[inline]
fn alpha(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0., 1.)
    } else {
        0.
    }
}

#[inline]
fn pixel(d: &mut [f32], s: &[f32], op: Op, opacity: f32, encoded: bool) {
    let (sw, dw) = op.weights(alpha(s[3]) * opacity, alpha(d[3]));
    let coverage = sw + dw;
    if coverage == 0. {
        d.fill(0.);
        return;
    }
    if dw == 0. {
        d[..3].copy_from_slice(&s[..3]);
    } else if sw > 0. {
        // Avoid decoding/clamping a surviving single color, and never let
        // hidden RGB from a zero-weight input contaminate visible pixels.
        let (ws, wd) = (sw / coverage, dw / coverage);
        for j in 0..3 {
            d[j] = composite::encode(
                composite::decode(s[j], encoded) * ws + composite::decode(d[j], encoded) * wd,
                encoded,
            );
        }
    }
    d[3] = coverage.min(1.);
}

pub(super) fn apply(backdrop:Frame,source:&Frame,p:&Value,t:f64)->Result<Frame,String>{
    apply_view(backdrop,source.into(),p,t,true)
}

/// Same Porter-Duff pixel kernel for a borrowed stripe or a full picture.
/// Stripe execution is serial within an already-admitted frame worker.
pub(super) fn apply_view(
    mut backdrop: Frame,
    source: PictureView<'_>,
    p: &Value,
    t: f64,
    parallel:bool,
) -> Result<Frame, String> {
    let s = Settings::read(p, t)?;
    let (w, h) = (backdrop.w, backdrop.h);
    if (w, h) != (source.w, source.h)
        || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(backdrop.d.len())
        || backdrop.d.len() != source.d.len()
    {
        return Err("alpha_composite needs matching, valid RGBA frames".into());
    }
    if w == 0 || h == 0 {
        return Ok(backdrop);
    }
    // New graph node: linear means linear even in an old project's graph.
    // Managed projects already have linear working buffers.
    let encoded = s.linear && crate::quality::working_space().0;
    let stride = w * 4;
    let row_kernel=|y:usize,row:&mut [f32]|{
        if y % 16 == 0 {
            crate::guard::check();
        }
        let other = &source.d[y * stride..(y + 1) * stride];
        for (d, src) in row.chunks_exact_mut(4).zip(other.chunks_exact(4)) {
            pixel(d, src, s.op, s.opacity, encoded);
        }
    };
    if parallel{
        crate::par::rows_mut(&mut backdrop.d,stride,row_kernel);
    }else{
        for (y,row) in backdrop.d.chunks_exact_mut(stride).enumerate(){row_kernel(y,row);}
    }
    Ok(backdrop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_linear_graph_does_not_apply_an_extra_srgb_transfer() {
        let _q = crate::quality::enter_frame(true, 1, true, 3);
        let mut d = Frame::new(1, 1);
        let mut s = Frame::new(1, 1);
        d.d.copy_from_slice(&[2., -0.5, 0., 1.]);
        s.d.copy_from_slice(&[-0.5, 1.5, 1., 0.5]);
        let out = apply(d, &s, &serde_json::json!({}), 0.).unwrap();
        assert_eq!(out.d, [0.75, 0.5, 0.5, 1.]);
    }
}
