//! Keep immutable instructions across frames. Source frames, working colour,
//! seeds and temporary buffers always belong to a particular invocation.
use super::{parse_graph, validate, Frame, GNode, Graph, HashMap, Value, MASK_CLIP, SOURCE_FRAME};
use crate::model::Transition;
use std::sync::{Arc, Mutex};

pub(super) enum Clock<'a> {
    Local,
    Effect(&'a crate::effects::Params),
    Bound(&'a crate::effects::Params, &'a super::inputs::Pictures),
    Transition(&'a Transition),
}

impl Clock<'_> {
    pub(super) fn at(&self, local: f64) -> Result<f64, String> {
        let value = match self {
            Self::Local => local,
            Self::Effect(p) | Self::Bound(p, _) => match p.get("graph_time") {
                Some(map) => map.at(local),
                None => local + p.get("graph_offset").map_or(0., |offset| offset.at(local)),
            },
            Self::Transition(tr) => {
                let offset = tr.spec.as_ref().and_then(|s| s.graph_offset).unwrap_or(0.);
                crate::transitions::ease(&tr.ease, (local + offset) / tr.duration).clamp(0., 1.)
            }
        };
        if !value.is_finite() {
            return Err("graph clock must be finite".into());
        }
        Ok(value)
    }
}

pub(super) struct Program {
    pub plan: Vec<GNode>,
    pub uses: HashMap<String, usize>,
    pub output: String,
}

impl Program {
    pub(super) fn compile(g: &Graph, order: &[String]) -> Result<Self, String> {
        super::projective_roto::validate_graph_bindings(g)?;
        super::multi_backing::validate_graph_bindings(g)?;
        let nodes: HashMap<_, _> = g.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut uses = HashMap::from([(g.output.clone(), 1usize)]);
        let mut plan = Vec::new();
        for id in order.iter().rev() {
            if !uses.contains_key(id) {
                continue;
            }
            let node = *nodes
                .get(id.as_str())
                .ok_or_else(|| format!("node '{id}' missing"))?;
            // Library callers can supply a precomputed order directly.
            super::check_ec_graph_wires(node)?;
            for dep in node.inputs.values() {
                *uses.entry(dep.clone()).or_default() += 1;
            }
            plan.push(node.clone());
        }
        plan.reverse();
        Ok(Self {
            plan,
            uses,
            output: g.output.clone(),
        })
    }

    /// Conservative full-frame intermediate frontier of evaluate()'s
    /// pruned order and edge counts. Results allocate before last-use
    /// release. Arc-borrowed inputs are counted separately; do not take
    /// credit for last-use in-place effect optimization.
    fn live_frames(&self) -> usize {
        let mut uses = self.uses.clone();
        let mut live = super::HashSet::new();
        let exposure = usize::from(self.plan.last().is_some_and(|n| n.kind == "exposure"));
        let mut peak = exposure;
        for n in &self.plan {
            if n.kind == "input" {
                if n.id == self.output { peak = peak.max(exposure + 1); }
                continue;
            }
            // Closed-form matte retains active window covariance records,
            // constraint labels, and f64 PCG vectors in addition to images.
            let scratch=match n.kind.as_str(){"closed_form_matte"=>16,"projective_roto_matte"=>4,"multi_plane_roto_matte"=>8,"poisson_patch"=>6,_=>0};
            peak = peak.max(live.len().saturating_add(1).saturating_add(exposure).saturating_add(scratch));
            for dep in n.inputs.values() {
                if let Some(remaining) = uses.get_mut(dep) {
                    *remaining = remaining.saturating_sub(1);
                    if *remaining == 0 { live.remove(dep.as_str()); }
                }
            }
            live.insert(n.id.as_str());
        }
        peak
    }

    pub(super) fn render(
        &self,
        source: &Frame,
        mask: Option<&Frame>,
        t: f64,
        seed: u64,
        clock: Clock<'_>,
    ) -> Result<Frame, String> {
        super::render_plan(self, source, mask, t, seed, clock)
    }
}

struct Entry {
    json: String,
    transition: bool,
    program: Arc<Program>,
}

