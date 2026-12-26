# Camera-depth atmospheric scattering

`volume_scatter` is a graph node for compositing scene haze and illuminated
air into photographic plates. Unlike an image-space radial blur, it integrates
only over the segment of the camera ray visible **before** the registered depth
surface. It supports homogeneous and height-varying density, optional scalar
density modulation and one bounded local scattering light.

```json
{"id":"atmosphere","type":"volume_scatter",
 "inputs":{"source":"picture","depth":"cameraDepth"},
 "params":{
    "channel":"red","near":"dark","depth_units":"normalized",
    "z_near":0.1,"z_far":30,"fov_y":45,"density":0.075,
    "height_falloff":0.18,"fog_color":[0.05,0.07,0.12],
    "light":{"position":[-1,0.5,8],"color":[1,0.45,0.10],
             "intensity":8,"radius":0.6,"range":3.5,
             "anisotropy":0.25,"samples":16},
    "output":"composite"}}
```

## Units and conventions

Camera origin is `(0,0,0)`. +x is image right, +y is up and +z is away from
the camera. `fov_y` is vertical camera field of view in degrees. The
pixel-center perspective ray is normalized to unit length; its endpoint lies
on the image's camera-axial z plane. Axial z is **not** distance along an
off-axis ray. `z_near/z_far`, local light position, range and radius share an
arbitrary but consistent camera-space distance unit. When the map is
`normalized` (default), its raw channel is clamped to 0–1 and linearly mapped
to z_near…z_far; near:bright reverses this. With `camera_z`, the map stores
literal positive axial distances in camera units, clamped to z_near…z_far;
near:dark is required. It does not infer depth from RGB. Register your data
passes to the picture; upstream color management must not modify the raw
data mapping. Use `channel:alpha` to preserve an alpha-encoded depth pass.
For raw normalized media in an enabled managed project, inspect the
`working_gamut` with `inspect_color_pipeline`, then use
`set_clip_input_color` on the depth/density media clip with that exact
gamut and transfer 0 (linear). Do not apply picture grades or display
transforms to the data. Registration or a hand-painted depth proxy alone
does not establish calibrated distance; distinguish authored proxies,
independent estimation and measured/renderer-generated passes.

Depth channels red, green, blue, luma, alpha are read raw (no sRGB decode).
A nonfinite sample, or RGB at a zero-coverage depth pixel, is missing.
`missing_depth:far|near|skip` determines where the ray ends. Default far.
An optional `density` graph input is a registered raw scalar multiplier
clamped 0–1, selected by `density_channel` (default red); a missing
multiplier is zero, and absent input is one. Its value modulates the entire
camera ray, not a three-dimensional volume.

## Medium and light

At camera height the extinction coefficient is `density` (inverse distance
units), default 0.06. `height_falloff`, also inverse distance units, controls
sigma(y)=density exp(-height_falloff*y). Zero gives a homogeneous medium.
Along a unit ray r with path length d the analytic optical depth is
integral[0,d] sigma(s*r.y) ds. Transmittance T=exp(-optical depth).
The ambient fog RGB is **linear working-space radiance**: an opaque plate
becomes picture*T + fog_color*(1-T), with HDR values retained.

The optional local light is specified in camera space, with color in linear
working-space radiance. Its contribution uses soft inverse-square falloff
`intensity/(distance²+radius²)`, a smooth finite-range envelope, and a
Henyey–Greenstein phase normalized relative to isotropic scattering (`g=0`
is isotropic; positive g forward-scattering, negative backward).
It intersects the camera ray analytically with the light's range sphere,
clips that interval at the visible surface and integrates in 4–32
nonuniform midpoint segments. With projection `p` and
`a = sqrt(perpendicular_distance² + radius²)`, the interval is sampled
uniformly in `asinh((z-p)/a)` and transformed back into ray distance.
This concentrates a fixed sample budget near narrow emitters instead of
missing or overestimating their inverse-square peak. Each segment's
camera-side scattering weight is the exact difference between its
endpoint transmittances, evaluated without subtractive cancellation for
small optical depths. Incoming source-to-sample attenuation uses the
same analytic height profile and the pixel's density multiplier.
Zero-weight segments are skipped; no additional samples are spawned.
`light.samples` is a static integer from 4 to 32; other numeric properties
and the entries of position/color arrays may use explicit keyframes.
Key times must increase strictly; unknown curve fields, expression ops
(nonempty `expr`), invalid authored values, and invalid near/far or
range/radius ordering are rejected before attachment. Interpolated
values are still checked at runtime, including easing overshoots.

## Outputs

* composite (default): preserves the picture's alpha and transforms visible
  colors. Zero density or skip preserves the source exactly. For transparent
  pixels during active fog, hidden RGB is cleared.
* fog: straight RGBA in-scattered-light plate with alpha 1-T, independent of
  picture coverage. Use over a separate opaque footage/background composite.
* transmittance: opaque **raw** grayscale T data, independent of source RGB.

In the current sRGB rendering path color is decoded into linear light and
encoded after the calculation. The depth/density maps and transmittance
output remain raw data. In linear/legacy projects use working-linear picture
and fog values appropriate to the chosen pipeline.

## Scope and limits

Two registered image maps and visible geometry endpoints do not constitute
a full 3D medium or shadow renderer. No hidden occluders, light-path geometry
shadows, multiple scattering, background reconstruction behind transparent
depth surfaces, learned monocular depth or metric depth estimation are
claimed. The distance units and camera model are authored by the caller.
A single local source is integrated in at most 32 samples per intersecting
pixel. Non-finite/unknown/out-of-range parameters fail with descriptive
errors; the graph does not allocate 3D voxel grids. As with other keyframed
nodes, animated parameter values are checked at the actual render time as
well as initial graph validation.

Run the focused Rust suite:

```sh
cargo test --locked -p kimo-core --test vfx_graph_volume_scatter
```

The tests check analytic homogeneous and height-dependent rays, an
independent dense full-ray numeric integral, occlusion and light clipping,
raw data and reversed channels, alpha/HDR behavior, malformed parameters
and graph bindings, missing data, narrow-light integration versus a dense
500,000-sample oracle, explicit curve validation and repeat determinism.

## Real-motion proof recipe: WHITEOUT

The example `whiteout.py` uses genuine **video-only** 1920×1080 moving
camera footage *Spain Metro tunnel* by tiburi (CC0 1.0, historical Pixabay
release reviewed on Wikimedia Commons). The file is not bundled with source;
download the original from
https://commons.wikimedia.org/wiki/File:Spain_Metro_tunnel.webm
(SHA-1 `fbbb09520d2a2dd645371756030ad30b75cb55e6`). Its original has exactly
one VP8 video stream at 30fps, and no audio.

```sh
python examples/volume_scatter/whiteout.py --mcp /path/to/kimo-mcp \
  --stock /path/to/Spain_Metro_tunnel.webm --out /tmp/whiteout \
  --width 960 --height 540 --still 3.8 4.25 --video
```

Python dependencies: NumPy and Pillow. The script authors only data-map
inputs and MCP graph parameters, not the VFX output. A hand-authored tunnel
cross-section and approximate vanishing-point trajectory provide a registered
relative-depth proxy; they are not measured LiDAR or reconstructed geometry.
The graph applies native grading, medium and local light scattering,
keyframed emitter, depth occlusion and lens bloom. It saves the editable .kimo,
native frame(s), an isolated no-medium control and raw transmittance diagnostic.
All final imagery and animation are rendered by Kimo.
