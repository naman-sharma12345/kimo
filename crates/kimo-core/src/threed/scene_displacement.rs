//! Deterministic finite texture-driven geometric displacement of coherent indexed
//! native UV charts. Shared edge samples are constructed once, before actual
//! world-space BVH compilation. Not bump mapping, not an adaptive error claim.
use super::{
    primitives::Vertex,
    scene::{Scene, Source},
    scene_texture::TextureSet,
    texture_material::{Slot, Wrap},
    vertex_stream::{unit, Stream},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type V3 = [f64; 3];
fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn magnitude(a: V3) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn invalid(msg: &str) -> String {
    format!("invalid_geometric_displacement: {msg}")
}
fn slot(map: usize) -> Slot {
    Slot {
        image: map,
        wrap_s: Wrap::Clamp,
        wrap_t: Wrap::Clamp,
        linear: true,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Direction {
    Constant { unit: [f64; 3] },
    AuthoredVertexNormals,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub source: usize,
    pub map: usize,
    pub subdivisions: usize,
    pub amplitude: f64,
    pub midlevel: f64,
    pub direction: Direction,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SourceStats {
    source: usize,
    map: usize,
    subdivisions: usize,
    instances: usize,
    base_vertices: usize,
    base_triangles: usize,
    base_edges: usize,
    boundary_edges: usize,
    sampled_vertices: usize,
    diced_vertices: usize,
    diced_triangles: usize,
    changed_vertices: usize,
    max_abs_displacement: f64,
    neutral_original_stream: bool,
    min_displaced_facet_cosine: f64,
    min_shading_facet_cosine: f64,
    input_stream_sha256: String,
    diced_stream_sha256: String,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Stats {
    pub sources: Vec<SourceStats>,
    pub planned_unique_vertices: u64,
    pub planned_unique_triangles: u64,
    pub planned_instanced_vertices_per_tap: u64,
    pub planned_instanced_triangles_per_tap: u64,
    pub planned_instanced_triangles_all_taps: u64,
    pub planned_map_texel_fetches: u64,
    pub actual_map_texel_fetches: u64,
    pub actual_unique_scalar_validation_texels: u64,
    pub reserved_dicing_bytes: usize,
}
#[derive(Clone, Copy, Debug)]
struct Chart {
    edges: usize,
    boundary: usize,
}
struct Entry {
    binding: Binding,
    chart: Chart,
    instances: usize,
    vertices: usize,
    triangles: usize,
}
pub(crate) struct Plan {
    entries: Vec<Entry>,
    stats: Stats,
}
fn face_uv(v: [Vertex; 3]) -> (f64, f64, f64, f64, f64) {
    let (u, vv) = (
        (v[1].uv[0] as f64 - v[0].uv[0] as f64),
        (v[1].uv[1] as f64 - v[0].uv[1] as f64),
    );
    let (s, t) = (
        (v[2].uv[0] as f64 - v[0].uv[0] as f64),
        (v[2].uv[1] as f64 - v[0].uv[1] as f64),
    );
    (u, vv, s, t, u * t - s * vv)
}
fn face_cross(v: [Vertex; 3]) -> V3 {
    cross(
        sub(v[1].position.map(f64::from), v[0].position.map(f64::from)),
        sub(v[2].position.map(f64::from), v[0].position.map(f64::from)),
    )
}
/// Vertex links must be one connected path (boundary) or cycle (interior).
/// Exact duplicate positions, UV orientation reversal, bowties, orphan
/// vertices, repeated/overused edges and inconsistent winding are refused.
fn chart(s: &Stream) -> Result<Chart, String> {
    s.validate().map_err(|e| invalid(&e))?;
    let mut positions = BTreeSet::new();
    for (i, v) in s.vertices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        if v.uv.iter().any(|&x| !(0. ..=1.).contains(&x)) {
            return Err(invalid(
                "UV coordinates must be within the explicit unit chart",
            ));
        }
        let key = v.position.map(|p| if p == 0. { 0 } else { p.to_bits() });
        if !positions.insert(key) {
            return Err(invalid(
                "duplicate source positions imply ambiguous seam; no implicit welding",
            ));
        }
    }
    let mut edges = BTreeMap::<[u32; 2], (bool, u8)>::new();
    let mut links = vec![Vec::<[u32; 2]>::new(); s.vertices.len()];
    let mut orientation = 0.;
    for (i, ids) in s.indices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let vv = ids.map(|x| s.vertices[x as usize]);
        let n = unit(face_cross(vv))?;
        let det = face_uv(vv).4;
        if !det.is_finite() || det.abs() < 1e-15 {
            return Err(invalid("degenerate source UV chart triangle"));
        }
        if i == 0 {
            orientation = det.signum();
        } else if orientation != det.signum() {
            return Err(invalid(
                "inconsistent UV chart orientation; split/re-author seams explicitly",
            ));
        }
        if vv.iter().any(|v| dot(n, v.normal.map(f64::from)) <= 1e-5) {
            return Err(invalid(
                "authored normals must face every incident base facet",
            ));
        }
        for k in 0..3 {
            let a = ids[k];
            let b = ids[(k + 1) % 3];
            let c = ids[(k + 2) % 3];
            links[a as usize].push([b, c]);
            let key = [a.min(b), a.max(b)];
            match edges.entry(key) {
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert((a < b, 1));
                }
                std::collections::btree_map::Entry::Occupied(mut e) => {
                    if e.get().1 != 1 || e.get().0 == (a < b) {
                        return Err(invalid("nonmanifold or inconsistently oriented chart edge"));
                    }
                    e.get_mut().1 = 2;
                }
            }
        }
    }
    let boundary = edges.values().filter(|(_, cnt)| *cnt == 1).count();
    // With a coherently oriented disk-like UV chart no closed seam-free
    // embedding in the plane is possible. Refuse closed charts explicitly.
    if boundary == 0 {
        return Err(invalid(
            "open coherent indexed UV chart required; closed UV seams are not inferred",
        ));
    }
    for (i, link) in links.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        if link.is_empty() {
            return Err(invalid("orphan source vertex"));
        }
        let mut adj = BTreeMap::<u32, Vec<u32>>::new();
        for &[a, b] in link {
            adj.entry(a).or_default().push(b);
            adj.entry(b).or_default().push(a);
        }
        if adj
            .values()
            .any(|v| v.len() > 2 || (v.len() == 2 && v[0] == v[1]))
        {
            return Err(invalid("nonmanifold vertex fan"));
        }
        let ends = adj.values().filter(|v| v.len() == 1).count();
        if ends != 0 && ends != 2 {
            return Err(invalid("nonmanifold vertex fan boundary"));
        }
        let mut seen = BTreeSet::new();
        let mut pending = vec![*adj.keys().next().unwrap()];
        while let Some(v) = pending.pop() {
            if seen.insert(v) {
                pending.extend(adj[&v].iter().copied());
            }
        }
        if seen.len() != adj.len() {
            return Err(invalid("disconnected/bowtie vertex fan"));
        }
    }
    Ok(Chart {
        edges: edges.len(),
        boundary,
    })
}
/// Shared strict explicit open indexed chart certificate for cloth sources.
pub(crate) fn validate_open_chart(s:&Stream)->Result<(),String>{chart(s).map(|_|())}
fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: displacement geometry sum".into())
}
fn mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: displacement geometry product".into())
}
impl Plan {
    pub(crate) fn new(
        scene: &Scene,
        bindings: &[Binding],
        maps: usize,
        taps: usize,
    ) -> Result<Self, String> {
        if scene.sources.len() > 64 || scene.nodes.len() > 256 || scene.materials.len() > 64 {
            return Err("limit_exceeded: displacement scene descriptor count".into());
        }
        if !(1..=16).contains(&bindings.len())
            || !(1..=16).contains(&maps)
            || !(1..=64).contains(&taps)
        {
            return Err(invalid(
                "1..16 bindings/maps, 1..64 total shutter taps required",
            ));
        }
        if scene.materials.iter().any(|m| {
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        }) {
            return Err(invalid("untextured opaque native material profile; no combined displacement/normal/color map shading yet"));
        }
        let mut by = BTreeMap::new();
        let mut used = BTreeSet::new();
        for b in bindings {
            if b.source >= scene.sources.len()
                || b.map >= maps
                || !matches!(b.subdivisions, 1 | 2 | 4 | 8 | 16)
                || !b.amplitude.is_finite()
                || b.amplitude.abs() > 1e5
                || !b.midlevel.is_finite()
                || !(0. ..=1.).contains(&b.midlevel)
                || by.insert(b.source, b).is_some()
            {
                return Err(invalid("unique bound stream source, reviewed map, subdivisions 1/2/4/8/16, signed finite amplitude abs<=1e5 and midlevel 0..1 required"));
            }
            if let Direction::Constant { unit: u } = &b.direction {
                if u.iter().any(|v| !v.is_finite()) || (magnitude(*u) - 1.).abs() > 1e-8 {
                    return Err(invalid(
                        "explicit constant object-space unit displacement direction required",
                    ));
                }
            }
            used.insert(b.map);
        }
        if used.len() != maps {
            return Err(invalid("unreferenced displacement map"));
        }
        let mut counts = vec![(0u64, 0u64); scene.sources.len()];
        let mut entries = Vec::with_capacity(bindings.len());
        let mut map_fetches = 0u64;
        // Conservative pre-admission from face counts before allocating any
        // adjacency/dicing structures. No primitive generation or texture decode.
        let mut base_v = 0u64;
        let mut base_t = 0u64;
        for (i, s) in scene.sources.iter().enumerate() {
            let (v,t)=match s{
                Source::Stream{stream}=>(stream.vertices.len() as u64,stream.indices.len() as u64),
                Source::Primitive{primitive} if !by.contains_key(&i)=>{let(v,t)=primitive.counts()?;(v as u64,t as u64)},
                _=>return Err(invalid("only rigid primitive or explicit indexed stream inputs; bound displacement sources must be streams")),
            };
            base_v = add(base_v, v)?;
            base_t = add(base_t, t)?;
            if base_v > 500_000 || base_t > 250_000 {
                return Err("limit_exceeded: displacement original scene topology".into());
            }
            if let Some(b) = by.get(&i) {
                let n = b.subdivisions as u64;
                let upper = mul(t, mul(n + 1, n + 2)? / 2)?;
                if upper > 1_000_000 || mul(t, n * n)? > 250_000 {
                    return Err("limit_exceeded: displacement per-source dicing bound".into());
                }
            }
            counts[i] = (v, t);
        }
        // Reject unsupported and oversized descriptors before full source
        // validation or allocating adjacency tables.
        super::scene::validate(scene)?;
        let preliminary = usize::try_from(add(mul(base_v, 320)?, mul(base_t, 256)?)?)
            .map_err(|_| "limit_exceeded: displacement chart memory")?;
        crate::resource_limits::reserve(preliminary)?;
        for (&i, b) in &by {
            let Source::Stream { stream } = &scene.sources[i] else {
                return Err(invalid(
                    "bound displacement source must be an explicit indexed stream",
                ));
            };
            let c = chart(stream)?;
            let n = b.subdivisions as u64;
            // Euler lattice count: original vertices + n-1 samples per
            // unique edge + (n-1)(n-2)/2 interior samples per face.
            let interior = (n - 1) * n.saturating_sub(2) / 2;
            let v = add(
                add(stream.vertices.len() as u64, mul(c.edges as u64, n - 1)?)?,
                mul(stream.indices.len() as u64, interior)?,
            )?;
            let t = mul(stream.indices.len() as u64, n * n)?;
            let instances = scene.nodes.iter().filter(|node| node.source == i).count();
            if instances == 0 {
                return Err(invalid("displacement binding must be instantiated"));
            }
            counts[i] = (v, t);
            map_fetches = add(map_fetches, mul(v, 4)?)?;
            entries.push(Entry {
                binding: (*b).clone(),
                chart: c,
                instances,
                vertices: v as usize,
                triangles: t as usize,
            });
        }
        let (mut uv, mut ut, mut iv, mut it) = (0, 0, 0, 0);
        for &(v, t) in &counts {
            uv = add(uv, v)?;
            ut = add(ut, t)?;
        }
        for node in &scene.nodes {
            let (v, t) = counts[node.source];
            iv = add(iv, v)?;
            it = add(it, t)?;
        }
        let vv = uv.max(iv);
        let tt = ut.max(it);
        let taps = taps as u64;
        if vv > 500_000
            || tt > 250_000
            || mul(vv, taps)? > 4_000_000
            || mul(tt, taps)? > 2_000_000
            || map_fetches > crate::resource_limits::current().max_samples
        {
            return Err("limit_exceeded: displacement source, instanced geometry, temporal triangle or map fetch bound".into());
        }
        let mem = usize::try_from(add(
            add(mul(uv, 448)?, mul(ut, 224)?)?,
            add(mul(base_v, 96)?, mul(base_t, 24)?)?,
        )?)
        .map_err(|_| "limit_exceeded: displacement dicing memory")?;
        crate::resource_limits::reserve(mem)?;
        Ok(Self {
            entries,
            stats: Stats {
                sources: Vec::new(),
                planned_unique_vertices: uv,
                planned_unique_triangles: ut,
                planned_instanced_vertices_per_tap: iv,
                planned_instanced_triangles_per_tap: it,
                planned_instanced_triangles_all_taps: mul(it, taps)?,
                planned_map_texel_fetches: map_fetches,
                actual_map_texel_fetches: 0,
                actual_unique_scalar_validation_texels: 0,
                reserved_dicing_bytes: mem,
            },
        })
    }
    pub(crate) fn apply(mut self, scene: &mut Scene, maps: &TextureSet) -> Result<Stats, String> {
        // Charge one full scalar validation pass per unique actual map,
        // never repeatedly scan a shared map once per bound source.
        let mut scalar_texels = 0u64;
        for i in 0..maps.len() {
            scalar_texels = add(scalar_texels, maps.displacement_scalar_texels(i)? as u64)?;
        }
        if add(scalar_texels, self.stats.planned_map_texel_fetches)?
            > crate::resource_limits::current().max_samples
        {
            return Err(
                "limit_exceeded: displacement scalar validation plus interpolation texel work"
                    .into(),
            );
        }
        for i in 0..maps.len() {
            maps.validate_cutout(&slot(i)).map_err(|e| {
                invalid(&format!("dedicated equal-channel raw scalar data map: {e}"))
            })?;
        }
        self.stats.actual_unique_scalar_validation_texels = scalar_texels;
        // Combined live map and dicing allocations must fit the current
        // budget, not merely fit their independent preflights.
        crate::resource_limits::reserve(self.stats.reserved_dicing_bytes)?;
        for e in &self.entries {
            let Source::Stream { stream } = &scene.sources[e.binding.source] else {
                return Err(invalid("bound source changed"));
            };
            let (out, stats) = dice(stream, e, |uv| maps.cutout_mask(&slot(e.binding.map), uv))?;
            self.stats.actual_map_texel_fetches = add(
                self.stats.actual_map_texel_fetches,
                mul(stats.sampled_vertices as u64, 4)?,
            )?;
            self.stats.sources.push(stats);
            scene.sources[e.binding.source] = Source::Stream { stream: out };
        }
        if self.stats.actual_map_texel_fetches != self.stats.planned_map_texel_fetches {
            return Err("internal: displaced map sample accounting mismatch".into());
        }
        Ok(self.stats)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Vertex(u32),
    Edge(u32, u32, usize),
    Face(usize, usize, usize),
}
pub(crate) fn stream_hash(s: &Stream) -> String {
    let mut h = crate::deps::Sha256::new();
    h.update(&(s.vertices.len() as u64).to_le_bytes());
    h.update(&(s.indices.len() as u64).to_le_bytes());
    for (i, v) in s.vertices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        for x in v
            .position
            .iter()
            .chain(v.normal.iter())
            .chain(v.uv.iter())
            .chain(v.tangent.iter())
        {
            h.update(&x.to_le_bytes());
        }
    }
    for (i, t) in s.indices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        for x in t {
            h.update(&x.to_le_bytes());
        }
    }
    h.finish_hex()
}
fn dice(
    s: &Stream,
    e: &Entry,
    mut map: impl FnMut([f64; 2]) -> Result<f64, String>,
) -> Result<(Stream, SourceStats), String> {
    let b = &e.binding;
    let n = b.subdivisions;
    let mut out = Stream {
        vertices: Vec::with_capacity(e.vertices),
        indices: Vec::with_capacity(e.triangles),
    };
    let mut keys = BTreeMap::<Key, u32>::new();
    let mut face_normals = Vec::with_capacity(e.triangles);
    let mut changed = 0usize;
    let mut max_abs = 0f64;
    let mut min_facet = 1f64;
    let mut min_shade = 1f64;
    for (f, &ids) in s.indices.iter().enumerate() {
        crate::guard::check();
        let normal = unit(face_cross(ids.map(|i| s.vertices[i as usize])))?;
        let mut grid = vec![vec![0u32; n + 1]; n + 1];
        for i in 0..=n {
            for j in 0..=n - i {
                let mut active = [(ids[0], n - i - j), (ids[1], i), (ids[2], j)];
                active.sort_unstable_by_key(|x| x.0);
                let nonzero: Vec<_> = active.into_iter().filter(|x| x.1 > 0).collect();
                let key = match nonzero.as_slice() {
                    [(a, _)] => Key::Vertex(*a),
                    [(a, _), (c, k)] => Key::Edge(*a, *c, *k),
                    [_, _, _] => Key::Face(f, i, j),
                    _ => return Err("internal: invalid barycentric displacement lattice".into()),
                };
                let index = if let Some(&q) = keys.get(&key) {
                    q
                } else {
                    // Canonical original index order even for reversed adjacent
                    // faces. No independent float computation of the same edge.
                    let mut p = [0.; 3];
                    let mut uv = [0.; 2];
                    let mut dir = [0.; 3];
                    for &(id, k) in &nonzero {
                        let v = s.vertices[id as usize];
                        let w = k as f64 / n as f64;
                        for axis in 0..3 {
                            p[axis] += f64::from(v.position[axis]) * w;
                            dir[axis] += f64::from(v.normal[axis]) * w;
                        }
                        for axis in 0..2 {
                            uv[axis] += f64::from(v.uv[axis]) * w;
                        }
                    }
                    let dir = match &b.direction {
                        Direction::Constant { unit: u } => unit(*u)?,
                        Direction::AuthoredVertexNormals => unit(dir)?,
                    };
                    let scalar = map(uv)?;
                    if !scalar.is_finite() || !(0. ..=1.).contains(&scalar) {
                        return Err(invalid("scalar displacement data must lie in [0,1]"));
                    }
                    let height = b.amplitude * (scalar - b.midlevel);
                    max_abs = max_abs.max(height.abs());
                    let position = std::array::from_fn(|k| (p[k] + dir[k] * height) as f32);
                    if height != 0. {
                        if position == p.map(|x| x as f32) {
                            return Err(invalid(
                                "nonzero displacement lost at native position precision",
                            ));
                        }
                        changed += 1;
                    }
                    if position.iter().any(|p| !p.is_finite() || p.abs() > 1e9) {
                        return Err(invalid("displaced coordinate outside native bound"));
                    }
                    let q = out.vertices.len() as u32;
                    out.vertices.push(Vertex {
                        position,
                        uv: uv.map(|x| x as f32),
                        normal: [0.; 3],
                        tangent: [0.; 4],
                    });
                    keys.insert(key, q);
                    q
                };
                grid[i][j] = index;
            }
        }
        for i in 0..n {
            for j in 0..n - i {
                out.indices
                    .push([grid[i][j], grid[i + 1][j], grid[i][j + 1]]);
                face_normals.push(normal);
                if i + j + 1 < n {
                    out.indices
                        .push([grid[i + 1][j], grid[i + 1][j + 1], grid[i][j + 1]]);
                    face_normals.push(normal);
                }
            }
        }
    }
    if out.vertices.len() != e.vertices || out.indices.len() != e.triangles {
        return Err("internal: displacement lattice topology count mismatch".into());
    }
    let sampled = out.vertices.len();
    if changed == 0 {
        // A neutral map or zero scale must not alter original normals,
        // tangents, triangulation, geometry or rendered photo pixels.
        out = s.clone();
    } else {
        let mut sums = vec![([0.; 3], [0.; 3], [0.; 3]); out.vertices.len()];
        for (i, &ids) in out.indices.iter().enumerate() {
            if i % 1024 == 0 {
                crate::guard::check();
            }
            let v = ids.map(|id| out.vertices[id as usize]);
            let raw = face_cross(v);
            let area = magnitude(raw);
            let normal = unit(raw).map_err(|_| invalid("collapsed displaced triangle"))?;
            let cosine = dot(normal, face_normals[i]);
            if !cosine.is_finite() || cosine <= 1e-5 {
                return Err(invalid(
                    "folded or nearly reversed displaced facet relative to its original triangle",
                ));
            }
            min_facet = min_facet.min(cosine);
            let (u, w, s, t, det) = face_uv(v);
            if !det.is_finite() || det.abs() < 1e-15 {
                return Err(invalid(
                    "diced UV coordinates collapsed at native precision",
                ));
            }
            let a = sub(v[1].position.map(f64::from), v[0].position.map(f64::from));
            let b = sub(v[2].position.map(f64::from), v[0].position.map(f64::from));
            let tng: V3 = std::array::from_fn(|k| (a[k] * t - b[k] * w) / det);
            let btg: V3 = std::array::from_fn(|k| (b[k] * u - a[k] * s) / det);
            for id in ids {
                let (ns, ts, bs) = &mut sums[id as usize];
                for k in 0..3 {
                    ns[k] += raw[k];
                    ts[k] += tng[k] * area;
                    bs[k] += btg[k] * area;
                }
            }
        }
        for (i, (v, (ns, ts, bs))) in out.vertices.iter_mut().zip(sums).enumerate() {
            if i % 1024 == 0 {
                crate::guard::check();
            }
            let n = unit(ns).map_err(|_| invalid("cancelled displaced smooth normal"))?;
            let t = unit(std::array::from_fn(|k| ts[k] - n[k] * dot(n, ts)))
                .map_err(|_| invalid("cancelled displaced UV tangent"))?;
            let sign = dot(
                cross(n, t),
                unit(bs).map_err(|_| invalid("cancelled displaced UV bitangent"))?,
            );
            if sign.abs() <= 1e-5 {
                return Err(invalid("ambiguous displaced tangent handedness"));
            }
            v.normal = n.map(|x| x as f32);
            v.tangent = [
                t[0] as f32,
                t[1] as f32,
                t[2] as f32,
                if sign < 0. { -1. } else { 1. },
            ];
        }
        for (i, &ids) in out.indices.iter().enumerate() {
            if i % 1024 == 0 {
                crate::guard::check();
            }
            let v = ids.map(|id| out.vertices[id as usize]);
            let n = unit(face_cross(v))?;
            let sign = face_uv(v).4.signum() as f32;
            for p in v {
                let cosine = dot(n, p.normal.map(f64::from));
                if cosine <= 1e-5 || p.tangent[3] != sign {
                    return Err(invalid("displaced smooth normal/UV tangent disagrees with actual facet; refine chart or reduce amplitude"));
                }
                min_shade = min_shade.min(cosine);
            }
        }
    }
    out.validate().map_err(|e| invalid(&e))?;
    let stats = SourceStats {
        source: b.source,
        map: b.map,
        subdivisions: n,
        instances: e.instances,
        base_vertices: s.vertices.len(),
        base_triangles: s.indices.len(),
        base_edges: e.chart.edges,
        boundary_edges: e.chart.boundary,
        sampled_vertices: sampled,
        diced_vertices: out.vertices.len(),
        diced_triangles: out.indices.len(),
        changed_vertices: changed,
        max_abs_displacement: max_abs,
        neutral_original_stream: changed == 0,
        min_displaced_facet_cosine: min_facet,
        min_shading_facet_cosine: min_shade,
        input_stream_sha256: stream_hash(s),
        diced_stream_sha256: stream_hash(&out),
    };
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chart_quad() -> Stream {
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.],
            normal: [0., 0., 1.],
            uv: [x, y],
            tangent: [1., 0., 0., 1.],
        };
        Stream {
            vertices: vec![v(0., 0.), v(1., 0.), v(1., 1.), v(0., 1.)],
            indices: vec![[0, 1, 2], [0, 2, 3]],
        }
    }
    fn entry(s: &Stream, n: usize) -> Entry {
        let c = chart(s).unwrap();
        Entry {
            binding: Binding {
                source: 0,
                map: 0,
                subdivisions: n,
                amplitude: 2.,
                midlevel: 0.5,
                direction: Direction::Constant { unit: [0., 0., 1.] },
            },
            chart: c,
            instances: 2,
            vertices: (n + 1) * (n + 1),
            triangles: 2 * n * n,
        }
    }
    #[test]
    fn geometric_displacement_shared_edge_ramp_normals_and_neutral_identity() {
        let s = chart_quad();
        let e = entry(&s, 4);
        let mut called = 0;
        let (d, st) = dice(&s, &e, |uv| {
            called += 1;
            Ok(0.5 + 0.25 * uv[0])
        })
        .unwrap();
        assert_eq!(called, 25);
        assert_eq!(
            (
                st.base_edges,
                st.boundary_edges,
                st.diced_vertices,
                st.diced_triangles
            ),
            (5, 4, 25, 32)
        );
        let n = unit([-0.5, 0., 1.]).unwrap();
        let t = unit([1., 0., 0.5]).unwrap();
        let mut edges = BTreeMap::<[u32; 2], usize>::new();
        for v in &d.vertices {
            assert_eq!(v.position[2], v.position[0] * 0.5);
            for k in 0..3 {
                assert!((f64::from(v.normal[k]) - n[k]).abs() < 1e-7);
                assert!((f64::from(v.tangent[k]) - t[k]).abs() < 1e-7);
            }
            assert_eq!(v.tangent[3], 1.);
        }
        for f in &d.indices {
            for k in 0..3 {
                let a = f[k];
                let b = f[(k + 1) % 3];
                *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        assert_eq!(edges.values().filter(|&&v| v == 1).count(), 16);
        assert!(edges.values().all(|&c| c == 1 || c == 2));
        let (z, neutral) = dice(&s, &e, |_| Ok(0.5)).unwrap();
        assert!(neutral.neutral_original_stream);
        assert_eq!(stream_hash(&z), stream_hash(&s));
        assert_eq!(neutral.sampled_vertices, 25);
    }
    #[test]
    fn geometric_displacement_ambiguous_chart_and_fold_refuse() {
        let s = chart_quad();
        let mut duplicate = s.clone();
        duplicate.vertices.push(duplicate.vertices[0]);
        duplicate.indices[1][0] = 4;
        assert!(chart(&duplicate).unwrap_err().contains("ambiguous seam"));
        let mut reversed = s.clone();
        reversed.indices[1].swap(1, 2);
        assert!(chart(&reversed).is_err());
        let mut e = entry(&s, 2);
        e.binding.direction = Direction::Constant {
            unit: [-1., 0., 0.],
        };
        let error = dice(&s, &e, |uv| Ok(uv[0])).unwrap_err();
        assert!(error.contains("folded") || error.contains("collapsed"));
    }
}
