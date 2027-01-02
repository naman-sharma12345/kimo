//! W29: a narrow ordinary-compositor profile on top of W28's verified raw
//! source clock. No source samples, timestamps, masks or effect results are
//! baked into the decode cache. Everything not explicitly admitted still
//! passes through the identical W27/W28 strict picture checks.
use super::{has_binding, has_managed_project, has_retimed_clip, Clip, Project, Source};
use crate::{keyframe::Prop, model::Effect};
use std::{borrow::Cow, collections::BTreeSet};

fn active(c: &Clip) -> bool {
    !c.effects.is_empty()
        || [("x", 0.), ("y", 0.), ("opacity", 1.)]
            .iter()
            .any(|(k, default)| c.props.get(*k).is_some_and(|v| v.base != *default))
}

pub(crate) fn has_creative_project(p: &Project) -> bool {
    has_managed_project(p)
        && p.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .any(|c| matches!(&c.source,Source::Media{asset} if has_binding(p,asset)) && active(c))
}

fn constant(v: &Prop) -> bool {
    v.base.is_finite() && v.keys.is_empty() && v.expr.is_empty()
}

pub(super) fn grade(e: &Effect, gamut: usize) -> Result<(), String> {
    if e.kind != "linear_grade"
        || !e
            .params
            .get("gamut")
            .is_some_and(|v| constant(v) && v.base == gamut as f64)
        || e.strings
            .iter()
            .any(|(k, v)| k != "bound_linear_gamut" || v != &gamut.to_string())
    {
        return Err("creative native VFR requires one static native linear_grade with explicit matching working gamut; no refs, wrappers or alternate effects".into());
    }
    for (name, v) in &e.params {
        let x = v.base;
        let in_range = match name.as_str() {
            "exposure" => (-20. ..=20.).contains(&x),
            "gain_r" | "gain_g" | "gain_b" => (0. ..=100.).contains(&x),
            "offset" => (-16. ..=16.).contains(&x),
            "contrast" | "saturation" => x == 1.,
            // Pivot is mathematically unused in this affine-only profile.
            "pivot" => x == 0.18,
            "gamut" => x == gamut as f64,
            _ => false,
        };
        if !constant(v) || !in_range {
            return Err(format!("creative native VFR linear_grade parameter '{name}' is animated, unknown or outside the static affine profile"));
        }
    }
    Ok(())
}

/// Only the checked properties and grade are neutralized in this temporary
/// admission view. Rendering always receives the actual creative clip.
pub(super) fn admission_view<'a>(p: &Project, c: &'a Clip) -> Result<Cow<'a, Clip>, String> {
    if !active(c) || !has_managed_project(p) {
        return Ok(Cow::Borrowed(c));
    }
    if p.auto_motion_blur != 0. || c.mask.is_some() || p.occluders.contains_key(&c.id) {
        return Err("creative native VFR requires project auto_motion_blur=0; no clip masks, external occluders or mattes".into());
    }
    if !c
        .props
        .get("scale")
        .is_some_and(|v| constant(v) && v.base == 1.)
    {
        return Err("creative native VFR requires explicit static unity scale".into());
    }
    for (key, bound) in [("x", p.width), ("y", p.height)] {
        if c.props.get(key).is_some_and(|v| {
            !constant(v) || v.base.fract() != 0. || v.base.abs() > f64::from(bound)
        }) {
            return Err(format!("creative native VFR '{key}' must be a static integer pixel translation within one canvas extent"));
        }
    }
    if !c.props.get("opacity").is_some_and(|v| { // xform-lint: ok: validate authored static data; final placement/blend still uses resolved xprop.
        constant(v) && (0. ..=1.).contains(&v.base) && (v.base == 0. || v.base as f32 > 0.)
    }) {
        return Err("creative native VFR requires explicit static opacity 0..1 representable as nonzero FLOAT32 when positive".into());
    }
    match c.effects.as_slice() {
        [] => (),
        [e] => grade(e, p.color_pipeline.working_gamut)?,
        _ => return Err("creative native VFR admits at most one native linear_grade".into()),
    }
    let mut plain = c.clone();
    for key in ["x", "y", "opacity"] {
        plain.props.remove(key);
    }
    plain.effects.clear();
    Ok(Cow::Owned(plain))
}

/// Layer-reference consumers can request other times or source stages. Do
/// not silently treat a creative VFR clip as their ordinary CFR donor.
pub(super) fn validate_consumers(p: &Project) -> Result<(), String> {
    if !has_managed_project(p) {
        return Ok(());
    }
    let ids: BTreeSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| {
            has_retimed_clip(p, c)
                || matches!(&c.source,Source::Media{asset} if has_binding(p,asset) && (active(c) || super::reviewed_aperture_asset(p,asset).is_some()))
        })
        .map(|c| c.id.as_str())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    if p.occluders.values().any(|o| ids.contains(o.src.as_str()))
        || p.links
            .iter()
            .any(|l| ids.contains(l.driver_clip_id.as_str()))
    {
        return Err(
            "creative/retimed native VFR cannot be a live property or adaptive occluder source"
                .into(),
        );
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        if c.parent.as_deref().is_some_and(|id| ids.contains(id))
            || crate::model::clip_refs(c)
                .iter()
                .any(|(_, id)| ids.contains(id.as_str()))
            || c.effects
                .iter()
                .any(|e| e.strings.values().any(|id| ids.contains(id.as_str())))
        {
            return Err(
                "creative native VFR cannot be a layer-reference, matte or parent source".into(),
            );
        }
    }
    Ok(())
}
