//! Persisted, explicitly authored 5.1 print graph. No guessed conversion
//! from a stereo project. Each strip is typed by its input and the graph
//! processes only FL FR FC LFE SL SR once converted at the ingress.
use crate::model::Track;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MASTER: &str = "master";
pub const MAX_BUSES: usize = 16;
pub const MAX_KEYS: usize = 4096;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Speaker {
    FL,
    FR,
    FC,
    LFE,
    SL,
    SR,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    #[serde(rename = "native_5_1")]
    Native5_1,
    StereoMix,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lfe: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GainKey {
    pub sample: u64,
    pub db: f64,
}
/// Piecewise-linear interpolation in dB on the absolute 48 kHz sample clock.
/// Before the first key hold its value; after the last key hold its value.
/// With no keys, use the base. No chunk-relative key seek or ramp reset.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gain {
    pub db: f64,
    pub keys: Vec<GainKey>,
}
impl Gain {
    pub fn validate(&self) -> Result<(), String> {
        validate_db(self.db)?;
        if self.keys.len() > MAX_KEYS {
            return Err("too many gain automation keys".into());
        }
        let mut prev = None;
        for k in &self.keys {
            validate_db(k.db)?;
            if prev.is_some_and(|s| s >= k.sample) || k.sample > 48000 * 86400 * 30 {
                return Err(
                    "gain keys need strictly increasing absolute samples within 30 days".into(),
                );
            }
            prev = Some(k.sample);
        }
        Ok(())
    }
    pub fn at_db(&self, sample: u64) -> f64 {
        let n = self.keys.partition_point(|k| k.sample <= sample);
        if n == 0 {
            return self.keys.first().map_or(self.db, |k| k.db);
        }
        let a = &self.keys[n - 1];
        let Some(b) = self.keys.get(n) else {
            return a.db;
        };
        a.db + (b.db - a.db) * (sample - a.sample) as f64 / (b.sample - a.sample) as f64
    }
    pub fn at(&self, sample: u64) -> f64 {
        10f64.powf(self.at_db(sample) / 20.)
    }
    pub fn unity(&self) -> bool {
        self.db == 0. && self.keys.is_empty()
    }
}
fn validate_db(db: f64) -> Result<(), String> {
    if db.is_finite() && (-96.0..=24.).contains(&db) {
        Ok(())
    } else {
        Err("gain dB must be finite in -96..24".into())
    }
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn master() -> String {
    MASTER.into()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Send {
    pub bus: String,
    #[serde(default)]
    pub gain: Gain,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Insert {
    /// Odd symmetric linear-phase kernel in a named speaker or all six.
    /// Centering uses look-ahead and compensates its integer group delay.
    Fir {
        coeffs: Vec<f64>,
        #[serde(default)]
        speaker: Option<Speaker>,
    },
    Compressor(Compressor),
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Detector {
    #[default]
    Peak,
    Rms,
}
/// A linked, feed-forward dB-domain compressor. The key can be the input
/// of this insert, or a named processed submix. One gain scales all speakers.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compressor {
    pub threshold_db: f64,
    pub ratio: f64,
    pub knee_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub lookahead_ms: f64,
    pub makeup_db: f64,
    pub detector: Detector,
    pub rms_ms: f64,
    pub detector_speakers: Vec<Speaker>,
    pub key_bus: Option<String>,
}
impl Default for Compressor {
    fn default() -> Self {
        Self {
            threshold_db: -18.,
            ratio: 4.,
            knee_db: 6.,
            attack_ms: 10.,
            release_ms: 100.,
            lookahead_ms: 0.,
            makeup_db: 0.,
            detector: Detector::Peak,
            rms_ms: 10.,
            detector_speakers: vec![
                Speaker::FL,
                Speaker::FR,
                Speaker::FC,
                Speaker::SL,
                Speaker::SR,
            ],
            key_bus: None,
        }
    }
}
impl Compressor {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value, lo, hi) in [
            ("threshold_db", self.threshold_db, -96., 0.),
            ("ratio", self.ratio, 1., 40.),
            ("knee_db", self.knee_db, 0., 24.),
            ("attack_ms", self.attack_ms, 0., 2000.),
            ("release_ms", self.release_ms, 0., 10000.),
            ("lookahead_ms", self.lookahead_ms, 0., 100.),
            ("makeup_db", self.makeup_db, -24., 24.),
            ("rms_ms", self.rms_ms, 1., 1000.),
        ] {
            if !value.is_finite() || !(lo..=hi).contains(&value) {
                return Err(format!("compressor {name} must be finite in {lo}..{hi}"));
            }
        }
        let mut unique = BTreeSet::new();
        if self.detector_speakers.is_empty()
            || self.detector_speakers.len() > 6
            || self
                .detector_speakers
                .iter()
                .any(|s| !unique.insert(*s as usize))
        {
            return Err("compressor needs 1..6 unique detector_speakers".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stage {
    pub gain: Gain,
    pub channel_gain_db: [f64; 6],
    pub mute: bool,
    pub inserts: Vec<Insert>,
}
impl Stage {
    pub fn key_buses(&self) -> impl Iterator<Item = &str> {
        self.inserts.iter().filter_map(|i| match i {
            Insert::Compressor(c) => c.key_bus.as_deref(),
            _ => None,
        })
    }
    pub fn has_dynamics(&self) -> bool {
        self.inserts
            .iter()
            .any(|i| matches!(i, Insert::Compressor(_)))
    }
    pub fn validate(&self) -> Result<(), String> {
        self.gain.validate()?;
        for d in self.channel_gain_db {
            validate_db(d)?;
        }
        if self.inserts.len() > 8 {
            return Err("a surround stage supports at most eight inserts".into());
        }
        for insert in &self.inserts {
            match insert {
                Insert::Compressor(c) => c.validate()?,
                Insert::Fir { coeffs, .. } => {
                    if coeffs.is_empty()
                        || coeffs.len() > 129
                        || coeffs.len() % 2 == 0
                        || coeffs.iter().any(|v| !v.is_finite() || v.abs() > 16.)
                        || coeffs.iter().zip(coeffs.iter().rev()).any(|(a, b)| a != b)
                    {
                        return Err("surround FIR needs 1..129 finite odd symmetric coefficients in -16..16 (integer latency compensation)".into());
                    }
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub track_id: String,
    pub source: Input,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<Vec<Option<Speaker>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<Pan>,
    #[serde(default = "master")]
    pub bus: String,
    #[serde(default)]
    pub stage: Stage,
    #[serde(default)]
    pub sends: Vec<Send>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submix {
    pub id: String,
    /// Explicitly omit this post-fader bus from the audible output. Its
    /// signal is still available as a named compressor key.
    #[serde(default, skip_serializing_if = "is_false")]
    pub detector_only: bool,
    #[serde(default = "master")]
    pub bus: String,
    #[serde(default)]
    pub stage: Stage,
    #[serde(default)]
    pub sends: Vec<Send>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub routes: Vec<Route>,
    #[serde(default)]
    pub buses: Vec<Submix>,
    #[serde(default)]
    pub master: Stage,
    #[serde(default)]
    pub limiter_ceiling_db: Option<f64>,
}
impl Graph {
    pub fn uses_dynamics(&self) -> bool {
        self.master.has_dynamics()
            || self.routes.iter().any(|r| r.stage.has_dynamics())
            || self
                .buses
                .iter()
                .any(|b| b.detector_only || b.stage.has_dynamics())
    }
    pub fn key_buses(&self) -> BTreeSet<&str> {
        self.master
            .key_buses()
            .chain(self.buses.iter().flat_map(|b| b.stage.key_buses()))
            .collect()
    }
    pub fn routed_track(&self, id: &str) -> bool {
        self.routes.iter().any(|r| r.track_id == id)
    }
    /// Validate references, complete bounded graph and topology before saving.
    /// Kahn order is stable by declared bus array index; no recursive cycles
    /// and no accidental repeated destinations masquerading as a send.
    pub fn validate(&self, tracks: &[Track]) -> Result<Vec<usize>, String> {
        self.master.validate()?;
        if self
            .limiter_ceiling_db
            .is_some_and(|d| !d.is_finite() || !(-24.0..=0.).contains(&d))
        {
            return Err("linked surround limiter_ceiling_db must be -24..0".into());
        }
        if self.routes.is_empty() || self.routes.len() > 128 || self.buses.len() > MAX_BUSES {
            return Err(
                "surround graph requires 1..128 track routes and at most 16 submixes".into(),
            );
        }
        let mut nodes = BTreeMap::new();
        for (i, b) in self.buses.iter().enumerate() {
            if b.id.is_empty()
                || b.id.len() > 80
                || b.id == MASTER
                || nodes.insert(b.id.as_str(), i).is_some()
            {
                return Err("invalid or duplicate surround submix ID".into());
            }
            b.stage.validate()?;
            if b.detector_only && (b.bus != MASTER || !b.sends.is_empty()) {
                return Err("detector-only bus cannot have audible destinations or sends".into());
            }
        }
        let key_buses = self.key_buses();
        for key in &key_buses {
            if !nodes.contains_key(key) {
                return Err(format!("unknown compressor key bus '{key}'"));
            }
        }
        for b in &self.buses {
            if b.detector_only && !key_buses.contains(b.id.as_str()) {
                return Err(format!(
                    "detector-only bus '{}' is not used by any compressor",
                    b.id
                ));
            }
        }
        let outputs = |primary: &str, sends: &[Send]| -> Result<Vec<usize>, String> {
            if sends.len() > 8 {
                return Err("at most eight post-fader sends per stage".into());
            }
            let mut unique = BTreeSet::new();
            let mut out = Vec::new();
            for (dst, gain) in std::iter::once((primary, None))
                .chain(sends.iter().map(|s| (s.bus.as_str(), Some(&s.gain))))
            {
                if !unique.insert(dst) {
                    return Err(format!("duplicate output/send '{dst}'"));
                }
                if let Some(g) = gain {
                    g.validate()?;
                }
                if dst != MASTER {
                    out.push(
                        *nodes
                            .get(dst)
                            .ok_or_else(|| format!("unknown surround destination '{dst}'"))?,
                    );
                }
            }
            Ok(out)
        };
        let mut used = BTreeSet::new();
        for r in &self.routes {
            if !used.insert(r.track_id.as_str())
                || tracks.iter().filter(|t| t.id == r.track_id).count() != 1
            {
                return Err(format!(
                    "surround route has missing, duplicate or ambiguous track '{}'",
                    r.track_id
                ));
            }
            r.stage.validate()?;
            if r.stage.key_buses().next().is_some() {
                return Err("external compressor key_bus is supported only on a submix or master; route into a named submix first".into());
            }
            outputs(&r.bus, &r.sends)?;
            let n = if r.source == Input::Native5_1 { 6 } else { 2 };
            if let Some(m) = &r.map {
                if m.len() != n || r.pan.is_some() {
                    return Err(format!(
                        "{}: map has wrong channel count or is combined with pan",
                        r.track_id
                    ));
                }
            }
            if let Some(p) = &r.pan {
                for (v, min) in [(p.x, -1.), (p.y, -1.), (p.center, 0.), (p.lfe, 0.)] {
                    if v.is_some_and(|v| !v.is_finite() || v < min || v > 1.) {
                        return Err("surround pan values outside supported range".into());
                    }
                }
            }
        }
        let mut indegree = vec![0usize; self.buses.len()];
        let mut edges = vec![BTreeSet::new(); self.buses.len()];
        for (i, b) in self.buses.iter().enumerate() {
            if !b.detector_only {
                edges[i].extend(outputs(&b.bus, &b.sends)?);
            }
            for key in b.stage.key_buses() {
                // Process the post-fader key before its consumer. A path
                // back via audio/send or key edges would be feedback.
                edges[nodes[key]].insert(i);
            }
        }
        for edge in &edges {
            for &j in edge {
                indegree[j] += 1;
            }
        }
        let mut ready: BTreeSet<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v == 0).then_some(i))
            .collect();
        let mut order = Vec::with_capacity(self.buses.len());
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &j in &edges[i] {
                indegree[j] -= 1;
                if indegree[j] == 0 {
                    ready.insert(j);
                }
            }
        }
        if order.len() != self.buses.len() {
            return Err("surround routing cycle/feedback is not allowed".into());
        }
        Ok(order)
    }
}

#[cfg(test)]
mod dynamics_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn typed_sidechain_dependency_is_ordered_and_feedback_refused() {
        let tracks: Vec<Track> =
            serde_json::from_value(json!([{"id":"bed","clips":[]},{"id":"dialog","clips":[]}]))
                .unwrap();
        let g:Graph=serde_json::from_value(json!({
            "routes":[{"track_id":"bed","source":"stereo_mix","bus":"compress"},
                     {"track_id":"dialog","source":"stereo_mix","bus":"key"}],
            "buses":[{"id":"compress","stage":{"inserts":[{"kind":"compressor","key_bus":"key","detector":"rms"}]}},
                     {"id":"key","detector_only":true}]
        })).unwrap();
        assert!(g.uses_dynamics());
        assert_eq!(g.validate(&tracks).unwrap(), vec![1, 0]);
        let serialized = serde_json::to_value(&g).unwrap();
        let reload: Graph = serde_json::from_value(serialized.clone()).unwrap();
        assert_eq!(reload.validate(&tracks).unwrap(), vec![1, 0]);
        assert_eq!(serde_json::to_value(reload).unwrap(), serialized);
        let mut feedback = g.clone();
        feedback.buses[0].bus = "key".into();
        assert!(feedback.validate(&tracks).unwrap_err().contains("cycle"));
        let mut feedback = g.clone();
        feedback.buses[1]
            .stage
            .inserts
            .push(Insert::Compressor(Compressor {
                key_bus: Some("compress".into()),
                ..Default::default()
            }));
        assert!(feedback.validate(&tracks).unwrap_err().contains("cycle"));
        let mut invalid = g.clone();
        invalid.buses[1].sends.push(Send {
            bus: MASTER.into(),
            gain: Gain::default(),
        });
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("detector-only"));
        let mut invalid = g.clone();
        invalid.routes[0].stage.inserts = g.buses[0].stage.inserts.clone();
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("only on a submix"));
        let mut invalid = g.clone();
        invalid.buses[0].stage.inserts = vec![Insert::Compressor(Compressor {
            key_bus: Some("missing".into()),
            ..Default::default()
        })];
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("unknown compressor"));
        let old: Graph = serde_json::from_value(json!({
            "routes":[{"track_id":"bed","source":"stereo_mix","bus":"ordinary"}],
            "buses":[{"id":"ordinary"}]
        }))
        .unwrap();
        assert!(!old.uses_dynamics());
        assert!(serde_json::to_value(&old).unwrap()["buses"][0]
            .get("detector_only")
            .is_none());
    }
}
