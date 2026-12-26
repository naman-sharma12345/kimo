//! Reconstruct contaminated straight RGB in a cutout by extending trusted
//! interior foreground colours. Never grows, blurs or otherwise edits alpha.
use super::{clone_frame, composite, Frame, GNode, Value};
mod nearest;

struct Settings {
    radius: f64,
    core: f32,
    strength: f32,
    padding: bool,
}

fn settings(p: &Value) -> Result<Settings, String> {
    let obj = p
        .as_object()
        .ok_or("edge_extend params must be an object")?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "radius" | "core_alpha" | "strength" | "target"
        ) {
            return Err(format!("unknown edge_extend parameter '{key}'"));
        }
    }
    let number = |k: &str, default, lo, hi| -> Result<f64, String> {
        match obj.get(k) {
            None => Ok(default),
            Some(v) => v
                .as_f64()
                .filter(|v| v.is_finite() && (lo..=hi).contains(v))
                .ok_or_else(|| format!("edge_extend {k} must be a static number in {lo}..={hi}")),
        }
    };
    let padding = match obj.get("target").map(Value::as_str) {
        None | Some(Some("fringe")) => false,
        Some(Some("fringe_and_padding")) => true,
        _ => return Err("edge_extend target must be fringe or fringe_and_padding".into()),
    };
    Ok(Settings {
        radius: number("radius", 8., 0., 4096.)?,
        core: number("core_alpha", 0.95, 0.000001, 1.)? as f32,
        strength: number("strength", 1., 0., 1.)? as f32,
        padding,
    })
}

pub(super) fn validate(n: &GNode) -> Result<(), String> {
    if let Some(k) = n.inputs.keys().find(|k| k.as_str() != "source") {
        return Err(format!("unexpected edge_extend input '{k}'"));
    }
    settings(&n.params).map(|_| ())
}

pub(super) fn apply(src: &Frame, params: &Value) -> Result<Frame, String> {
    let s = settings(params)?;
    let expected = src.w.checked_mul(src.h).and_then(|n| n.checked_mul(4));
    if expected != Some(src.d.len()) {
        return Err("edge_extend: source dimensions do not match RGBA storage".into());
    }
    let mut out = clone_frame(src);
    if s.radius == 0. || s.strength == 0. {
        return Ok(out);
    }
    let encoded = crate::quality::encoded();
    let donor =
        |p: &[f32]| p[3].is_finite() && p[3] >= s.core && p[..3].iter().all(|v| v.is_finite());
    let target = |a: f32| a >= 0. && a < s.core && (s.padding || a > 0.);
    // Fully opaque plates and empty/unusable mattes are common. Pass those
    // through without allocating a full-frame index slab.
    let (mut has_donor, mut has_target) = (false, false);
    for p in src.d.chunks_exact(4) {
        has_donor = has_donor || donor(p);
        has_target |= target(p[3]);
        if has_target && has_donor {
            break;
        }
    }
    if !has_target || !has_donor {
        return Ok(out);
    }
    nearest::visit(
        src.w,
        src.h,
        s.radius,
        |i| donor(&src.d[4 * i..4 * i + 4]),
        |i, winner| {
            let d = &mut out.d[i * 4..i * 4 + 4];
            if !target(d[3]) {
                return;
            }
            let rgb = &src.d[winner * 4..winner * 4 + 3];
            if s.strength == 1. {
                d[..3].copy_from_slice(rgb); // preserves extended & signed HDR exactly
            } else {
                for c in 0..3 {
                    let a = composite::decode(d[c], encoded);
                    let b = composite::decode(rgb[c], encoded);
                    d[c] = composite::encode(a * (1. - s.strength) + b * s.strength, encoded);
                }
            }
        },
    )?;
    Ok(out)
}
