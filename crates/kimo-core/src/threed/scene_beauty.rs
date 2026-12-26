//! Matching scene-linear native opaque foreground beauty. No display tone map,
//! no hidden texture fallback, and associated color is kept out of straight Frame.
use super::{
    mesh::Mesh,
    pbr::{self, Material},
    scene::Scene,
    shadow_catcher::{
        self, bounded_vec, cross, dot, sub, Beam, CameraRays, Sun, MAX_RAYS, MAX_TRAVERSAL, V3,
    },
    spatial::{Hit, Occluders, Ray},
    vertex_stream::unit,
};
use serde::{Deserialize, Serialize};

fn default_grid() -> usize {
    2
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub ambient_irradiance: V3,
    #[serde(default)]
    pub suns: Vec<Sun>,
    #[serde(default = "default_grid")]
    pub pixel_grid: usize,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub covered_pixels: usize,
    pub covered_subsamples: u64,
    pub primary_rays: u64,
    pub shadow_rays: u64,
    pub blocked_rays: u64,
    pub traversal_work: u64,
    pub triangles: usize,
}
/// Intentionally NOT a straight-alpha Frame: RGB is already associated
/// with per-pixel geometric coverage and must be composited exactly once.
pub struct Output {
    pub width: usize,
    pub height: usize,
    pub associated_rgba: Vec<f32>,
    pub stats: Stats,
}
struct Surface {
    pbr: Material,
    double_sided: bool,
}
struct Triangle {
    indices: [u32; 3],
    geometric: V3,
    surface: usize,
}
struct Geometry {
    index: Occluders,
    normals: Vec<V3>,
    triangles: Vec<Triangle>,
    surfaces: Vec<Surface>,
}
impl Geometry {
    fn compile(scene: &Scene) -> Result<Option<Self>, String> {
        let compiled = shadow_catcher::opaque_geometry(scene)?;
        if compiled.draws.is_empty() {
            return Ok(None);
        }
        let (v, t) = (compiled.stats.vertices, compiled.stats.triangles);
        crate::resource_limits::reserve(v * 160 + t * 480)?;
        let mut mesh = Mesh {
            positions: Vec::with_capacity(v),
            indices: Vec::with_capacity(t),
        };
        let mut normals = Vec::with_capacity(v);
        let mut triangles = Vec::with_capacity(t);
        let mut surfaces = Vec::with_capacity(compiled.draws.len());
        for draw in &compiled.draws {
            crate::guard::check();
            draw.surface.validate(&[])?;
            let surf = surfaces.len();
            surfaces.push(Surface {
                pbr: Material {
                    albedo: draw.surface.albedo,
                    metallic: draw.surface.metallic,
                    roughness: draw.surface.roughness.max(0.001),
                },
                double_sided: draw.surface.double_sided,
            });
            let st = super::node_ingest::transform(&draw.stream, draw.world)?;
            let base = mesh.positions.len() as u32;
            mesh.positions
                .extend(st.vertices.iter().map(|v| v.position.map(f64::from)));
            normals.extend(st.vertices.iter().map(|v| v.normal.map(f64::from)));
            for face in st.indices {
                let indices = face.map(|i| i + base);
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
            triangles,
            surfaces,
        }))
    }
    fn closest(&self, ray: &Ray, work: &mut u64) -> Result<Option<Hit>, String> {
        self.index.closest(ray, work, |id| {
            let t = &self.triangles[id];
            self.surfaces[t.surface].double_sided || dot(t.geometric, ray.direction) < 0.
        })
    }
    fn surface(&self, hit: &Hit, ray: &Ray) -> Result<ShadingPoint<'_>, String> {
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
        if dot(g, ray.direction) > 0. {
            g = g.map(|v| -v);
            n = n.map(|v| -v);
        }
        // A raw normal pointing below its own triangle is not a valid outward
        // shading normal. Reject rather than secretly changing artist normals.
        if dot(g, n) <= 0. {
            return Err("invalid_shading_normal: normal must face its geometric hemisphere".into());
        }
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
            material: &surface.pbr,
            triangle: hit.triangle,
        })
    }
}
struct ShadingPoint<'a> {
    p: V3,
    origin: V3,
    g: V3,
    n: V3,
    view: V3,
    material: &'a Material,
    triangle: usize,
}

