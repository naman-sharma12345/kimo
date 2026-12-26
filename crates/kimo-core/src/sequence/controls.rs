//! Authored reusable-source controls and independent instance values. Targets
//! are direct canonical layers, never projected IDs or arbitrary JSON paths.
use crate::model::{Clip, Project, Source};
use crate::sequence::Sequence;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_CONTROLS: usize = 64;
const MAX_TEXT_BYTES: usize = 4096;
const MAX_INSTANCE_TEXT: usize = 16 << 10;
pub(crate) const MAX_PROJECT_OVERRIDE_TEXT: usize = 8 << 20;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Text(String),
    Number(f64),
    Color([f64; 3]),
}
pub type Overrides = BTreeMap<String, Value>;
pub type Definitions = BTreeMap<String, Definition>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSlot {
    Solid,
    Text,
    ShapeFill,
    ShapeStroke,
    GradientStart,
    GradientEnd,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Text {
        clip_id: String,
    },
    Color {
        clip_id: String,
        slot: ColorSlot,
    },
    Property {
        clip_id: String,
        property: String,
        min: f64,
        max: f64,
    },
    EffectParam {
        clip_id: String,
        effect_id: String,
        param: String,
        min: f64,
        max: f64,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub label: String,
    pub target: Target,
}
impl Target {
    pub fn clip_id(&self) -> &str {
        match self {
            Self::Text { clip_id }
            | Self::Color { clip_id, .. }
            | Self::Property { clip_id, .. }
            | Self::EffectParam { clip_id, .. } => clip_id,
        }
    }
    pub(crate) fn remap(&mut self, ids: &BTreeMap<String, String>) -> Result<(), String> {
        let id = match self {
            Self::Text { clip_id }
            | Self::Color { clip_id, .. }
            | Self::Property { clip_id, .. }
            | Self::EffectParam { clip_id, .. } => clip_id,
        };
        *id = ids
            .get(id)
            .ok_or("template control target missing during source transfer")?
            .clone();
        Ok(())
    }
    fn key(&self) -> String {
        match self {
            Self::Text { .. } => "text".into(),
            Self::Color { slot, .. } => format!("color/{slot:?}"),
            Self::Property { property, .. } => format!("property/{property}"),
            Self::EffectParam {
                effect_id, param, ..
            } => format!("effect/{effect_id}/{param}"),
        }
    }
    fn bounds(&self) -> Option<(f64, f64)> {
        match self {
            Self::Property { min, max, .. } | Self::EffectParam { min, max, .. } => {
                Some((*min, *max))
            }
            _ => None,
        }
    }
}
fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 64
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn direct<'a>(seq: &'a Sequence, id: &str) -> Result<&'a Clip, String> {
    seq.tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == id)
        .map(|x| &**x)
        .ok_or_else(|| format!("template control target '{id}' is not a direct canonical layer"))
}
fn color(c: &Source, slot: ColorSlot) -> Result<[f64; 3], String> {
    match (c, slot) {
        (Source::Solid { color }, ColorSlot::Solid)
        | (Source::Text { color, .. }, ColorSlot::Text) => Ok(*color),
        (Source::Shape { fill, .. }, ColorSlot::ShapeFill) => Ok(*fill),
        (Source::Shape { stroke_color, .. }, ColorSlot::ShapeStroke) => Ok(*stroke_color),
        (Source::Gradient { c1, .. }, ColorSlot::GradientStart) => Ok(*c1),
        (Source::Gradient { c2, .. }, ColorSlot::GradientEnd) => Ok(*c2),
        _ => Err("template color control does not match the layer's authored color slot".into()),
    }
}
fn static_value(p: &crate::keyframe::Prop) -> Result<f64, String> {
    if !p.base.is_finite() || !p.keys.is_empty() || !p.expr.is_empty() {
        return Err("template scalar control requires an authored finite static value, not a keyframed or expression-driven target".into());
    }
    Ok(p.base)
}
fn safe_property(property: &str, min: f64, max: f64) -> bool {
    match property {
        "opacity" | "fill_alpha" | "stroke_alpha" | "reveal" => min >= 0. && max <= 1.,
        "scale" => min > 0. && max <= 10000.,
        "x" | "y" | "rotation" | "rot_x" | "rot_y" | "pos_z" | "gradient_angle" => true,
        _ => false,
    }
}
pub(crate) fn default_value(seq: &Sequence, definition: &Definition) -> Result<Value, String> {
    let c = direct(seq, definition.target.clip_id())?;
    if c.props
        .get("audio_only")
        .is_some_and(|v| v.base >= 0.5 || !v.keys.is_empty() || !v.expr.is_empty())
    {
        return Err("picture template controls cannot target an audio-only layer".into());
    }
    let val = match &definition.target {
        Target::Text { .. } => {
            let Source::Text { text, .. } = &c.source else {
                return Err("text control requires a canonical text layer".into());
            };
            if c.text_fx
                .as_ref()
                .is_some_and(|f| !f.text_keys.is_empty() || !f.runs.is_empty())
            {
                return Err("text controls cannot replace authored source text keys or indexed text styling runs".into());
            }
            Value::Text(text.clone())
        }
        Target::Color { slot, .. } => {
            if *slot == ColorSlot::Text
                && c.text_fx.as_ref().is_some_and(|f| {
                    !f.layers.is_empty()
                        || f.gradient.is_some()
                        || f.runs.iter().any(|r| r.color.is_some())
                })
            {
                return Err("base text color is replaced by authored shading/gradient/range colors; expose a plain text fill instead".into());
            }
            if *slot == ColorSlot::ShapeStroke
                && matches!(&c.source,Source::Shape{stroke_width,..} if *stroke_width<=0.)
            {
                return Err("shape stroke color control requires an authored visible stroke".into());
            }
            Value::Color(color(&c.source, *slot)?)
        }
        Target::Property {
            property, min, max, ..
        } => {
            if !safe_property(property, *min, *max) {
                return Err(
                    "unsupported template property or bounds outside its safe domain".into(),
                );
            }
            let source_uses = match property.as_str() {
                "fill_alpha" => matches!(
                    c.source,
                    Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. }
                ),
                "stroke_alpha" => {
                    matches!(&c.source,Source::Shape{stroke_width,..} if *stroke_width>0.)
                }
                "reveal" => matches!(c.source, Source::Text { .. }),
                "gradient_angle" => {
                    matches!(c.source, Source::Gradient { .. })
                        && !c.props.get("gradient_radial").is_some_and(|v| {
                            v.base >= 0.5 || !v.keys.is_empty() || !v.expr.is_empty()
                        })
                }
                "opacity" => true,
                _ => !matches!(c.source, Source::Adjustment),
            };
            if !source_uses {
                return Err(
                    "this canonical layer does not render the requested template property".into(),
                );
            }

            Value::Number(static_value(
                c.props
                    .get(property)
                    .ok_or("control property must already be authored")?,
            )?)
        }
        Target::EffectParam {
            effect_id, param, ..
        } => {
            let e = c
                .effects
                .iter()
                .find(|e| e.id == *effect_id)
                .ok_or("template effect is not on the canonical target layer")?;
            let safe = matches!(
                param.as_str(),
                "mix"
                    | "amount"
                    | "intensity"
                    | "strength"
                    | "radius"
                    | "threshold"
                    | "opacity"
                    | "exposure"
                    | "contrast"
                    | "saturation"
                    | "temperature"
                    | "tint"
                    | "hue"
                    | "feather"
                    | "softness"
                    | "glow"
                    | "gain"
                    | "gamma"
                    | "lift"
                    | "gain_r"
                    | "gain_g"
                    | "gain_b"
                    | "lift_r"
                    | "lift_g"
                    | "lift_b"
                    | "gamma_r"
                    | "gamma_g"
                    | "gamma_b"
            );
            let registered = crate::effects::CATALOG
                .iter()
                .chain(crate::effects2::CATALOG2.iter())
                .chain(crate::color::catalog3().iter())
                .any(|(kind, _, params)| *kind == e.kind && params.iter().any(|p| p.0 == param));
            let normalized = matches!(param.as_str(), "mix" | "opacity");
            let bounds = definition.target.bounds().unwrap();
            if !safe
                || !registered
                || (normalized && (bounds.0 < 0. || bounds.1 > 1.))
                || (param == "gamut" && e.strings.contains_key("bound_linear_gamut"))
                || param.starts_with('_')
            {
                return Err(
                    "structural/bound effect parameters cannot be exposed as template controls"
                        .into(),
                );
            }
            Value::Number(static_value(
                e.params
                    .get(param)
                    .ok_or("effect control parameter must already be authored")?,
            )?)
        }
    };
    validate_value(definition, &val)?;
    Ok(val)
}
pub(crate) fn validate_value(def: &Definition, val: &Value) -> Result<(), String> {
    if let Some((min, max)) = def.target.bounds() {
        if !min.is_finite() || !max.is_finite() || min > max || min.abs() > 1e6 || max.abs() > 1e6 {
            return Err("template scalar bounds must be finite, ordered and within +/-1e6".into());
        }
        if !matches!(val,Value::Number(v) if v.is_finite()&&*v>=min&&*v<=max) {
            return Err(format!(
                "template control '{}' needs a numeric value in [{min}, {max}]",
                def.label
            ));
        }
    } else {
        match (&def.target, val) {
            (Target::Text { .. }, Value::Text(v)) if v.len() <= MAX_TEXT_BYTES => {}
            (Target::Color { .. }, Value::Color(v))
                if v.iter().all(|x| x.is_finite() && (0. ..=1.).contains(x)) => {}
            _ => {
                return Err(format!(
                    "invalid value type/range for template control '{}'",
                    def.label
                ))
            }
        }
    }
    Ok(())
}
pub(crate) fn validate_definitions(seq: &Sequence) -> Result<(), String> {
    if seq.controls.len() > MAX_CONTROLS {
        return Err("at most 64 controls on a reusable source".into());
    }
    let mut targets = BTreeSet::new();
    for (id, def) in &seq.controls {
        if !valid_key(id)
            || def.label.trim().is_empty()
            || def.label.len() > 128
            || def.label.chars().any(char::is_control)
        {
            return Err(format!("invalid template control identity '{id}'"));
        }
        if !targets.insert((def.target.clip_id(), def.target.key())) {
            return Err("multiple template controls cannot write the same canonical target".into());
        }
        default_value(seq, def)?;
    }
    Ok(())
}
fn text_bytes(values: &Overrides) -> usize {
    values
        .values()
        .map(|v| match v {
            Value::Text(s) => s.len(),
            _ => 0,
        })
        .fold(0usize, usize::saturating_add)
}
pub(crate) fn charge(values: &Overrides, budget: &mut usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(text_bytes(values))
        .ok_or("template instance override text exceeds 8 MiB project budget")?;
    Ok(())
}
pub(crate) fn validate_overrides(seq: &Sequence, values: &Overrides) -> Result<(), String> {
    if values.len() > MAX_CONTROLS || text_bytes(values) > MAX_INSTANCE_TEXT {
        return Err("template instance exceeds 64 controls or 16 KiB override text".into());
    }
    for (id, val) in values {
        let def = seq.controls.get(id).ok_or_else(|| {
            format!("unknown template control '{id}'; reset incompatible instance overrides first")
        })?;
        validate_value(def, val)?;
    }
    Ok(())
}
pub(crate) fn compatible(
    old: &Sequence,
    new: &Sequence,
    key: &str,
    same_source: bool,
) -> Result<(), String> {
    let a = old
        .controls
        .get(key)
        .ok_or_else(|| format!("old template control '{key}' missing"))?;
    let b = new.controls.get(key).ok_or_else(|| {
        format!(
            "template control '{key}' is not in the replacement source; reset its override first"
        )
    })?;
    let identity = !same_source || a.target.clip_id() == b.target.clip_id();
    let contract = match (&a.target, &b.target) {
        (Target::Text { .. }, Target::Text { .. }) => true,
        (Target::Color { slot: x, .. }, Target::Color { slot: y, .. }) => x == y,
        (
            Target::Property {
                property: x,
                min: a,
                max: b,
                ..
            },
            Target::Property {
                property: y,
                min: c,
                max: d,
                ..
            },
        ) => x == y && a == c && b == d,
        (
            Target::EffectParam {
                clip_id: x,
                effect_id: e,
                param: p,
                min: a,
                max: b,
            },
            Target::EffectParam {
                clip_id: y,
                effect_id: f,
                param: q,
                min: c,
                max: d,
            },
        ) => {
            let u = direct(old, x)?
                .effects
                .iter()
                .find(|v| v.id == *e)
                .ok_or("old template effect disappeared")?;
            let v = direct(new, y)?
                .effects
                .iter()
                .find(|v| v.id == *f)
                .ok_or("new template effect disappeared")?;
            (!same_source || e == f) && u.kind == v.kind && p == q && a == c && b == d
        }
        _ => false,
    };
    if !identity || !contract {
        return Err(format!(
            "template control '{key}' changed target contract; reset its instance override first"
        ));
    }
    Ok(())
}
pub(crate) fn apply(c: &mut Clip, def: &Definition, val: &Value) -> Result<(), String> {
    validate_value(def, val)?;
    match (&def.target, val) {
        (Target::Text { .. }, Value::Text(v)) => {
            if let Source::Text { text, .. } = &mut c.source {
                *text = v.clone()
            } else {
                return Err("template text target changed type".into());
            }
        }
        (Target::Color { slot, .. }, Value::Color(v)) => match (&mut c.source, *slot) {
            (Source::Solid { color }, ColorSlot::Solid)
            | (Source::Text { color, .. }, ColorSlot::Text) => *color = *v,
            (Source::Shape { fill, .. }, ColorSlot::ShapeFill) => *fill = *v,
            (Source::Shape { stroke_color, .. }, ColorSlot::ShapeStroke) => *stroke_color = *v,
            (Source::Gradient { c1, .. }, ColorSlot::GradientStart) => *c1 = *v,
            (Source::Gradient { c2, .. }, ColorSlot::GradientEnd) => *c2 = *v,
            _ => return Err("template color target changed type".into()),
        },
        (Target::Property { property, .. }, Value::Number(v)) => {
            c.props
                .get_mut(property)
                .ok_or("template property disappeared")?
                .base = *v;
        }
        (
            Target::EffectParam {
                effect_id, param, ..
            },
            Value::Number(v),
        ) => {
            c.effects
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .and_then(|e| e.params.get_mut(param))
                .ok_or("template effect parameter disappeared")?
                .base = *v;
        }
        _ => return Err("template target/value mismatch".into()),
    }
    Ok(())
}
pub(crate) fn has_controls(p: &Project) -> bool {
    if p.editorial
        .sequences
        .values()
        .any(|s| !s.controls.is_empty())
    {
        return true;
    }
    if p.editorial
        .sequence_versions
        .values()
        .flat_map(|vs| vs.values())
        .flat_map(|v| v.sources.values())
        .any(|s| !s.controls.is_empty())
    {
        return true;
    }
    fn has(ts: &[crate::model::Track]) -> bool {
        ts.iter().flat_map(|t| &t.clips).any(|c| match &c.source {
            Source::Precomp {
                tracks, overrides, ..
            } => !overrides.is_empty() || has(tracks),
            _ => false,
        })
    }
    has(&p.tracks)
}
