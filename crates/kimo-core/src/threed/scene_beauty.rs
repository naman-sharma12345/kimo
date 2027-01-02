//! Matching scene-linear native opaque foreground beauty. No display tone map,
//! no hidden texture fallback, and associated color is kept out of straight Frame.
use super::{
    mesh::Mesh,
    pbr::{self, Material},
    scene::Scene,
    scene_texture::{Footprint, TextureSet},
    shadow_catcher::{
        self, bounded_vec, cross, dot, sub, AreaLight, Beam, CameraRays, Sun, MAX_RAYS,
        MAX_TRAVERSAL, MAX_WORLD, V3,
    },
    spatial::{Hit, Occluders, Ray},
    texture_material::Surface,
    vertex_stream::unit,
};
use serde::{Deserialize, Serialize};
#[path = "scene_dielectric.rs"]
mod dielectric;
use dielectric::Glass;
#[path = "scene_mesh_emitter.rs"]
mod mesh_emitter;
use mesh_emitter::{Emitter as MeshEmitter, MeshLights};
#[path = "scene_indirect.rs"]
mod indirect;
#[path = "scene_radiosity.rs"]
mod radiosity;
#[path = "scene_glossy.rs"]
mod glossy;
pub(crate) use glossy::{diagnostic as inspect_glossy_quadrature,GlossyConfig,GlossyEmission};
pub(crate) use radiosity::{diagnostic as solve_diffuse_radiosity,RadiosityConfig,RadiosityMaterial};
use indirect::Quadrature as IndirectQuadrature;
pub use indirect::{Indirect, IndirectKind};
#[path = "scene_registered_composite.rs"]
mod registered_composite;
pub use registered_composite::{render_registered_composite, CompositeOutput, CompositeStats};
pub(crate) use registered_composite::{CalibratedGrid,CalibratedLens,CutoutMaterial, ThinAbsorber, PhotographicProxies, PhotographicGlass, PhotographicGlassOptions, PhotographicGlassRunner, PhotoEscape, ParticipatingVolume, VolumeSceneOptions, RegisteredVolumeRunner, RegisteredSequenceRunner, RegisteredShutter, InteractiveMeshEmitter, InteractiveLightOptions, RegisteredInteractiveLightRunner};
pub(crate) use registered_composite::{RadiosityPhotoOptions,RegisteredRadiosityRunner};
pub(crate) use registered_composite::{GlossyPhotoOptions,RegisteredGlossyRunner};
pub(crate) use registered_composite::{MultiScatterVolume,MultiScatterPhotoOptions,RegisteredMultiScatterRunner,solve_multiscatter_volume,multiscatter_grid_descriptor};

pub mod composite;