pub(super) fn cached(json: &str, transition: bool) -> Result<Arc<Program>, String> {
    // Compare the actual input, including embedded strings, rather than trusting
    // a digest. Never hold the lock while parsing, validating or rendering.
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let cacheable = json.len() <= 256 * 1024;
    if cacheable {
        let mut entries = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = entries
            .iter()
            .position(|e| e.transition == transition && e.json == json)
        {
            let hit = entries.remove(i);
            let program = hit.program.clone();
            entries.push(hit);
            return Ok(program);
        }
    }
    let v = serde_json::from_str(json).map_err(|e| format!("graph is not valid JSON: {e}"))?;
    let mut g = parse_graph(&v)?;
    if transition {
        for node in &mut g.nodes {
            if matches!(node.kind.as_str(),"projective_roto_matte"|"multi_plane_roto_matte") {
                return Err("projective roto requires a clip-local graph, not a normalized transition clock".into());
            }
            if node.kind == "input" {
                return Err("timeline input nodes require add_vfx_graph or vfx_preview".into());
            }
            if matches!(node.id.as_str(), "__from__" | "__to__") {
                return Err(format!("reserved transition input '{}'", node.id));
            }
            for dep in node.inputs.values_mut() {
                match dep.as_str() {
                    "__from__" => *dep = SOURCE_FRAME.into(),
                    "__to__" => *dep = MASK_CLIP.into(),
                    _ => {}
                }
            }
        }
    }
    let program = Arc::new(Program::compile(&g, &validate(&g)?)?);
    if cacheable {
        let mut entries = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= 16 {
            entries.remove(0);
        }
        entries.push(Entry {
            json: json.into(),
            transition,
            program: program.clone(),
        });
    }
    Ok(program)
}

/// Same compiled graph as the renderer, without allocating image data.
pub(crate) fn graph_workspace(json: &str, transition: bool) -> Result<(usize, Vec<String>), String> {
    let p = cached(json, transition)?;
    Ok((p.live_frames(), p.plan.iter().filter(|n| n.kind == "input").map(|n| n.id.clone()).collect()))
}

pub(crate) fn validate_transition(v: &Value) -> Result<(), String> {
    cached(&v.to_string(), true).map(|_| ())
}

pub(crate) fn transition(
    tr: &Transition,
    mut before: Frame,
    mut after: Frame,
    local: f64,
    seed: u64,
    transparent: bool,
) -> Result<Frame, String> {
    let graph = tr
        .spec
        .as_ref()
        .and_then(|s| s.graph.as_ref())
        .ok_or("missing transition graph")?;
    let program = cached(&graph.to_string(), true)?;
    if transparent {
        crate::render::unpremultiply(&mut before);
        crate::render::unpremultiply(&mut after);
    }
    let mut result = program.render(&before, Some(&after), local, seed, Clock::Transition(tr))?;
    crate::effects::recycle(before.d);
    crate::effects::recycle(after.d);
    // An opaque delivery composites any holes the graph creates over black.
    for p in result.d.chunks_exact_mut(4) {
        let alpha = p[3].clamp(0., 1.);
        for j in 0..3 {
            p[j] *= alpha;
        }
        p[3] = if transparent { alpha } else { 1. };
    }
    Ok(result)
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn frontier_tracks_actual_lifetime_and_prunes_dead_nodes() {
        let g = json!({"nodes":[
            {"id":"a","type":"solid"}, {"id":"b","type":"solid"},
            {"id":"c","type":"solid"}, {"id":"d","type":"solid"},
            {"id":"dead","type":"solid"},
            {"id":"l","type":"blend","inputs":{"a":"a","b":"b"}},
            {"id":"r","type":"blend","inputs":{"a":"c","b":"d"}},
            {"id":"m","type":"blend","inputs":{"a":"l","b":"r"}},
            {"id":"output","type":"exposure","inputs":{"source":"m"}}
        ],"output":"output"});
        let (peak,inputs)=graph_workspace(&g.to_string(),false).unwrap();
        assert_eq!(peak, 6);
        assert!(inputs.is_empty());
    }
    #[test]
    fn named_inputs_are_borrowed_and_fanout_does_not_duplicate_storage() {
        let g = json!({"nodes":[
            {"id":"input_a","type":"input"},
            {"id":"unused","type":"input"},
            {"id":"middle","type":"blend","inputs":{"a":"input_a","b":"input_a"}},
            {"id":"output","type":"blend","inputs":{"a":"middle","b":"middle"}}
        ],"output":"output"});
        let (peak,inputs)=graph_workspace(&g.to_string(),false).unwrap();
        assert_eq!(peak,2);
        assert_eq!(inputs, vec!["input_a"]);
    }
}
