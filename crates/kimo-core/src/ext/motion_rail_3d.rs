//! Author a sparse XYZ rail using the same time/value handles the renderer,
//! project files, key editor, and expression sampler already understand.
//! This is layer/camera translation, not an orientation or world-speed solver.

use super::kit::*;
use crate::keyframe::{Ease, Handle, Key, Prop};

type Point = (f64, [f64; 3]);
const MAX_POINTS: usize = 16_384;

fn point_list(a: &Value) -> Result<Vec<Point>, String> {
    let rows = a["waypoints"]
        .as_array()
        .ok_or("waypoints must be an array")?;
    if !(2..=MAX_POINTS).contains(&rows.len()) {
        return Err(format!("expected 2..={MAX_POINTS} waypoints"));
    }
    let mut points: Vec<Point> = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let coord = |name: &str| {
            row[name]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("waypoints[{i}].{name} must be finite"))
        };
        let t = coord("t")?;
        if t < 0.0 || points.last().is_some_and(|p| t - p.0 <= 1e-6) {
            return Err(format!(
                "waypoints[{i}].t must be nonnegative and increase by more than 1e-6 seconds"
            ));
        }
        points.push((t, [coord("x")?, coord("y")?, coord("z")?]));
    }
    Ok(points)
}

// Shape-preserving Hermite tangents (weighted harmonic mean on unequal
// intervals, zero at a turnaround or plateau). The two handles at a knot
// encode the SAME physical velocity even when their time offsets differ.
fn axis_curve(
    points: &[Point],
    axis: usize,
    smooth: bool,
    stop_ends: bool,
) -> Result<Prop, String> {
    let last = points.len() - 1;
    let mut prop = Prop::new(points[0].1[axis]);
    prop.keys.reserve(points.len());
    let slope =
        |i: usize| (points[i + 1].1[axis] - points[i].1[axis]) / (points[i + 1].0 - points[i].0);
    for (i, &(t, xyz)) in points.iter().enumerate() {
        let mut key = Key {
            t,
            v: xyz[axis],
            ease: Ease::Linear,
            bez: None,
            inn: None,
            out: None,
        };
        if smooth {
            let v = if stop_ends && (i == 0 || i == last) {
                0.0
            } else if i == 0 {
                slope(0)
            } else if i == last {
                slope(last - 1)
            } else {
                let (left, right) = (slope(i - 1), slope(i));
                if left == 0.0 || right == 0.0 || left.signum() != right.signum() {
                    0.0
                } else {
                    let h0 = t - points[i - 1].0;
                    let h1 = points[i + 1].0 - t;
                    let w = (1.0 + h1 / (h0 + h1)) / 3.0;
                    // Scale both reciprocal terms by the smaller slope. This
                    // avoids overflow in 1/slope for near-flat coordinates.
                    let small = left.abs().min(right.abs());
                    small / (w * (small / left) + (1.0 - w) * (small / right))
                }
            };
            let handle = |h: f64| {
                let dt = h / 3.0;
                let dv = dt * v;
                if dv.is_finite() {
                    Ok(Handle { dt, dv })
                } else {
                    Err("waypoints imply a non-finite tangent; reduce coordinate range")
                }
            };
            if i > 0 {
                key.inn = Some(handle(t - points[i - 1].0)?);
            }
            if i < last {
                key.out = Some(handle(points[i + 1].0 - t)?);
            }
        }
        prop.keys.push(key);
    }
    Ok(prop)
}

fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let camera = a
        .get("camera")
        .map(|x| x.as_bool().ok_or("camera must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let clip = a
        .get("clip_id")
        .map(|x| x.as_str().ok_or("clip_id must be a string"))
        .transpose()?;
    if camera == clip.is_some() {
        return Err("choose exactly one target: clip_id or camera:true".into());
    }
    let replace = a
        .get("replace")
        .map(|x| x.as_bool().ok_or("replace must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let stop = a
        .get("stop_ends")
        .map(|x| x.as_bool().ok_or("stop_ends must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let mode = match a.get("interpolation") {
        None => "monotone",
        Some(x) => x
            .as_str()
            .ok_or("interpolation must be monotone or linear")?,
    };
    if !["monotone", "linear"].contains(&mode) || (stop && mode == "linear") {
        return Err("use monotone or linear interpolation; stop_ends requires monotone".into());
    }
    let points = point_list(a)?;
    let fields = if camera {
        ["cam_x", "cam_y", "cam_z"]
    } else {
        ["x", "y", "pos_z"]
    };
    if let Some(id) = clip {
        let c = ss
            .project
            .find_clip(id)
            .ok_or_else(|| format!("no clip '{id}'"))?;
        if c.motion_path.is_some() {
            return Err("remove the existing 2D motion path before authoring a 3D rail".into());
        }
        let is_axis = |p: &str| fields.contains(&p);
        if ss
            .project
            .links
            .iter()
            .any(|l| l.clip_id == id && l.effect_id.is_none() && is_axis(&l.property))
            || ss
                .project
                .expr_scripts
                .iter()
                .any(|e| e.clip_id == id && e.effect_id.is_none() && is_axis(&e.property))
        {
            return Err(
                "position is driven by a live link or script; unlink it before authoring a rail"
                    .into(),
            );
        }
    }
    let curves = [
        axis_curve(&points, 0, mode == "monotone", stop)?,
        axis_curve(&points, 1, mode == "monotone", stop)?,
        axis_curve(&points, 2, mode == "monotone", stop)?,
    ];
    let props = match clip {
        None => &mut ss.project.camera,
        Some(id) => {
            &mut ss
                .project
                .find_clip_mut(id)
                .ok_or("clip no longer exists")?
                .props
        }
    };
    if !replace
        && fields.iter().any(|f| {
            props
                .get(*f)
                .is_some_and(|p| !p.keys.is_empty() || !p.expr.is_empty())
        })
    {
        return Err(
            "position already has animation; replace:true replaces all three position curves"
                .into(),
        );
    }
    for (f, curve) in fields.into_iter().zip(curves) {
        props.insert(f.to_string(), curve);
    }
    if let Some(id) = clip {
        crate::three_d::force_3d(ss.project.find_clip_mut(id).expect("validated clip"));
    }
    Ok(
        json!({"clip_id":clip, "camera":camera, "properties":fields, "waypoints":points.len(),
        "interpolation":mode, "stop_ends":stop, "range":[points[0].0, points[points.len()-1].0]}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![Command {
        name:"set_motion_rail_3d",
        description:"Author editable 3D translation waypoints for one clip (local seconds) or the project camera (timeline seconds). XYZ in canvas pixel units, +Z away at the default camera. Time-accurate sparse curves, not frame baking. Monotone cubic is C1 across interiors and does not overshoot on any axis; stop_ends adds rest-to-rest easing. Linear preserves straight segments. Does not rotate the target or guarantee constant spatial speed. Existing animated position curves require replace:true; live links/scripts and 2D paths must be removed first.",
        mutates:true, run,
        schema:obj(vec![("clip_id",s("target layer; omit for camera")),("camera",json!({"type":"boolean"})),
            ("waypoints",json!({"type":"array","minItems":2,"maxItems":MAX_POINTS,"items":{"type":"object","properties":{"t":{"type":"number","minimum":0},"x":{"type":"number"},"y":{"type":"number"},"z":{"type":"number"}},"required":["t","x","y","z"]}})),
            ("interpolation",json!({"type":"string","enum":["monotone","linear"]})),
            ("stop_ends",json!({"type":"boolean"})),("replace",json!({"type":"boolean"}))],&["waypoints"]),
    }]
}
