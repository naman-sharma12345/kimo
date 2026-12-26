//! Matching scene-linear native opaque foreground beauty. No display tone map,
//! no hidden texture fallback, and associated color is kept out of straight Frame.
use super::{
    mesh::Mesh,
    pbr::{self, Material},
    scene::Scene,
    scene_texture::{Footprint, TextureSet},
    shadow_catcher::{
        self, bounded_vec, cross, dot, sub, Beam, CameraRays, Sun, MAX_RAYS, MAX_TRAVERSAL, V3,
    },
    spatial::{Hit, Occluders, Ray},
    texture_material::Surface,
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
}
impl Geometry {
    fn compile(scene: &Scene, textures: &TextureSet) -> Result<Option<Self>, String> {
        for node in &scene.nodes {
            textures.validate_surface(&scene.materials[node.material])?;
        }
        let compiled = shadow_catcher::opaque_geometry(scene, !textures.is_empty())?;
        if compiled.draws.is_empty() {
            return Ok(None);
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
        }))
    }
    fn closest(&self, ray: &Ray, work: &mut u64) -> Result<Option<Hit>, String> {
        self.index.closest(ray, work, |id| {
            let t = &self.triangles[id];
            self.surfaces[t.surface].double_sided || dot(t.geometric, ray.direction) < 0.
        })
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
    ambient: V3,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    // Explicit unoccluded Lambertian fill; no environment reflection or GI.
    let mut rgb = std::array::from_fn(|j| {
        ambient[j] * p.material.albedo[j] * (1. - p.material.metallic) * p.ao / std::f64::consts::PI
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
        let f = pbr::sample(&p.material, p.n, dir, p.view)?;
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
    let geometry = Geometry::compile(scene, textures)?;
    let differential = camera.differential();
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
