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