fn default_grid() -> usize {
    2
}
/// Ideal geometric thin-lens aperture in explicitly declared scene units.
/// Focus is positive camera-axis Z, not Euclidean distance or the far plane.
/// Radiance is normalized by the sampled aperture area; no f-stop exposure,
/// lens distortion, diffraction, vignetting or sensor model is implied.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lens {
    pub focus_distance: f64,
    pub aperture_radius: f64,
    pub samples: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub ambient_irradiance: V3,
    #[serde(default)]
    pub suns: Vec<Sun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub area_lights: Vec<AreaLight>,
    #[serde(default = "default_grid")]
    pub pixel_grid: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<Lens>,
}
/// Per-material, explicit delta mirror and luminous termination overrides.
/// They replace, never blend with, the material's ordinary GGX response.
/// A luminous surface does not become a direct area emitter automatically.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransportSurface {
    IdealMirror {
        material: usize,
        reflectance: V3,
    },
    Emission {
        material: usize,
        radiance: V3,
    },
    MeshEmitter {
        material: usize,
        radiance: V3,
        subdivisions: usize,
    },
    ClosedConvexDielectric {
        material: usize,
        ior: f64,
        absorption_per_scene_unit: V3,
        max_segments: usize,
        max_absolute_error: f64,
    },
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transport {
    pub surfaces: Vec<TransportSurface>,
}
#[derive(Clone, Copy, Debug)]
enum Role {
    Ordinary,
    IdealMirror(V3),
    Emission(V3),
    Dielectric(Glass),
    MeshEmitter(MeshEmitter),
}
impl Transport {
    pub fn has_mirror(&self) -> bool {
        self.surfaces
            .iter()
            .any(|s| matches!(s, TransportSurface::IdealMirror { .. }))
    }
    pub fn has_dielectric(&self) -> bool {
        self.surfaces
            .iter()
            .any(|s| matches!(s, TransportSurface::ClosedConvexDielectric { .. }))
    }
    pub fn has_mesh_emitter(&self) -> bool {
        self.surfaces
            .iter()
            .any(|s| matches!(s, TransportSurface::MeshEmitter { .. }))
    }
    pub fn retains_escape(&self) -> bool {
        self.has_mirror() || self.has_dielectric()
    }
    fn roles(&self, scene: &Scene, textures: &TextureSet) -> Result<Vec<Role>, String> {
        if self.surfaces.is_empty() || self.surfaces.len() > scene.materials.len() {
            return Err("invalid_transport: provide one or more unique material overrides".into());
        }
        let textured = scene.nodes.iter().any(|node| {
            let m = &scene.materials[node.material];
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        });
        if textured || !textures.is_empty() {
            return Err("unsupported_transport: explicit mirror/emission/mesh/dielectric profile requires untextured geometry; secondary texture derivatives are not supported".into());
        }
        crate::resource_limits::reserve(scene.materials.len() * std::mem::size_of::<Role>())?;
        let mut out = vec![Role::Ordinary; scene.materials.len()];
        for s in &self.surfaces {
            let (id, value) = match *s {
                TransportSurface::IdealMirror {
                    material,
                    reflectance,
                } => {
                    if reflectance
                        .iter()
                        .any(|x| !x.is_finite() || !(0. ..=1.).contains(x))
                    {
                        return Err(
                            "invalid_transport: mirror RGB reflectance must be finite 0..1".into(),
                        );
                    }
                    (material, Role::IdealMirror(reflectance))
                }
                TransportSurface::Emission { material, radiance } => {
                    if radiance
                        .iter()
                        .any(|x| !x.is_finite() || !(0. ..=f32::MAX as f64).contains(x))
                    {
                        return Err("invalid_transport: emission RGB must be finite nonnegative FLOAT32 radiance".into());
                    }
                    (material, Role::Emission(radiance))
                }
                TransportSurface::MeshEmitter {
                    material,
                    radiance,
                    subdivisions,
                } => (
                    material,
                    Role::MeshEmitter(
                        MeshEmitter {
                            radiance,
                            subdivisions,
                        }
                        .validate()?,
                    ),
                ),
                TransportSurface::ClosedConvexDielectric {
                    material,
                    ior,
                    absorption_per_scene_unit,
                    max_segments,
                    max_absolute_error,
                } => (
                    material,
                    Role::Dielectric(
                        Glass {
                            ior,
                            absorption: absorption_per_scene_unit,
                            max_segments,
                            max_absolute_error,
                        }
                        .validate()?,
                    ),
                ),
            };
            let role = out
                .get_mut(id)
                .ok_or("invalid_transport: material override index out of range")?;
            if !matches!(role, Role::Ordinary) {
                return Err("invalid_transport: duplicate material override".into());
            }
            *role = value;
        }
        if self.has_mesh_emitter() {
            if self.has_mirror() || self.has_dielectric() {
                return Err("unsupported_mesh_emitter: direct mesh emitter profile does not combine with ideal mirror or closed dielectric transport".into());
            }
            for (id, r) in out.iter().enumerate() {
                if matches!(r, Role::MeshEmitter(_))
                    && !scene.nodes.iter().any(|n| n.material == id)
                {
                    return Err("invalid_mesh_emitter: each explicit emitter material must bind an actual node".into());
                }
            }
        }
        if self.has_dielectric() {
            if self.has_mirror()
                || out
                    .iter()
                    .filter(|r| matches!(r, Role::Dielectric(_)))
                    .count()
                    != 1
            {
                return Err("unsupported_dielectric: exactly one closed convex dielectric material; no mirror combinations".into());
            }
            if scene
                .nodes
                .iter()
                .filter(|n| matches!(out[n.material], Role::Dielectric(_)))
                .count()
                != 1
            {
                return Err(
                    "unsupported_dielectric: exactly one closed convex glass node required".into(),
                );
            }
            for node in &scene.nodes {
                match out[node.material] {
                    Role::Dielectric(_)=>{
                        if scene.materials[node.material].double_sided {
                            return Err("invalid_dielectric: closed outward-oriented glass requires one-sided primary surface".into());
                        }
                        let faces=match &scene.sources[node.source] {
                            super::scene::Source::Primitive{primitive}=>primitive.counts()?.1,
                            super::scene::Source::Stream{stream}=>stream.indices.len(),
                            _=>return Err("unsupported_dielectric: explicit primitive or stream glass mesh required".into()),
                        };
                        // Reject before primitive tessellation or world
                        // geometry allocation, then certify actual faces.
                        if !(4..=4096).contains(&faces){
                            return Err("limit_exceeded: closed convex dielectric needs 4..4096 actual triangles".into());
                        }
                    }
                    Role::Emission(_)=>{}
                    _=>return Err("unsupported_dielectric: exterior geometry must explicitly terminate with emission or zero-radiance absorption; no direct-lit or other transport".into()),
                }
            }
        }
        Ok(out)
    }
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub covered_pixels: usize,
    pub covered_subsamples: u64,
    pub primary_rays: u64,
    /// Number of equal-area lens samples per fixed image-plane subpixel.
    pub aperture_samples: usize,
    pub area_samples: usize,
    pub environment_samples: usize,
    pub environment_shadow_rays: u64,
    pub environment_blocked_rays: u64,
    pub mirror_rays: u64,
    pub mirror_geometry_hits: u64,
    pub mirror_environment_hits: u64,
    pub mirror_emissive_hits: u64,
    pub primary_emissive_hits: u64,
    pub dielectric_primary_hits: u64,
    pub dielectric_exterior_rays: u64,
    pub dielectric_internal_segments: u64,
    pub dielectric_tir_events: u64,
    pub dielectric_max_omitted_radiance: f64,
    pub mesh_emitter_samples: usize,
    pub mesh_emitter_triangles: usize,
    pub mesh_emitter_active_area: f64,
    pub primary_mesh_emissive_hits: u64,
    pub mesh_shadow_rays: u64,
    pub mesh_blocked_rays: u64,
    pub indirect_sample_directions: usize,
    pub indirect_rays: u64,
    pub indirect_geometry_hits: u64,
    pub indirect_ordinary_hits: u64,
    pub indirect_backface_blocks: u64,
    pub indirect_emitter_terminations: u64,
    pub indirect_misses: u64,
    pub indirect_hemisphere_clips: u64,
    pub indirect_secondary_shadow_rays: u64,
    pub shadow_rays: u64,
    pub blocked_rays: u64,
    pub traversal_work: u64,
    pub triangles: usize,
    pub textured_subsamples: u64,
}
/// Intentionally NOT a straight-alpha Frame: RGB is already associated
/// with per-pixel geometric coverage and must be composited exactly once.
pub struct Output {
    pub width: usize,
    pub height: usize,
    pub associated_rgba: Vec<f32>,
    pub stats: Stats,
}
#[derive(Clone, Copy)]
struct LensSample {
    origin: V3,
    /// None is the exact old pinhole path; no zero-add arithmetic changes.
    direction_delta: Option<V3>,
}
impl LensSample {
    fn ray(self, camera: &CameraRays, pinhole_direction: V3) -> Ray {
        let direction = match self.direction_delta {
            None => pinhole_direction,
            Some(delta) => std::array::from_fn(|j| pinhole_direction[j] + delta[j]),
        };
        Ray {
            origin: self.origin,
            direction,
            t_min: camera.near,
            t_max: 4e9,
        }
    }
}
fn lens_samples(camera: &CameraRays, lens: Option<&Lens>) -> Result<Vec<LensSample>, String> {
    let pinhole = || {
        vec![LensSample {
            origin: camera.origin,
            direction_delta: None,
        }]
    };
    let Some(lens) = lens else {
        return Ok(pinhole());
    };
    let f = lens.focus_distance;
    let r = lens.aperture_radius;
    if !f.is_finite()
        || f <= camera.near
        || f > MAX_WORLD
        || !r.is_finite()
        || r < 0.
        || r / f > 0.25
    {
        return Err("invalid_lens: finite camera-axis focus > near and <= 1e9 scene units; aperture radius 0..focus/4 required".into());
    }
    if r == 0. {
        if lens.samples != 1 {
            return Err(
                "invalid_lens: zero-radius pinhole requires exactly one aperture sample".into(),
            );
        }
        return Ok(pinhole());
    }
    let extent = camera.aperture_extent(r);
    if (0..3).any(|j| camera.origin[j].abs() + extent[j] > MAX_WORLD) {
        return Err("invalid_lens: full circular aperture exceeds supported world bounds".into());
    }
    let (rings, sectors) = match lens.samples {
        4 => (1, 4),
        16 => (2, 8),
        64 => (4, 16),
        256 => (8, 32),
        _ => {
            return Err("invalid_lens: positive aperture requires 4, 16, 64 or 256 samples".into())
        }
    };
    let mut out = Vec::with_capacity(lens.samples);
    // Equal area annular-sector midpoints: r^2 is uniform over a disk.
    // Opposite sectors are emitted in exact signed pairs; alternating ring
    // phase reduces spoke aliasing. The radial second moment is exactly R^2/2
    // for every supported quadrature count, including the 4-ray preview.
    for ring in 0..rings {
        let radial = r * ((ring as f64 + 0.5) / rings as f64).sqrt();
        let stagger = if ring % 2 == 0 { 0.5 } else { 1.0 };
        for sector in 0..sectors / 2 {
            let angle = std::f64::consts::TAU * (sector as f64 + stagger) / sectors as f64;
            let (sin, cos) = angle.sin_cos();
            for sign in [1., -1.] {
                let nominal = camera.aperture_offset(sign * radial * cos, sign * radial * sin);
                let origin = std::array::from_fn(|j| camera.origin[j] + nominal[j]);
                let represented = sub(origin, camera.origin);
                // A lens offset below representable world precision cannot focus
                // reliably. Reject instead of degenerating to an accidental
                // pinhole or badly shifted focus point at an enormous translation.
                if !bounded_vec(origin)
                    || represented == [0.; 3]
                    || (0..3).any(|j| (represented[j] - nominal[j]).abs() > r * 1e-7)
                {
                    return Err(
                    "invalid_lens: aperture origin exceeds representable supported world precision"
                        .into(),
                );
                }
                // P(t) = O_lens + t * (D_pinhole - offset / F).
                // At t=F all aperture rays meet the same pinhole focus-plane
                // point. Lens offsets lie in the camera XY plane; t retains
                // positive camera-axis Z (up to represented-coordinate precision).
                let delta = represented.map(|v| -v / f);
                if delta == [0.; 3] || delta.iter().any(|v| !v.is_finite()) {
                    return Err("invalid_lens: aperture direction underflow/overflow".into());
                }
                out.push(LensSample {
                    origin,
                    direction_delta: Some(delta),
                });
            }
        }
    }
    Ok(out)
}
struct Triangle {
    indices: [u32; 3],
    geometric: V3,
    surface: usize,
}
struct Geometry {
    index: Occluders,
    normals: Vec<V3>,
    uvs: Vec<[f64; 2]>,
    tangents: Vec<[f64; 4]>,
    triangles: Vec<Triangle>,
    surfaces: Vec<Surface>,
    roles: Vec<Role>,
}
impl Geometry {
    fn compile(
        scene: &Scene,
        textures: &TextureSet,
        roles: &[Role],
    ) -> Result<Option<Self>, String> {
        for node in &scene.nodes {
            textures.validate_surface(&scene.materials[node.material])?;
        }
        let compiled = shadow_catcher::opaque_geometry(scene, !textures.is_empty())?;
        if compiled.draws.is_empty() {
            return Ok(None);
        }
        // Opaque geometry rejects embedded multi-draw glTF; each supported
        // native node emits exactly one draw in scene-node order.
        if compiled.draws.len() != scene.nodes.len() {
            return Err("internal: opaque scene draw/material correspondence failed".into());
        }
        let (v, t) = (compiled.stats.vertices, compiled.stats.triangles);
        crate::resource_limits::reserve(v * 224 + t * 480)?;
        let mut mesh = Mesh {
            positions: Vec::with_capacity(v),
            indices: Vec::with_capacity(t),
        };
        let mut normals = Vec::with_capacity(v);
        let mut uvs = Vec::with_capacity(v);
        let mut tangents = Vec::with_capacity(v);
        let mut triangles = Vec::with_capacity(t);
        let mut surfaces = Vec::with_capacity(compiled.draws.len());
        for draw in &compiled.draws {
            crate::guard::check();
            let surf = surfaces.len();
            surfaces.push(draw.surface.clone());
            let st = super::node_ingest::transform(&draw.stream, draw.world)?;
            let base = mesh.positions.len() as u32;
            mesh.positions
                .extend(st.vertices.iter().map(|v| v.position.map(f64::from)));
            normals.extend(st.vertices.iter().map(|v| v.normal.map(f64::from)));
            uvs.extend(st.vertices.iter().map(|v| v.uv.map(f64::from)));
            tangents.extend(st.vertices.iter().map(|v| v.tangent.map(f64::from)));
            for face in st.indices {
                let indices = face.map(|i| i + base);
                if draw.surface.normal.is_some()
                    && indices
                        .iter()
                        .any(|i| tangents[*i as usize][3] != tangents[indices[0] as usize][3])
                {
                    return Err("invalid_normal_map: split mirrored UV tangent seams before rendering; one handedness per triangle required".into());
                }
                let [a, b, c] = indices.map(|i| mesh.positions[i as usize]);
                let geometric = unit(cross(sub(b, a), sub(c, a)))?;
                triangles.push(Triangle {
                    indices,
                    geometric,
                    surface: surf,
                });
                mesh.indices.push(indices);
            }
        }
        Ok(Some(Self {
            index: Occluders::build(mesh)?,
            normals,
            uvs,
            tangents,
            triangles,
            surfaces,
            roles: if roles.is_empty() {
                Vec::new()
            } else {
                scene.nodes.iter().map(|n| roles[n.material]).collect()
            },
        }))
    }
    fn closest(&self, ray: &Ray, work: &mut u64) -> Result<Option<Hit>, String> {
        self.closest_except(ray, work, None)
    }
    fn closest_except(
        &self,
        ray: &Ray,
        work: &mut u64,
        except: Option<usize>,
    ) -> Result<Option<Hit>, String> {
        self.index.closest(ray, work, |id| {
            if Some(id) == except {
                return false;
            }
            let t = &self.triangles[id];
            self.surfaces[t.surface].double_sided || dot(t.geometric, ray.direction) < 0.
        })
    }
    fn role(&self, triangle: usize) -> Role {
        self.roles
            .get(self.triangles[triangle].surface)
            .copied()
            .unwrap_or(Role::Ordinary)
    }
    fn surface(
        &self,
        hit: &Hit,
        ray: &Ray,
        differential: [V3; 2],
        grid: usize,
        textures: &TextureSet,
    ) -> Result<ShadingPoint, String> {
        let face = &self.triangles[hit.triangle];
        let surface = &self.surfaces[face.surface];
        let positions = self.index.triangle_points(hit.triangle);
        let bsum = hit.barycentric.iter().sum::<f64>();
        if !bsum.is_finite() || bsum <= 0. {
            return Err("invalid native hit barycentrics".into());
        }
        let b = hit.barycentric.map(|v| v / bsum);
        let p = std::array::from_fn(|j| (0..3).map(|k| positions[k][j] * b[k]).sum());
        if !bounded_vec(p) {
            return Err("native shading point exceeds supported world bound".into());
        }
        let mut g = face.geometric;
        let mut n = unit(std::array::from_fn(|j| {
            (0..3)
                .map(|k| self.normals[face.indices[k] as usize][j] * b[k])
                .sum()
        }))
        .map_err(|_| "invalid_shading_normal: interpolated normal cancels")?;
        let back = dot(g, ray.direction) > 0.;
        if back {
            g = g.map(|v| -v);
            n = n.map(|v| -v);
        }
        // A raw normal pointing below its own triangle is not a valid outward
        // shading normal. Reject rather than secretly changing artist normals.
        if dot(g, n) <= 0. {
            return Err("invalid_shading_normal: normal must face its geometric hemisphere".into());
        }
        let textured = [
            &surface.base,
            &surface.metal_rough,
            &surface.occlusion,
            &surface.normal,
        ]
        .iter()
        .any(|s| s.is_some());
        let (material, n, ao) = if textured {
            let uv = face.indices.map(|i| self.uvs[i as usize]);
            let footprint = uv_footprint(positions, uv, b, ray, hit.t, differential, grid);
            let mut t: [f64; 4] = std::array::from_fn(|j| {
                (0..3)
                    .map(|k| self.tangents[face.indices[k] as usize][j] * b[k])
                    .sum()
            });
            // Match native textured CPU convention: on visible backside reverse
            // N and handedness, preserving UV tangent/bitangent directions.
            t[3] = self.tangents[face.indices[0] as usize][3] * if back { -1. } else { 1. };
            let (m, mapped, ao) = textures.evaluate(surface, footprint, n, t)?;
            if dot(g, mapped) <= 0. {
                return Err(
                    "invalid_normal_map: perturbed normal crosses geometric hemisphere".into(),
                );
            }
            (m, mapped, ao)
        } else {
            (
                Material {
                    albedo: surface.albedo,
                    metallic: surface.metallic,
                    roughness: surface.roughness.max(0.001),
                },
                n,
                1.,
            )
        };
        let view = unit(ray.direction.map(|v| -v))?;
        // Numerical origin offset from the actual barycentric reconstruction
        // scale, not a fixed world bias. Seven rounded f64 operations, plus
        // conservative headroom for normalized weights, with one outward ULP.
        // This contact policy is distinct from the invisible catcher, which
        // never casts from its own mesh and has no self-intersection.
        let error: V3 = std::array::from_fn(|j| {
            (0..3).map(|k| (positions[k][j] * b[k]).abs()).sum::<f64>() * 16. * f64::EPSILON
        });
        let delta = dot(g.map(f64::abs), error);
        let origin = std::array::from_fn(|j| {
            let x = p[j] + g[j] * delta;
            if g[j] > 0. {
                x.next_up()
            } else if g[j] < 0. {
                x.next_down()
            } else {
                x
            }
        });
        Ok(ShadingPoint {
            p,
            origin,
            g,
            n,
            view,
            material,
            ao,
            textured,
            triangle: hit.triangle,
        })
    }
}
struct ShadingPoint {
    p: V3,
    origin: V3,
    g: V3,
    n: V3,
    view: V3,
    material: Material,
    ao: f64,
    textured: bool,
    triangle: usize,
}

