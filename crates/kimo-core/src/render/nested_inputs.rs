//! Decode admission uses the same owning-sequence coordinates as composition.
//! Offsetting a flattened child's start is insufficient: a trim, reverse,
//! hold or speed change on *any ancestor* changes its required decode window.
use super::{nested_project, Clip, Project, Source};
use crate::nested_clock::picture_at_for_scope;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct Owner {
    pub fps: f64,
    pub independent: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    pub clips: Vec<Clip>,
    pub times: HashMap<String, (f64, f64)>,
    index: HashMap<String, usize>,
    pub owners: HashMap<String, Owner>,
    pub history_media: HashSet<String>,
}

fn extend(m: &mut HashMap<String, (f64, f64)>, id: &str, lo: f64, hi: f64) {
    let a = lo.min(hi);
    let b = lo.max(hi);
    m.entry(id.to_string())
        .and_modify(|r| {
            r.0 = r.0.min(a);
            r.1 = r.1.max(b)
        })
        .or_insert((a, b));
}

impl Plan {
    pub fn build(
        project: &Project,
        t0: f64,
        t1: f64,
        all: bool,
        independent: bool,
    ) -> Result<Self, String> {
        Self::build_with_history(project,t0,t1,all,independent,true)
    }
    pub fn build_with_history(project:&Project,t0:f64,t1:f64,all:bool,independent:bool,ordinary_history:bool)->Result<Self,String>{
        let mut plan=Self::default();
        plan.scope(project,t0,t1,all,0,independent,ordinary_history)?;
        Ok(plan)
    }

    fn add(&mut self, c: &Clip, lo: f64, hi: f64, owner: Owner) -> Result<(), String> {
        // Split/duplicated precomps may contain the same media clip ID. The
        // cache is keyed by ID. Union its source windows only when decoding
        // the same clip; otherwise explicitly refuse an ambiguous read.
        if let Some(i) = self.index.get(&c.id) {
            let a = &self.clips[*i];
            if serde_json::to_value(a).map_err(|e| e.to_string())?
                != serde_json::to_value(c).map_err(|e| e.to_string())?
            {
                return Err(format!("nested decoder: differing active clips share id '{}'; assign distinct child IDs", c.id));
            }
        } else {
            self.index.insert(c.id.clone(), self.clips.len());
            self.clips.push(c.clone());
        }
        if let Some(prior) = self.owners.get_mut(&c.id) {
            if prior.fps != owner.fps {
                return Err(format!(
                    "nested clip '{}' has ambiguous owning frame rates",
                    c.id
                ));
            }
            prior.independent |= owner.independent;
        } else {
            self.owners.insert(c.id.clone(), owner);
        }
        extend(&mut self.times, &c.id, lo, hi);
        Ok(())
    }

    fn scope(
        &mut self,
        p: &Project,
        t0: f64,
        t1: f64,
        all: bool,
        depth: usize,
        independent: bool,
        ordinary_history:bool,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("nested composition depth exceeds 64".into());
        }
        let mut spans = HashMap::new();
        let mut handles = HashMap::new();
        // Transitions resolve their neighbours on this sequence's tracks,
        // not against the root timeline, including when a neighbour's own
        // nominal duration does not intersect this output window.
        let active: HashSet<_> = p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| all || (c.start <= t1 + 1e-9 && c.start + c.duration > t0 + 1e-9))
            .map(|c| c.id.as_str())
            .collect();
        for c in p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| active.contains(c.id.as_str()))
        {
            // These are owning-sequence coordinates. Never allow a broad
            // parent request to expand a child beyond its parent's out-point.
            let (lo, hi) = if all {
                (c.start, c.start + c.duration)
            } else {
                // Composition excludes t >= end - 1e-9. Never pass that
                // excluded point down as an inclusive child decode request.
                let end = (c.start + c.duration - 1e-9).next_down();
                (t0.max(c.start), t1.min(end).max(c.start))
            };
            extend(&mut spans, &c.id, lo, hi);
            let Some(tr) = &c.transition_in else { continue };
            if lo >= c.start + tr.duration {
                continue;
            }
            if tr.kind == "morph_cut" {
                if let Some(a) = crate::transitions::morph_prev(p, c) {
                    let x = (a.start + a.duration - 0.5 / p.fps).max(a.start);
                    extend(&mut spans, &a.id, x, x);
                }
            } else if crate::pushwipe::KINDS.contains(&tr.kind.as_str()) {
                for t in [lo, hi.min(c.start + tr.duration)] {
                    for (id, x) in crate::pushwipe::needs(p, c, t) {
                        extend(&mut spans, &id, x, x);
                    }
                }
                if crate::pushwipe::handle_secs(p, c) > 0. {
                    if let Some(x) = crate::pushwipe::outgoing_clip(p, c) {
                        handles.insert(x.id.clone(), x);
                    }
                }
            }
        }
        // A sparse temporal/EffectCraft checkout remains just that one
        // exact instant, not an implicit history expansion. If an actual
        // history emitter is evaluated there, its checked route refuses.
        // The first exact tier is owning-root only. Same-rate nested
        // precomps also use the legacy non-Result source path, which can
        // discard a child failure during compositing. Refuse these media
        // histories at preparation, without rejecting procedural follows.
        if ordinary_history{self.history_media.extend(super::particle_history::extend(p,&mut spans,independent||depth!=0)?);}
        for c in p.tracks.iter().flat_map(|t| t.clips.iter()) {
            let Some(&(lo, hi)) = spans.get(&c.id) else {
                continue;
            };
            let c = handles.get(&c.id).unwrap_or(c);
            // Retain non-media static text/effect entries as well as decoder slots.
            extend(&mut self.times, &c.id, lo, hi);
            match &c.source {
                Source::Precomp { tracks, .. } => {
                    // Reject malformed duration before passing it as a clamp bound.
                    picture_at_for_scope(p, c, 0.)?;
                    let local = |t: f64| super::clip_local_time(c, t).clamp(0., c.duration);
                    let mut a = local(lo);
                    let mut b = local(hi);
                    // Echo evaluates earlier (or later for negative spacing)
                    // parent-local samples. Prepare that whole bounded span.
                    if let Some(e) = &c.echo {
                        let reach = f64::from(e.count.min(64)) * e.spacing;
                        a = (a - reach.max(0.)).max(0.);
                        b = (b - reach.min(0.)).min(c.duration);
                    }
                    let x = picture_at_for_scope(p, c, a)?;
                    let y = picture_at_for_scope(p, c, b)?;
                    let sub = nested_project(p, c, tracks)?;
                    self.scope(
                        &sub,
                        x.min(y),
                        x.max(y),
                        all,
                        depth + 1,
                        independent || sub.fps != p.fps,
                        ordinary_history,
                    )?;
                }
                Source::Code(_) | Source::Media { .. } => self.add(
                    c,
                    lo,
                    hi,
                    Owner {
                        fps: p.fps,
                        independent,
                    },
                )?,
                _ => {}
            }
        }
        Ok(())
    }
}
