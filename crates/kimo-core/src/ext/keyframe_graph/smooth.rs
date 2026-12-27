//! Nonuniform shape-preserving cubic Hermite interpolation, stored in the
//! ordinary editable key handles. No new project format or render path.
use super::*;
use crate::keyframe::Ease;

pub(super) fn apply(ss: &mut Session, args: &Value) -> Result<Value, String> {
    let tension = match args.get("tension") {
        None => 0.0,
        Some(v) => v
            .as_f64()
            .filter(|x| (0.0..=1.0).contains(x))
            .ok_or("tension must be a number from 0 to 1")?,
    };
    let linear = match args.get("endpoints").map(Value::as_str) {
        None | Some(Some("rest")) => false,
        Some(Some("linear")) => true,
        _ => return Err("endpoints must be rest or linear".into()),
    };
    let clip = str_arg(args, "clip_id")?;
    let property = str_arg(args, "property")?;
    let effect = args
        .get("effect_id")
        .map(|e| e.as_str().ok_or("effect_id must be a string"))
        .transpose()?;
    let matches = |c: &str, p: &str, e: Option<&str>| c == clip && p == property && e == effect;
    if ss
        .project
        .expr_scripts
        .iter()
        .any(|x| matches(&x.clip_id, &x.property, x.effect_id.as_deref()))
        || ss
            .project
            .links
            .iter()
            .any(|x| matches(&x.clip_id, &x.property, x.effect_id.as_deref()))
    {
        return Err("remove the live expression or property link before smoothing".into());
    }
    let p = prop_mut(ss, args)?;
    if !p.expr.is_empty() {
        return Err("remove property expressions before smoothing".into());
    }
    if p.keys.len() < 2 {
        return Err("smoothing requires at least two keys".into());
    }

    let mut segments = Vec::with_capacity(p.keys.len() - 1);
    for pair in p.keys.windows(2) {
        let dt = pair[1].t - pair[0].t;
        let slope = (pair[1].v - pair[0].v) / dt;
        if !dt.is_finite() || dt < 1e-9 || !slope.is_finite() {
            return Err("invalid key spacing or velocity".into());
        }
        segments.push((dt, slope, pair[0].ease == Ease::Hold));
    }
    let count = segments.iter().filter(|s| !s.2).count();
    if count == 0 {
        return Err("all segments are holds".into());
    }

    // PCHIP's weighted harmonic mean of adjacent slopes. At a reversal,
    // plateau or hold, both adjacent curves meet with zero velocity.
    let mut speeds = vec![0.0; p.keys.len()];
    if linear {
        speeds[0] = segments[0].1;
        speeds[segments.len()] = segments[segments.len() - 1].1;
    }
    for (i, pair) in segments.windows(2).enumerate() {
        let [(h0, d0, hold0), (h1, d1, hold1)] = [pair[0], pair[1]];
        if hold0 || hold1 || d0 == 0.0 || d1 == 0.0 || d0.signum() != d1.signum() {
            continue;
        }
        let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
        speeds[i + 1] = (w0 + w1) / (w0 / d0 + w1 / d1);
    }
    for (i, (dt, _, hold)) in segments.into_iter().enumerate() {
        if hold {
            continue;
        }
        let handle = |v: f64| -> Result<Handle, String> {
            let dt = dt / 3.0;
            let dv = v * (1.0 - tension) * dt;
            if !dv.is_finite() {
                return Err("handle would overflow".into());
            }
            Ok(Handle { dt, dv })
        };
        p.keys[i].out = Some(handle(speeds[i])?);
        p.keys[i + 1].inn = Some(handle(speeds[i + 1])?);
        p.keys[i].bez = None;
        p.keys[i].ease = Ease::Linear;
    }
    Ok(json!({"keys":p.keys.len(),"smoothed_segments":count,"holds":p.keys.len()-1-count}))
}