fn shade(
    p: &ShadingPoint,
    geometry: &Geometry,
    beams: &[Beam],
    environment: &[Beam],
    mesh: &MeshLights,
    ambient: V3,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    shade_with_visibility(p, geometry, beams, environment, mesh, ambient, stats, work,
        |ray, work, skip| geometry.index.blocked_except(ray, work, Some(skip)))
}

/// The direct-light kernel is shared unchanged. A registered geometric cutout
/// overrides the blocker predicate only; all exact incident/segment/self
/// contact and GGX math remains in this common implementation.
fn shade_with_visibility(
    p: &ShadingPoint,
    geometry: &Geometry,
    beams: &[Beam],
    environment: &[Beam],
    mesh: &MeshLights,
    ambient: V3,
    stats: &mut Stats,
    work: &mut u64,
    mut blocked: impl FnMut(&Ray, &mut u64, usize) -> Result<bool, String>,
) -> Result<V3, String> {
    shade_with_transmission(p,geometry,beams,environment,mesh,ambient,stats,work,|ray,work,skip|{
        Ok((!blocked(ray,work,skip)?).then_some([1.;3]))
    })
}

fn shade_with_transmission(
    p: &ShadingPoint,
    geometry: &Geometry,
    beams: &[Beam],
    environment: &[Beam],
    mesh: &MeshLights,
    ambient: V3,
    stats: &mut Stats,
    work: &mut u64,
    mut visibility: impl FnMut(&Ray, &mut u64, usize) -> Result<Option<V3>, String>,
) -> Result<V3, String> {
    // Explicit unoccluded Lambertian fill; no environment reflection or GI.
    let mut rgb = std::array::from_fn(|j| {
        ambient[j] * p.material.albedo[j] * (1. - p.material.metallic) * p.ao / std::f64::consts::PI
    });
    if dot(p.n, p.view) <= 0. {
        return Ok(rgb);
    }
    for (index, beam) in beams.iter().chain(environment).enumerate() {
        let (dir, incident, endpoint) = match *beam {
            Beam::Directional { dir, irradiance } => (dir, irradiance, None),
            Beam::Point {
                position,
                intensity,
                min_distance,
            } => {
                let d = sub(position, p.p);
                let dist = d[0].hypot(d[1]).hypot(d[2]);
                if dist == 0. {
                    continue;
                }
                (
                    d.map(|v| v / dist),
                    intensity.map(|i| i / dist.max(min_distance).powi(2)),
                    Some(position),
                )
            }
            Beam::Area(area) => {
                let Some((dir, _, incident)) = area.incident(p.p)? else {
                    continue;
                };
                (dir, incident, Some(area.position))
            }
        };
        let nl = dot(p.n, dir).max(0.);
        if nl == 0. || dot(p.g, dir) <= 0. {
            continue;
        }
        let (shadow_dir, shadow_limit) = if let Some(position) = endpoint {
            let d = sub(position, p.origin);
            let dist = d[0].hypot(d[1]).hypot(d[2]);
            // Visibility ray still ends at the actual point emitter, not a
            // shifted point parallel to the exact shading ray.
            if dist == 0. || dot(d, dir) <= 0. || dot(d, p.g) <= 0. {
                return Err(
                    "invalid_light: finite emitter intersects numerical shading origin tolerance"
                        .into(),
                );
            }
            (d.map(|v| v / dist), dist)
        } else {
            (dir, 4e9)
        };
        stats.shadow_rays += 1;
        stats.environment_shadow_rays += u64::from(index >= beams.len());
        let Some(transmittance) = visibility(
            &Ray {
                origin: p.origin,
                direction: shadow_dir,
                t_min: 0.,
                t_max: shadow_limit,
            },
            work,
            p.triangle,
        )? else {
            stats.blocked_rays += 1;
            stats.environment_blocked_rays += u64::from(index >= beams.len());
            continue;
        };
        let f = pbr::sample(&p.material, p.n, dir, p.view)?;
        for j in 0..3 {
            rgb[j] += (f.diffuse[j] + f.specular[j]) * (incident[j] * transmittance[j]) * nl;
        }
    }
    mesh.add_direct(p, geometry, &mut rgb, stats, work)?;
    if rgb
        .iter()
        .any(|v| !v.is_finite() || *v < 0. || *v > f32::MAX as f64)
    {
        return Err("native scene-linear radiance overflow".into());
    }
    Ok(rgb)
}