fn shade(
    p: &ShadingPoint<'_>,
    geometry: &Geometry,
    beams: &[Beam],
    ambient: V3,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    // Explicit unoccluded Lambertian fill; no environment reflection or GI.
    let mut rgb = std::array::from_fn(|j| {
        ambient[j] * p.material.albedo[j] * (1. - p.material.metallic) / std::f64::consts::PI
    });
    if dot(p.n, p.view) <= 0. {
        return Ok(rgb);
    }
    for beam in beams {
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
                    "invalid_light: point emitter intersects numerical shading origin tolerance"
                        .into(),
                );
            }
            (d.map(|v| v / dist), dist)
        } else {
            (dir, 4e9)
        };
        stats.shadow_rays += 1;
        if geometry.index.blocked_except(
            &Ray {
                origin: p.origin,
                direction: shadow_dir,
                t_min: 0.,
                t_max: shadow_limit,
            },
            work,
            Some(p.triangle),
        )? {
            stats.blocked_rays += 1;
            continue;
        }
        let f = pbr::sample(p.material, p.n, dir, p.view)?;
        for j in 0..3 {
            rgb[j] += (f.diffuse[j] + f.specular[j]) * incident[j] * nl;
        }
    }
    if rgb
        .iter()
        .any(|v| !v.is_finite() || *v < 0. || *v > f32::MAX as f64)
    {
        return Err("native scene-linear radiance overflow".into());
    }
    Ok(rgb)
}

pub fn render(scene: &Scene, w: usize, h: usize, opts: &Options) -> Result<Output, String> {
    super::scene::validate(scene)?;
    let limit = crate::resource_limits::current();
    let pixels = w
        .checked_mul(h)
        .ok_or("limit_exceeded: scene beauty pixel count")?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || pixels as u64 > limit.max_pixels {
        return Err(
            "limit_exceeded: native scene beauty target 1..4096 and session max_pixels".into(),
        );
    }
    if !matches!(opts.pixel_grid, 1 | 2 | 4)
        || opts
            .ambient_irradiance
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
    {
        return Err("invalid_scene_beauty: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let beams = shadow_catcher::beams(&scene.lights, &opts.suns, None)?;
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64;
    let planned = (pixels as u64)
        .checked_mul(samples)
        .and_then(|n| n.checked_mul(1 + beams.len() as u64))
        .ok_or("limit_exceeded: native scene beauty planned rays")?;
    if planned > MAX_RAYS.min(limit.max_samples) {
        return Err("limit_exceeded: native scene beauty planned camera/light rays exceed 48000000 or session max_samples".into());
    }
    let geometry = Geometry::compile(scene)?;
    crate::resource_limits::reserve(pixels * 16)?;
    let mut d = Vec::new();
    d.try_reserve_exact(pixels * 4)
        .map_err(|e| format!("native scene beauty allocation: {e}"))?;
    d.resize(pixels * 4, 0.);
    let mut stats = Stats::default();
    let mut work = MAX_TRAVERSAL;
    if let Some(geometry) = geometry {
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
                            // Camera-v2 local direction z=1: t is camera-axis depth.
                            let ray = Ray {
                                origin: camera.origin,
                                direction: dir,
                                t_min: camera.near,
                                t_max: 4e9,
                            };
                            stats.primary_rays += 1;
                            if let Some(hit) = geometry.closest(&ray, &mut work)? {
                                let p = geometry.surface(&hit, &ray)?;
                                let lin = shade(
                                    &p,
                                    &geometry,
                                    &beams,
                                    opts.ambient_irradiance,
                                    &mut stats,
                                    &mut work,
                                )?;
                                for j in 0..3 {
                                    sum[j] += lin[j];
                                }
                                alpha += 1;
                            }
                        }
                    }
                    let i = (y * w + x) * 4;
                    for j in 0..3 {
                        d[i + j] = (sum[j] / samples as f64) as f32;
                    }
                    d[i + 3] = alpha as f32 / samples as f32;
                    stats.covered_subsamples += alpha;
                    if alpha > 0 {
                        stats.covered_pixels += 1;
                    }
                }
            }
        }
    }
    stats.traversal_work = MAX_TRAVERSAL - work;
    Ok(Output {
        width: w,
        height: h,
        associated_rgba: d,
        stats,
    })
}
