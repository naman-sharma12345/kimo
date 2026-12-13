use super::{composite, num, str_param, value_to_prop, Frame, Value};
use crate::quality::{oklab, oklab_inv};

pub(super) fn gen_gradient(w: usize, h: usize, params: &Value, t: f64) -> Result<Frame, String> {
    let angle = num(params, "angle_deg", 0., t)?.to_radians() as f32;
    let kind = str_param(params, "kind", "linear");
    let space = str_param(params, "space", "native");
    if !matches!(kind, "linear" | "radial" | "conic") {
        return Err("invalid gradient kind".into());
    }
    if !matches!(space, "native" | "linear" | "oklab") {
        return Err("invalid gradient space".into());
    }
    let current = crate::quality::v10();
    let encoded = space != "native" && (!current || crate::quality::encoded());
    if space == "oklab" && !encoded {
        return Err("oklab gradients require sRGB working colour".into());
    }
    let cx = num(params, "cx", 0.5, t)? as f32;
    let cy = num(params, "cy", 0.5, t)? as f32;
    let radius = num(params, "radius", 0.5, t)? as f32;
    if radius <= 0. {
        return Err("gradient radius must be positive".into());
    }
    let defaults = serde_json::json!([[0, [0, 0, 0]], [1, [1, 1, 1]]]);
    let raw = params
        .get("stops")
        .unwrap_or(&defaults)
        .as_array()
        .filter(|v| (2..=64).contains(&v.len()))
        .ok_or("gradient needs 2..64 stops")?;
    let eval = |v: &Value| -> Result<f32, String> {
        let x = value_to_prop(v)?.at(t) as f32;
        if x.is_finite() {
            Ok(x)
        } else {
            Err("nonfinite gradient stop".into())
        }
    };
    let mut stops = Vec::with_capacity(raw.len());
    for s in raw {
        let pos = eval(s.get(0).ok_or("gradient stop needs a position")?)?;
        let c = s
            .get(1)
            .and_then(Value::as_array)
            .filter(|c| (3..=4).contains(&c.len()))
            .ok_or("gradient stop needs RGB or RGBA")?;
        let rgb = [eval(&c[0])?, eval(&c[1])?, eval(&c[2])?].map(|v| composite::decode(v, encoded));
        let rgb = if space == "oklab" { oklab(rgb) } else { rgb };
        let a = c.get(3).map(eval).transpose()?.unwrap_or(1.).clamp(0., 1.);
        stops.push((pos, rgb, a));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (uy, ux) = angle.sin_cos();
    let (wf, hf) = (w as f32, h as f32);
    let offset = if current { 0.5 } else { 0. };
    let mut f = Frame::new(w, h);
    crate::par::rows_mut(&mut f.d, 4 * w, |y, row| {
        let dy = (y as f32 + offset) / hf - cy;
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let dx = (x as f32 + offset) / wf - cx;
            let u = match kind {
                "radial" => (dx * wf).hypot(dy * hf) / (radius * wf.min(hf)),
                "conic" => {
                    (((dy * hf).atan2(dx * wf) - angle) / std::f32::consts::TAU).rem_euclid(1.)
                }
                _ => (dx * ux + dy * uy + 0.5).clamp(0., 1.),
            };
            let i = stops.partition_point(|s| s.0 <= u);
            let a = stops[i.saturating_sub(1)];
            let b = stops[i.min(stops.len() - 1)];
            let k = if b.0 > a.0 {
                (u - a.0) / (b.0 - a.0)
            } else {
                0.
            };
            let alpha = a.2 + (b.2 - a.2) * k;
            if alpha <= 0. {
                continue;
            }
            let weight = k * b.2 / alpha;
            let c = std::array::from_fn(|j| a.1[j] + (b.1[j] - a.1[j]) * weight);
            let rgb = if space == "oklab" { oklab_inv(c) } else { c };
            for j in 0..3 {
                p[j] = composite::encode(rgb[j], encoded);
            }
            p[3] = alpha;
        }
    });
    Ok(f)
}
