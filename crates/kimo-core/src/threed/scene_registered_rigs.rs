//! Actual editable native joint/morph geometry at each registered exposure
//! tap. The original rig is immutable; a single posed indexed stream per
//! distinct source is handed to the same native camera/shadow BVH compiler.
use super::{Scene, ThinAbsorber};
use crate::threed::scene::Source;
use serde::Serialize;

const MAX_RIGS: usize = 16;
const MAX_KEYS: u64 = 262_144;
const MAX_WORK: u64 = 64_000_000;
const MAX_DESCRIPTOR: usize = 512 << 20;

#[derive(Default, Clone, Debug, Serialize)]
pub struct RigStats {
    pub posed_stream_builds: u64,
    pub unique_posed_vertices: u64,
    pub unique_posed_triangles: u64,
    pub instanced_posed_triangles: u64,
}
impl RigStats {
    pub(super) fn add(&mut self, b: Self) {
        self.posed_stream_builds += b.posed_stream_builds;
        self.unique_posed_vertices += b.unique_posed_vertices;
        self.unique_posed_triangles += b.unique_posed_triangles;
        self.instanced_posed_triangles += b.instanced_posed_triangles;
    }
}

#[derive(Debug, Serialize)]
pub(super) struct RigPlan {
    sources: Vec<(usize, u64)>,
    pub(super) planned_stream_builds: u64,
    pub(super) planned_unique_vertices: u64,
    pub(super) planned_unique_triangles: u64,
    pub(super) planned_instance_triangles: u64,
    pub(super) conservative_pose_work: u64,
}
fn limited(message: &str) -> String {
    format!("limit_exceeded: registered articulated {message}")
}
impl RigPlan {
    pub(super) fn new(
        scene: &Scene,
        taps: usize,
        absorbers: &[ThinAbsorber],
    ) -> Result<Self, String> {
        let mut p = Self {
            sources: Vec::new(),
            planned_stream_builds: 0,
            planned_unique_vertices: 0,
            planned_unique_triangles: 0,
            planned_instance_triangles: 0,
            conservative_pose_work: 0,
        };
        if !scene
            .sources
            .iter()
            .any(|s| matches!(s, Source::Skin { .. }))
        {
            return Ok(p);
        }
        if scene.sources.len() > 64
            || scene.nodes.len() > 256
            || scene.materials.len() > 64
            || !(1..=64).contains(&taps)
        {
            return Err(limited("source/node/material/tap count"));
        }
        // Admit topology and descriptor structure before fully validating
        // editable rigs or decoding any external maps/probe/plate.
        let mut descriptor = 0usize;
        let mut keys = 0u64;
        let mut cost = 0u64;
        for (index, source) in scene.sources.iter().enumerate() {
            crate::guard::check();
            let Source::Skin { skin } = source else {
                continue;
            };
            let instances = scene.nodes.iter().filter(|n| n.source == index).count();
            if instances == 0 {
                return Err("invalid_registered_rig: articulated source must bind at least one actual scene node".into());
            }
            if scene
                .nodes
                .iter()
                .any(|n| n.source == index && absorbers.iter().any(|b| b.material == n.material))
            {
                return Err("invalid_registered_rig: deforming sources cannot bind thin optical sheets; use a rigid planar sheet".into());
            }
            if p.sources.len() >= MAX_RIGS {
                return Err(limited("at most sixteen unique rig sources"));
            }
            if skin.stream.vertices.len() > 500_000
                || skin.stream.indices.len() > 250_000
                || skin.weights.len() != skin.stream.vertices.len()
                || skin.joints.len() > 256
                || skin.morphs.len() > 64
            {
                return Err(limited(
                    "bind topology, influences, joints or morph target count",
                ));
            }
            let v = skin.stream.vertices.len() as u64;
            let t = skin.stream.indices.len() as u64;
            let mut influences = 0u64;
            for (i, row) in skin.weights.iter().enumerate() {
                if i % 4096 == 0 {
                    crate::guard::check();
                }
                if row.len() > 8 {
                    return Err(limited("at most eight influences per vertex"));
                }
                influences += row.len() as u64;
            }
            let mut d = 0u64;
            let mut k = 0u64;
            for j in &skin.joints {
                k = k
                    .checked_add(j.keys.len() as u64)
                    .ok_or_else(|| limited("joint keys"))?;
            }
            for m in &skin.morphs {
                d = d
                    .checked_add(m.deltas.len() as u64)
                    .ok_or_else(|| limited("morph deltas"))?;
                k = k
                    .checked_add(m.keys.len() as u64)
                    .ok_or_else(|| limited("morph keys"))?;
            }
            if d > 1_000_000 || k > 131_072 {
                return Err(limited("per-source keys/deltas"));
            }
            keys = keys
                .checked_add(k)
                .filter(|n| *n <= MAX_KEYS)
                .ok_or_else(|| limited("aggregate keys"))?;
            descriptor = descriptor
                .checked_add(skin.clone_bytes()?)
                .filter(|n| *n <= MAX_DESCRIPTOR)
                .ok_or_else(|| limited("aggregate rig descriptor bytes"))?;
            // Validation + actual posed stream work: both normalized row
            // walks, both sparse morph walks, hierarchy matrices and keys.
            // Include original preflight/prepare validations even before taps.
            cost = cost
                .checked_add(
                    3 * v + 2 * t + 2 * influences + 2 * d + 2 * k + 32 * skin.joints.len() as u64,
                )
                .ok_or_else(|| limited("pose evaluation work"))?;
            p.sources.push((index, instances as u64));
            p.planned_unique_vertices += v;
            p.planned_unique_triangles += t;
            p.planned_instance_triangles += t * instances as u64;
        }
        p.conservative_pose_work = cost
            .checked_mul(taps as u64 + 2)
            .filter(|n| *n <= MAX_WORK.min(crate::resource_limits::current().max_samples))
            .ok_or_else(|| limited("shot pose evaluation work exceeds budget"))?;
        p.planned_stream_builds = p.sources.len() as u64 * taps as u64;
        p.planned_unique_vertices *= taps as u64;
        p.planned_unique_triangles *= taps as u64;
        p.planned_instance_triangles *= taps as u64;
        Ok(p)
    }
    pub(super) fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
    /// Build only the sampled compiler shell. Original large immutable
    /// rig descriptors remain exclusively in the caller's Scene.
    pub(super) fn scene_shell(&self, original: &Scene) -> Scene {
        if self.is_empty() {
            return original.clone();
        }
        let sources = original
            .sources
            .iter()
            .map(|s| match s {
                Source::Skin { skin } => Source::Stream {
                    stream: skin.stream.clone(),
                },
                _ => s.clone(),
            })
            .collect();
        Scene {
            sources,
            nodes: original.nodes.clone(),
            materials: original.materials.clone(),
            lights: original.lights.clone(),
            camera: original.camera,
        }
    }
    pub(super) fn apply(
        &self,
        sampled: &mut Scene,
        original: &Scene,
        t: f64,
    ) -> Result<RigStats, String> {
        let mut stats = RigStats::default();
        for &(index, instances) in &self.sources {
            crate::guard::check();
            let Source::Skin { skin } = &original.sources[index] else {
                return Err("internal: registered original rig changed".into());
            };
            let stream = skin.deform_at(t).map_err(|e| {
                if e.starts_with("limit_exceeded:") {
                    e
                } else {
                    format!("invalid_registered_rig: source {index} at {t} seconds: {e}")
                }
            })?;
            if stream.vertices.len() != skin.stream.vertices.len()
                || stream.indices != skin.stream.indices
            {
                return Err("internal: registered rig changed authored topology".into());
            }
            stats.posed_stream_builds += 1;
            stats.unique_posed_vertices += stream.vertices.len() as u64;
            stats.unique_posed_triangles += stream.indices.len() as u64;
            stats.instanced_posed_triangles += stream.indices.len() as u64 * instances;
            // Replace exactly this source once; all native instances read
            // this same posed source when building their world-space draws.
            sampled.sources[index] = Source::Stream { stream };
        }
        Ok(stats)
    }
}