/// Exactly one explicit ideal reflection per covered mirror sample. A
/// secondary ordinary hit evaluates the same GGX/direct visibility kernel
/// from the true reflected view, not the original camera direction.
fn reflect_once(
    p: &ShadingPoint,
    reflectance: V3,
    geometry: &Geometry,
    beams: &[Beam],
    environment: &[Beam],
    env: Option<&super::scene_environment::Prepared>,
    ambient: V3,
    textures: &TextureSet,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    let nv = dot(p.n, p.view);
    if nv <= 0. {
        return Err(
            "unsupported_transport: ideal mirror shading normal faces away from view".into(),
        );
    }
    let dir = unit(std::array::from_fn(|j| 2. * nv * p.n[j] - p.view[j]))?;
    if dot(p.g, dir) <= 0. {
        return Err("unsupported_transport: ideal mirror shading normal reflects through its own geometric surface".into());
    }
    let ray = Ray {
        origin: p.origin,
        direction: dir,
        t_min: 0.,
        t_max: 4e9,
    };
    stats.mirror_rays += 1;
    let radiance = if let Some(hit) = geometry.closest_except(&ray, work, Some(p.triangle))? {
        stats.mirror_geometry_hits += 1;
        match geometry.role(hit.triangle) {
            Role::IdealMirror(_)=>return Err("unsupported_transport: ideal mirror ray hit another mirror; recursive reflection is not supported".into()),
            Role::Emission(rgb)=>{
                stats.mirror_emissive_hits+=1;
                rgb
            }
            Role::Dielectric(_)=>return Err("unsupported_dielectric: cannot mix mirror and dielectric pathways".into()),
            Role::MeshEmitter(_)=>return Err("unsupported_mesh_emitter: no combined mesh emitter and mirror profile".into()),
            Role::Ordinary=>{
                let q=geometry.surface(&hit,&ray,[[0.;3];2],1,textures)?;
                if q.textured {return Err("unsupported_transport: secondary textured material".into());}
                shade(&q,geometry,beams,environment,&MeshLights::default(),ambient,stats,work)?
            }
        }
    } else if let Some(env) = env {
        stats.mirror_environment_hits += 1;
        env.escape_radiance(dir)?
    } else {
        // Missing surroundings is explicitly black, not an inferred sky.
        [0.; 3]
    };
    // Delta BSDF already integrates its cosine/Jacobian. No extra N.L or
    // inverse square for reflected directional radiance. Each output sample
    // is associated by primary coverage exactly once by the common resolver.
    Ok(std::array::from_fn(|j| reflectance[j] * radiance[j]))
}

/// Differential of the exact camera ray/triangle-plane intersection.
/// Compute the UV derivatives in its dominant-coordinate plane so neither
/// normalized edge length nor orientation is guessed. At numerical silhouette
/// tangency select conservative highest-mip via an infinite footprint.
fn uv_footprint(
    pos: [V3; 3],
    uv: [[f64; 2]; 3],
    b: [f64; 3],
    ray: &Ray,
    t: f64,
    differential: [V3; 2],
    grid: usize,
) -> Footprint {
    let here = std::array::from_fn(|j| (0..3).map(|k| uv[k][j] * b[k]).sum());
    let e1 = sub(pos[1], pos[0]);
    let e2 = sub(pos[2], pos[0]);
    let g = cross(e1, e2);
    let axis = (0..3)
        .max_by(|&a, &b| g[a].abs().total_cmp(&g[b].abs()))
        .unwrap();
    let (a, c) = ((axis + 1) % 3, (axis + 2) % 3);
    let det = e1[a] * e2[c] - e1[c] * e2[a];
    let den = dot(g, ray.direction);
    let deriv = |dd: V3| {
        if det == 0. || den == 0. || !det.is_finite() || !den.is_finite() {
            return [f64::INFINITY; 2];
        }
        let dp = sub(dd, ray.direction.map(|v| v * dot(g, dd) / den)).map(|v| v * t / grid as f64);
        let db1 = (dp[a] * e2[c] - dp[c] * e2[a]) / det;
        let db2 = (e1[a] * dp[c] - e1[c] * dp[a]) / det;
        std::array::from_fn(|j| db1 * (uv[1][j] - uv[0][j]) + db2 * (uv[2][j] - uv[0][j]))
    };
    Footprint {
        uv: here,
        dx: deriv(differential[0]),
        dy: deriv(differential[1]),
    }
}
pub fn render(scene: &Scene, w: usize, h: usize, opts: &Options) -> Result<Output, String> {
    render_textured(scene, w, h, opts, &TextureSet::prepare(&[], 0)?)
}
pub fn render_textured(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
) -> Result<Output, String> {
    render_environment(scene, w, h, opts, textures, None)
}
/// HDRI contributes only incident direct light; uncovered primary rays remain
/// transparent. No screen-space environment visibility or reflection shortcut.
pub fn render_environment(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
    env: Option<&super::scene_environment::Prepared>,
) -> Result<Output, String> {
    render_transport(scene, w, h, opts, textures, env, None)
}
pub fn render_transport(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
    env: Option<&super::scene_environment::Prepared>,
    transport: Option<&Transport>,
) -> Result<Output, String> {
    render_indirect_transport(scene, w, h, opts, textures, env, transport, None)
}
/// Static opt-in single diffuse interreflection. All previous callers keep
/// the same direct-only path via render_transport.
pub fn render_indirect_transport(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
    env: Option<&super::scene_environment::Prepared>,
    transport: Option<&Transport>,
    indirect: Option<&Indirect>,
) -> Result<Output, String> {
    let plan = prepare_plan(scene, w, h, opts, textures, env, transport, indirect)?;
    admit_total_rays(plan.planned)?;
    let pixels = checked_pixels(w, h)?;
    let samples = plan.samples;
    crate::resource_limits::reserve(pixels * 16)?;
    let mut d = Vec::new();
    d.try_reserve_exact(pixels * 4)
        .map_err(|e| format!("native scene beauty allocation: {e}"))?;
    d.resize(pixels * 4, 0.);
    let mut work = MAX_TRAVERSAL;
    let stats = render_raw(
        scene,
        w,
        h,
        opts,
        textures,
        env,
        plan,
        &mut work,
        |i, sum, alpha| {
            // Old static FLOAT32 path: exactly the original operations.
            for j in 0..3 {
                d[i * 4 + j] = (sum[j] / samples as f64) as f32;
            }
            d[i * 4 + 3] = alpha as f32 / samples as f32;
        },
    )?;
    Ok(Output {
        width: w,
        height: h,
        associated_rgba: d,
        stats,
    })
}

fn checked_pixels(w: usize, h: usize) -> Result<usize, String> {
    let pixels = w
        .checked_mul(h)
        .ok_or("limit_exceeded: scene beauty pixel count")?;
    if w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || pixels as u64 > crate::resource_limits::current().max_pixels
    {
        return Err(
            "limit_exceeded: native scene beauty target 1..4096 and session max_pixels".into(),
        );
    }
    Ok(pixels)
}
fn admit_total_rays(planned: u64) -> Result<(), String> {
    if planned > MAX_RAYS.min(crate::resource_limits::current().max_samples) {
        return Err("limit_exceeded: native scene beauty planned camera/light rays exceed 48000000 (including optional mirror, temporal, dielectric or indirect rays) or session max_samples".into());
    }
    Ok(())
}
struct RenderPlan {
    camera: CameraRays,
    lens: Vec<LensSample>,
    beams: Vec<Beam>,
    roles: Vec<Role>,
    samples: u64,
    planned: u64,
    mesh_samples: usize,
    indirect: Option<IndirectQuadrature>,
}
fn prepare_plan(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
    env: Option<&super::scene_environment::Prepared>,
    transport: Option<&Transport>,
    indirect: Option<&Indirect>,
) -> Result<RenderPlan, String> {
    let environment: &[Beam] = env.map_or(&[], |env| env.beams.as_slice());
    super::scene::validate(scene)?;
    let roles = transport
        .map(|t| t.roles(scene, textures))
        .transpose()?
        .unwrap_or_default();
    let indirect = if let Some(profile) = indirect {
        if opts.ambient_irradiance != [0.; 3] {
            return Err("unsupported_indirect: explicit diffuse interreflection requires zero unoccluded ambient fill; use direct light sources or HDRI".into());
        }
        if transport.is_some_and(Transport::retains_escape) {
            return Err("unsupported_indirect: diffuse interreflection does not combine with ideal mirror or dielectric transport".into());
        }
        if !textures.is_empty()
            || scene.nodes.iter().any(|n| {
                let m = &scene.materials[n.material];
                [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                    .iter()
                    .any(|s| s.is_some())
            })
        {
            return Err("unsupported_indirect: untextured secondary geometry required, no inferred secondary texture differentials".into());
        }
        Some(IndirectQuadrature::prepare(profile)?)
    } else {
        None
    };
    let mirror_ray = u64::from(transport.is_some_and(Transport::has_mirror));
    let mesh_samples = if transport.is_some_and(Transport::has_mesh_emitter) {
        mesh_emitter::planned_samples(scene, &roles)?
    } else {
        0
    };
    let glass = roles.iter().find_map(|r| {
        if let Role::Dielectric(g) = r {
            Some(*g)
        } else {
            None
        }
    });
    if glass.is_some()
        && (opts.lens.is_some()
            || opts.ambient_irradiance != [0.; 3]
            || !scene.lights.is_empty()
            || !opts.suns.is_empty()
            || !opts.area_lights.is_empty())
    {
        return Err("unsupported_dielectric: closed convex dielectric requires pinhole, zero ambient and no direct/sun/area lights; explicit exterior emission or HDRI only".into());
    }
    if glass.is_some() {
        if let Some(env) = env {
            env.max_escape_radiance()?;
        }
    }
    let pixels = checked_pixels(w, h)?;
    if !matches!(opts.pixel_grid, 1 | 2 | 4)
        || opts
            .ambient_irradiance
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
    {
        return Err("invalid_scene_beauty: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let lens = lens_samples(&camera, opts.lens.as_ref())?;
    let beams = shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64 * lens.len() as u64;
    let rays_per_sample = if let Some(g) = glass {
        2 + 2 * g.max_segments as u64
    } else {
        1 + mirror_ray + beams.len() as u64 + environment.len() as u64 + mesh_samples as u64
    };
    // Each indirect direction can hit a secondary and require every
    // admitted direct source's visibility ray. Include this worst-case
    // full secondary direct plan even when a sample actually misses.
    let rays_per_sample = rays_per_sample
        .checked_mul(1 + indirect.as_ref().map_or(0, |i| i.samples as u64))
        .ok_or("limit_exceeded: native indirect ray plan")?;
    let planned = (pixels as u64)
        .checked_mul(samples)
        .and_then(|n| n.checked_mul(rays_per_sample))
        .ok_or("limit_exceeded: native scene beauty planned rays")?;
    Ok(RenderPlan {
        camera,
        lens,
        beams,
        roles,
        samples,
        planned,
        mesh_samples,
        indirect,
    })
}
/// Accumulate each exact per-pixel spatial radiance sum and integer primary
/// hit count without resolving either to FLOAT32. A shutter owns an aggregate
/// traversal budget; static callers pass their original single-frame budget.
fn render_raw(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &Options,
    textures: &TextureSet,
    env: Option<&super::scene_environment::Prepared>,
    plan: RenderPlan,
    work: &mut u64,
    mut resolve: impl FnMut(usize, V3, u64),
) -> Result<Stats, String> {
    let RenderPlan {
        camera,
        lens,
        beams,
        roles,
        mesh_samples,
        indirect,
        ..
    } = plan;
    let environment: &[Beam] = env.map_or(&[], |e| e.beams.as_slice());
    let geometry = Geometry::compile(scene, textures, &roles)?;
    if geometry.is_none() && roles.iter().any(|r| matches!(r, Role::MeshEmitter(_))) {
        return Err("invalid_mesh_emitter: empty emitter geometry".into());
    }
    if geometry.is_none() && roles.iter().any(|r| matches!(r, Role::Dielectric(_))) {
        return Err("invalid_dielectric: empty closed convex mesh".into());
    }
    let differential = camera.differential();
    let mut stats = Stats {
        aperture_samples: lens.len(),
        indirect_sample_directions: indirect.as_ref().map_or(0, |i| i.samples),
        environment_samples: environment.len(),
        area_samples: beams.iter().filter(|b| matches!(b, Beam::Area(_))).count(),
        ..Stats::default()
    };
    let start_work = *work;
    if let Some(geometry) = geometry {
        let glass = if roles.iter().any(|r| matches!(r, Role::Dielectric(_))) {
            let c = dielectric::Certified::certify(&geometry, scene, env)?
                .ok_or("invalid_dielectric: empty convex boundary")?;
            stats.environment_samples = 0;
            Some(c)
        } else {
            None
        };
        let mesh = if roles.iter().any(|r| matches!(r, Role::MeshEmitter(_))) {
            MeshLights::build(&geometry, mesh_samples)?
        } else {
            MeshLights::default()
        };
        stats.mesh_emitter_samples = mesh.samples;
        stats.mesh_emitter_triangles = mesh.active_triangles;
        stats.mesh_emitter_active_area = mesh.active_area;
        stats.triangles = geometry.index.triangles();
        if camera.near <= 4e9 {
            for y in 0..h {
                crate::guard::check();
                for x in 0..w {
                    let mut sum = [0.; 3];
                    let mut alpha = 0u64;
                    for v in 0..opts.pixel_grid {
                        for u in 0..opts.pixel_grid {
                            let off = |i: usize| (i as f64 + 0.5) / opts.pixel_grid as f64;
                            let dir = camera.direction(x as f64 + off(u), y as f64 + off(v));
                            // Integrate aperture and image-plane samples jointly.
                            // The UV derivatives hold the lens point fixed;
                            // integrating aperture samples is the actual defocus,
                            // not an additional footprint/post-process blur.
                            for sample in &lens {
                                let ray = sample.ray(&camera, dir);
                                stats.primary_rays += 1;
                                if let Some(hit) = geometry.closest(&ray, work)? {
                                    let role = geometry.role(hit.triangle);
                                    let lin = if matches!(role, Role::Dielectric(_)) {
                                        glass
                                            .as_ref()
                                            .ok_or("internal: missing dielectric certification")?
                                            .trace(&geometry, &hit, &ray, env, &mut stats, work)?
                                    } else {
                                        let p = geometry.surface(
                                            &hit,
                                            &ray,
                                            differential,
                                            opts.pixel_grid,
                                            textures,
                                        )?;
                                        if p.textured {
                                            stats.textured_subsamples += 1;
                                        }
                                        match role {
                                            Role::Ordinary => {
                                                let direct = shade(
                                                    &p,
                                                    &geometry,
                                                    &beams,
                                                    environment,
                                                    &mesh,
                                                    opts.ambient_irradiance,
                                                    &mut stats,
                                                    work,
                                                )?;
                                                if let Some(q) = &indirect {
                                                    let diffuse = q.diffuse(
                                                        &p,
                                                        &geometry,
                                                        &beams,
                                                        environment,
                                                        &mesh,
                                                        textures,
                                                        &mut stats,
                                                        work,
                                                    )?;
                                                    let sum = std::array::from_fn(|j| {
                                                        direct[j] + diffuse[j]
                                                    });
                                                    if sum.iter().any(|x| {
                                                        !x.is_finite()
                                                            || *x < 0.
                                                            || *x > f32::MAX as f64
                                                    }) {
                                                        return Err("native direct plus diffuse interreflection radiance overflow".into());
                                                    }
                                                    sum
                                                } else {
                                                    direct
                                                }
                                            }
                                            Role::IdealMirror(reflectance) => reflect_once(
                                                &p,
                                                reflectance,
                                                &geometry,
                                                &beams,
                                                environment,
                                                env,
                                                opts.ambient_irradiance,
                                                textures,
                                                &mut stats,
                                                work,
                                            )?,
                                            Role::Emission(rgb) => {
                                                stats.primary_emissive_hits += 1;
                                                rgb
                                            }
                                            Role::MeshEmitter(emitter) => {
                                                stats.primary_emissive_hits += 1;
                                                stats.primary_mesh_emissive_hits += 1;
                                                emitter.radiance
                                            }
                                            Role::Dielectric(_) => unreachable!(),
                                        }
                                    };
                                    for j in 0..3 {
                                        sum[j] += lin[j];
                                    }
                                    alpha += 1;
                                }
                            }
                        }
                    }
                    resolve(y * w + x, sum, alpha);
                    stats.covered_subsamples += alpha;
                    if alpha > 0 {
                        stats.covered_pixels += 1;
                    }
                }
            }
        }
    }
    stats.traversal_work = start_work - *work;
    Ok(stats)
}

/// A deterministic uniform box shutter, expressed in the same seconds as
/// the native scene animation rails (not a UI angle, frame index or blur radius).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shutter {
    pub open_seconds: f64,
    pub close_seconds: f64,
    pub samples: usize,
}
impl Shutter {
    pub fn taps(&self) -> Result<Vec<f64>, String> {
        let a = self.open_seconds;
        let b = self.close_seconds;
        if !a.is_finite()
            || !b.is_finite()
            || a.abs() > MAX_WORLD
            || b.abs() > MAX_WORLD
            || b <= a
            || b - a > 60.
            || !matches!(self.samples, 2 | 4 | 8 | 16 | 32 | 64)
        {
            return Err("invalid_shutter: finite increasing open/close seconds within +/-1e9, duration <=60 sec and 2/4/8/16/32/64 samples required".into());
        }
        let mut v = Vec::with_capacity(self.samples);
        for i in 0..self.samples {
            let t = a + (b - a) * ((i as f64 + 0.5) / self.samples as f64);
            if !(a < t && t < b) || v.last().is_some_and(|last| *last >= t) {
                return Err("invalid_shutter: temporal midpoint samples not strictly representable within shutter interval".into());
            }
            v.push(t);
        }
        Ok(v)
    }
}
pub struct ShutterOutput {
    pub output: Output,
    pub tap_times_seconds: Vec<f64>,
    pub samples_per_pixel: u64,
    pub planned_rays: u64,
    pub compiled_triangle_samples: u64,
}
fn bounded_track<T>(track: &Option<super::animate::Keys<T>>, value: impl Fn(&T) -> bool) -> bool {
    track
        .as_ref()
        .is_none_or(|k| k.times.iter().all(|t| t.abs() <= MAX_WORLD) && k.values.iter().all(value))
}
/// Validate every authored key in this strict shutter profile, not merely
/// those that happen to coincide with the selected temporal sample centers.
fn validate_shutter_animation(
    scene: &Scene,
    animation: &super::animate::Animation,
) -> Result<(), String> {
    super::animate::validate(scene, animation)?;
    for node in &animation.nodes {
        if node.translation.is_none() && node.rotation.is_none() && node.scale.is_none() {
            return Err(
                "invalid_shutter: a node animation must explicitly author at least one TRS track"
                    .into(),
            );
        }
        if !bounded_track(&node.translation, |v| bounded_vec(*v))
            || !bounded_track(&node.rotation, |q| {
                let norm = q.iter().map(|x| x * x).sum::<f64>().sqrt();
                norm.is_finite() && norm >= 1e-12
            })
            || !bounded_track(&node.scale, |v| {
                v.iter().all(|x| (1e-6..=1e6).contains(&x.abs()))
            })
            || node.scale.as_ref().is_some_and(|k| {
                k.values.windows(2).any(|v| {
                    (0..3).any(|j| v[0][j].is_sign_negative() != v[1][j].is_sign_negative())
                })
            })
        {
            return Err("invalid_shutter: bounded node translation/quaternion keys and nonsingular scale tracks (no zero/sign crossings) required".into());
        }
    }
    if let Some(c) = &animation.camera {
        if !bounded_track(&c.eye, |v| bounded_vec(*v))
            || !bounded_track(&c.pan, |v| v.abs() <= 360_000.)
            || !bounded_track(&c.tilt, |v| v.abs() <= 360_000.)
            || !bounded_track(&c.roll, |v| v.abs() <= 360_000.)
        {
            return Err(
                "invalid_shutter: bounded camera eye and authored Euler degree keys required"
                    .into(),
            );
        }
    }
    let nonnegative = |v: &V3| v.iter().all(|x| (0. ..=MAX_WORLD).contains(x));
    for l in &animation.lights {
        if !bounded_track(&l.radiance, nonnegative)
            || !bounded_track(&l.intensity, nonnegative)
            || !bounded_track(&l.position, |v| bounded_vec(*v))
            || !bounded_track(&l.min_distance, |v| (1e-6..=1e6).contains(v))
            || !bounded_track(&l.travel_direction, |v| bounded_vec(*v) && unit(*v).is_ok())
        {
            return Err("invalid_shutter: bounded nonnegative light radiance/intensity and valid position/direction/min_distance keys required".into());
        }
        if let Some(k) = &l.travel_direction {
            for pair in k.values.windows(2) {
                // Existing light rail interpolation is component-linear.
                // Antipodal directions have a singular intermediate zero;
                // require intermediate authored keys rather than infer an arc.
                if dot(unit(pair[0])?, unit(pair[1])?) <= -1. + 1e-12 {
                    return Err("invalid_shutter: directional light keys interpolate through an undefined antipodal direction".into());
                }
            }
        }
    }
    Ok(())
}

fn shutter_clone_budget(scene:&Scene,taps:usize)->Result<(usize,u64),String>{
    shutter_clone_budget_profile(scene,taps,false)
}
fn shutter_clone_budget_profile(scene: &Scene, taps: usize, allow_articulation:bool) -> Result<(usize, u64), String> {
    use super::{primitives::Primitive, scene::Source};
    let mut counts = Vec::with_capacity(scene.sources.len());
    let mut bytes = std::mem::size_of::<Scene>();
    let add = |n: usize, b: usize| {
        n.checked_add(b)
            .ok_or("limit_exceeded: shutter scene clone bytes")
    };
    for source in &scene.sources {
        let (count,clone_bytes)=match source{
            Source::Primitive{primitive}=>{
                let extra=match primitive{
                    Primitive::Lathe{profile,..}|Primitive::ExtrudePath{profile,..}=>std::mem::size_of_val(profile.as_slice()),
                    _=>0,
                };
                (primitive.counts()?,extra)
            }
            Source::Stream{stream}=>{
                ((stream.vertices.len(),stream.indices.len()),
                  add(std::mem::size_of_val(stream.vertices.as_slice()),std::mem::size_of_val(stream.indices.as_slice()))?)
            }
            Source::Skin{skin} if allow_articulation=>{
                // One retained posed stream, one replacement stream and
                // bounded temporary sparse morph sums; no full rig clone.
                let v=skin.stream.vertices.len();let t=skin.stream.indices.len();
                ((v,t),add(v.checked_mul(224).ok_or("limit_exceeded: posed stream vertex memory")?,
                  t.checked_mul(24).ok_or("limit_exceeded: posed stream topology memory")?)?)
            }
            _=>return Err("unsupported_shutter: explicit opaque static-topology primitive/stream geometry and native node TRS animation required; skin, implicit contours and embedded glTF are not this profile".into())
        };
        bytes = add(bytes, add(clone_bytes, std::mem::size_of::<Source>())?)?;
        counts.push(count);
    }
    let (mut vertices, mut triangles) = (0u64, 0u64);
    for n in &scene.nodes {
        let (v, t) = counts[n.source];
        vertices = vertices
            .checked_add(v as u64)
            .ok_or("limit_exceeded: shutter vertices")?;
        triangles = triangles
            .checked_add(t as u64)
            .ok_or("limit_exceeded: shutter triangles")?;
    }
    // Unreferenced raw descriptors are still copied and shape-validated by
    // the native scene contract, so they must not bypass the temporal work
    // bound just because they emit no draw.
    let (source_vertices, source_triangles) = counts
        .iter()
        .try_fold((0u64, 0u64), |(v, t), &(nv, nt)| {
            Some((v.checked_add(nv as u64)?, t.checked_add(nt as u64)?))
        })
        .ok_or("limit_exceeded: shutter source topology")?;
    let admitted_vertices = vertices.max(source_vertices);
    let admitted_triangles = triangles.max(source_triangles);
    if admitted_vertices > 500_000
        || admitted_triangles > 250_000
        || admitted_vertices.saturating_mul(taps as u64) > 4_000_000
        || admitted_triangles.saturating_mul(taps as u64) > 2_000_000
    {
        return Err("limit_exceeded: shutter per-tap 500000 vertices/250000 triangles or aggregate rebuilt or source-validated 4000000 vertices/2000000 triangles".into());
    }
    // Node/matrix, light, material and temporary sampled contexts. Scene
    // descriptors are already bounded by scene::validate.
    bytes = add(bytes, 2 * std::mem::size_of_val(scene.nodes.as_slice()))?;
    bytes = add(bytes, 2 * std::mem::size_of_val(scene.lights.as_slice()))?;
    bytes = add(bytes, std::mem::size_of_val(scene.materials.as_slice()))?;
    Ok((bytes, triangles * taps as u64))
}
#[derive(Clone, Copy, Default)]
struct ExposurePixel {
    rgb: V3,
    hits: u64,
}
fn add_tap_stats(total: &mut Stats, tap: Stats) {
    total.covered_subsamples += tap.covered_subsamples;
    total.primary_rays += tap.primary_rays;
    total.aperture_samples = tap.aperture_samples;
    total.area_samples = total.area_samples.max(tap.area_samples);
    total.environment_samples = total.environment_samples.max(tap.environment_samples);
    total.environment_shadow_rays += tap.environment_shadow_rays;
    total.environment_blocked_rays += tap.environment_blocked_rays;
    total.mirror_rays += tap.mirror_rays;
    total.mirror_geometry_hits += tap.mirror_geometry_hits;
    total.mirror_environment_hits += tap.mirror_environment_hits;
    total.mirror_emissive_hits += tap.mirror_emissive_hits;
    total.primary_emissive_hits += tap.primary_emissive_hits;
    total.shadow_rays += tap.shadow_rays;
    total.blocked_rays += tap.blocked_rays;
    total.textured_subsamples += tap.textured_subsamples;
    total.triangles = total.triangles.max(tap.triangles);
    total.traversal_work += tap.traversal_work;
}

/// Truly time-sampled camera rays and opaque geometry. No post-resolve blur,
/// vector extrapolation, screen-space fill or averaging independently rounded
/// output frames. One accumulator and one global traversal/ray admission.
pub fn render_shutter(
    scene: &Scene,
    animation: &super::animate::Animation,
    w: usize,
    h: usize,
    opts: &Options,
    env: Option<&super::scene_environment::Prepared>,
    transport: Option<&Transport>,
    shutter: &Shutter,
) -> Result<ShutterOutput, String> {
    let taps = shutter.taps()?;
    let pixels = checked_pixels(w, h)?;
    if opts.lens.is_some() || transport.is_some_and(|t| t.retains_escape() || t.has_mesh_emitter())
    {
        return Err("unsupported_shutter: strictly pinhole shutter with no lens tuple, ideal mirror, dielectric or mesh emitter transport; use static beauty for those profiles".into());
    }
    if !matches!(opts.pixel_grid, 1 | 2 | 4) {
        return Err("invalid_shutter: pixel_grid must be 1, 2 or 4".into());
    }
    let samples = (opts.pixel_grid * opts.pixel_grid * taps.len()) as u64;
    admit_total_rays(
        (pixels as u64)
            .checked_mul(samples)
            .ok_or("limit_exceeded: shutter camera rays")?,
    )?;
    super::scene::validate(scene)?;
    validate_shutter_animation(scene, animation)?;
    if scene.nodes.iter().any(|n| {
        let m = &scene.materials[n.material];
        [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
            .iter()
            .any(|s| s.is_some())
    }) {
        return Err("unsupported_shutter: this geometric shutter profile is explicitly untextured; no inferred temporal texture motion".into());
    }
    let (clone_bytes, compiled_triangle_samples) = shutter_clone_budget(scene, taps.len())?;
    let buffers = pixels
        .checked_mul(std::mem::size_of::<ExposurePixel>() + 16)
        .and_then(|b| b.checked_add(clone_bytes))
        .ok_or("limit_exceeded: shutter accumulator memory")?;
    crate::resource_limits::reserve(buffers)?;
    let textures = TextureSet::prepare(&[], 0)?;
    let mut sampled = scene.clone();
    let apply = |s: &mut Scene, time: f64| -> Result<(), String> {
        let context = super::animate::sample_context(scene, animation, time)?;
        s.nodes = context.nodes;
        s.camera = context.camera;
        s.lights = context.lights;
        Ok(())
    };
    // Pre-plan EVERY sample before output allocation or geometric rebuild.
    // Active beam counts can differ when a keyed light switches on/off.
    let mut planned = 0u64;
    let mut plans = Vec::with_capacity(taps.len());
    for &time in &taps {
        crate::guard::check();
        apply(&mut sampled, time)?;
        let p = prepare_plan(&sampled, w, h, opts, &textures, env, transport, None)?;
        planned = planned
            .checked_add(p.planned)
            .ok_or("limit_exceeded: aggregate shutter rays")?;
        admit_total_rays(planned)?;
        plans.push(p.planned);
    }
    crate::resource_limits::reserve(pixels * std::mem::size_of::<ExposurePixel>())?;
    let mut accum = Vec::new();
    accum
        .try_reserve_exact(pixels)
        .map_err(|e| format!("shutter accumulation memory: {e}"))?;
    accum.resize(pixels, ExposurePixel::default());
    let mut stats = Stats::default();
    let mut work = MAX_TRAVERSAL;
    for (&time, expected) in taps.iter().zip(plans) {
        crate::guard::check();
        apply(&mut sampled, time)?;
        let p = prepare_plan(&sampled, w, h, opts, &textures, env, transport, None)?;
        if p.planned != expected {
            return Err("internal: shutter sampled ray plan changed".into());
        }
        let tap = render_raw(
            &sampled,
            w,
            h,
            opts,
            &textures,
            env,
            p,
            &mut work,
            |i, rgb, hits| {
                let a = &mut accum[i];
                for j in 0..3 {
                    a.rgb[j] += rgb[j];
                }
                a.hits += hits;
            },
        )?;
        add_tap_stats(&mut stats, tap);
    }
    crate::resource_limits::reserve(pixels * 16)?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(pixels * 4)
        .map_err(|e| format!("shutter output memory: {e}"))?;
    for a in accum {
        // One FLOAT32 cast AFTER averaging all spatial and temporal raw f64
        // radiance sums. Hits are counted before any coverage rounding.
        let rgb = a.rgb.map(|x| x / samples as f64);
        if a.hits > samples
            || rgb
                .iter()
                .any(|x| !x.is_finite() || *x < 0. || *x > f32::MAX as f64)
        {
            return Err(
                "invalid_shutter: resolved exposure radiance/coverage out of bounds".into(),
            );
        }
        result.extend(rgb.map(|x| x as f32));
        result.push((a.hits as f64 / samples as f64) as f32);
        stats.covered_pixels += usize::from(a.hits != 0);
    }
    Ok(ShutterOutput {
        output: Output {
            width: w,
            height: h,
            associated_rgba: result,
            stats,
        },
        tap_times_seconds: taps,
        samples_per_pixel: samples,
        planned_rays: planned,
        compiled_triangle_samples,
    })
}

#[cfg(test)]
mod texture_ray_tests {
    use super::*;
    #[test]
    fn analytic_uv_differential_agrees_with_independent_nearby_camera_ray_plane_intersections() {
        let c = crate::camera_projection::Camera {
            eye: [1.2, -0.5, -3.],
            pan: 7.,
            tilt: -11.,
            roll: 3.,
            sensor_height: 24.,
            focal_length: 35.,
            near: 0.1,
        };
        let cam = CameraRays::new(&c, 641, 359).unwrap();
        let pos = [[-2., -2., 4.], [3., -1., 5.], [-1., 4., 6.]];
        let uv = [[0.2, -0.3], [2.7, 0.4], [-0.1, 1.9]];
        let e1 = sub(pos[1], pos[0]);
        let e2 = sub(pos[2], pos[0]);
        let g = cross(e1, e2);
        // Independent Gram solve for the UV at a neighboring ray/plane intersection.
        let direct = |x: f64, y: f64| {
            let dir = cam.direction(x, y);
            let t = dot(g, sub(pos[0], c.eye)) / dot(g, dir);
            let p: V3 = std::array::from_fn(|j| c.eye[j] + t * dir[j]);
            let d = sub(p, pos[0]);
            let (a, b, z) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
            let den = a * z - b * b;
            let (u, v) = (
                (dot(d, e1) * z - dot(d, e2) * b) / den,
                (dot(d, e2) * a - dot(d, e1) * b) / den,
            );
            let weights = [1. - u - v, u, v];
            let q = std::array::from_fn::<_, 2, _>(|j| {
                (0..3).map(|k| weights[k] * uv[k][j]).sum::<f64>()
            });
            (q, weights, t, dir)
        };
        let (x, y) = (325.25, 177.75);
        let (q, b, t, dir) = direct(x, y);
        let r = Ray {
            origin: c.eye,
            direction: dir,
            t_min: 0.1,
            t_max: 100.,
        };
        let f = uv_footprint(pos, uv, b, &r, t, cam.differential(), 2);
        for j in 0..2 {
            assert!((f.uv[j] - q[j]).abs() < 1e-12);
        }
        let h = 1e-3;
        let dx = (direct(x + h, y).0, direct(x - h, y).0);
        let dy = (direct(x, y + h).0, direct(x, y - h).0);
        for j in 0..2 {
            assert!((f.dx[j] - (dx.0[j] - dx.1[j]) / (4. * h)).abs() < 1e-10);
            assert!((f.dy[j] - (dy.0[j] - dy.1[j]) / (4. * h)).abs() < 1e-10);
        }
    }
}

#[cfg(test)]
mod lens_geometry_tests {
    use super::*;
    #[test]
    fn aperture_quadrature_has_unbiased_centroid_and_exact_uniform_disk_radial_second_moment() {
        let c = crate::camera_projection::Camera {
            eye: [0.; 3],
            pan: 0.,
            tilt: 0.,
            roll: 0.,
            sensor_height: 24.,
            focal_length: 35.,
            near: 0.1,
        };
        let camera = CameraRays::new(&c, 32, 32).unwrap();
        for count in [4, 16, 64, 256] {
            let lens = Lens {
                focus_distance: 4.,
                aperture_radius: 0.8,
                samples: count,
            };
            let samples = lens_samples(&camera, Some(&lens)).unwrap();
            let mut centroid = [0.; 3];
            let mut second = 0.;
            for s in samples {
                for j in 0..3 {
                    centroid[j] += s.origin[j];
                }
                second += dot(s.origin, s.origin);
            }
            assert!(centroid.iter().all(|v| v.abs() < 1e-12));
            assert!((second / count as f64 - 0.8f64.powi(2) / 2.).abs() < 1e-12);
        }
    }
    #[test]
    fn rotated_aperture_rays_land_on_exact_common_camera_focus_plane() {
        let c = crate::camera_projection::Camera {
            eye: [1.2, -2., 3.],
            pan: 37.,
            tilt: -15.,
            roll: 24.,
            sensor_height: 24.,
            focal_length: 35.,
            near: 0.1,
        };
        let (w, h) = (641, 359);
        let camera = CameraRays::new(&c, w, h).unwrap();
        let lens = Lens {
            focus_distance: 8.,
            aperture_radius: 1.,
            samples: 64,
        };
        let samples = lens_samples(&camera, Some(&lens)).unwrap();
        assert_eq!(samples.len(), 64);
        let (x, y) = (513.25, 101.75);
        let dir = camera.direction(x, y);
        let mut mean = [0.; 2];
        for sample in samples {
            let local = c.view(sample.origin).unwrap();
            assert!(local[2].abs() < 1e-12);
            assert!(local[0].hypot(local[1]) <= 1.0 && local[0].hypot(local[1]) > 0.);
            mean[0] += local[0];
            mean[1] += local[1];
            let ray = sample.ray(&camera, dir);
            let focus =
                std::array::from_fn(|j| ray.origin[j] + lens.focus_distance * ray.direction[j]);
            let p = c.project(focus, w as u32, h as u32).unwrap().unwrap();
            assert!(
                (p[0] - x).abs() < 1e-10
                    && (p[1] - y).abs() < 1e-10
                    && (p[2] - lens.focus_distance).abs() < 1e-12,
                "{p:?}"
            );
            assert_eq!(ray.t_min, c.near);
        }
        assert!(mean.iter().all(|v| v.abs() < 1e-12));
    }
    #[test]
    fn fixed_aperture_ray_uv_differential_matches_independent_neighbor_intersections() {
        let c = crate::camera_projection::Camera {
            eye: [1.2, -0.5, -3.],
            pan: 7.,
            tilt: -11.,
            roll: 3.,
            sensor_height: 24.,
            focal_length: 35.,
            near: 0.1,
        };
        let cam = CameraRays::new(&c, 641, 359).unwrap();
        let sample = lens_samples(
            &cam,
            Some(&Lens {
                focus_distance: 7.,
                aperture_radius: 0.6,
                samples: 16,
            }),
        )
        .unwrap()[6];
        let positions = [[-2., -2., 4.], [3., -1., 5.], [-1., 4., 6.]];
        let uv = [[0.2, -0.3], [2.7, 0.4], [-0.1, 1.9]];
        let a = sub(positions[1], positions[0]);
        let b = sub(positions[2], positions[0]);
        let n = cross(a, b);
        let eval = |x: f64, y: f64| {
            let ray = sample.ray(&cam, cam.direction(x, y));
            let t = dot(n, sub(positions[0], ray.origin)) / dot(n, ray.direction);
            let p = std::array::from_fn(|j| ray.origin[j] + t * ray.direction[j]);
            let v = sub(p, positions[0]);
            let (aa, ab, bb) = (dot(a, a), dot(a, b), dot(b, b));
            let den = aa * bb - ab * ab;
            let u = (dot(v, a) * bb - dot(v, b) * ab) / den;
            let w = (dot(v, b) * aa - dot(v, a) * ab) / den;
            let bary = [1. - u - w, u, w];
            let coord: [f64; 2] = std::array::from_fn(|j| (0..3).map(|k| uv[k][j] * bary[k]).sum());
            (coord, bary, t, ray)
        };
        let (x, y) = (325.25, 177.75);
        let (q, bary, t, ray) = eval(x, y);
        let f = uv_footprint(positions, uv, bary, &ray, t, cam.differential(), 2);
        let h = 1e-3;
        let dx = (eval(x + h, y).0, eval(x - h, y).0);
        let dy = (eval(x, y + h).0, eval(x, y - h).0);
        for j in 0..2 {
            assert!((f.uv[j] - q[j]).abs() < 1e-12);
            assert!((f.dx[j] - (dx.0[j] - dx.1[j]) / (4. * h)).abs() < 1e-10);
            assert!((f.dy[j] - (dy.0[j] - dy.1[j]) / (4. * h)).abs() < 1e-10);
        }
    }
}
