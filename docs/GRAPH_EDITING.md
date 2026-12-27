# Graph editing and motion

For tracking a subject, correcting occlusions, refining cutout edges and attaching graphics to a solved path, see [Tracking and rotoscoping](ROTO_SOLVE.md).

## Make an editable shot

[graph-edit.mjs](../examples/graph-edit.mjs) generates a 126-frame composition at 30 fps. The first command prints the batch without running a renderer. The others need a freshly built CLI and FFmpeg. Use a new output directory for each edit.

```sh
node examples/graph-edit.mjs --json
cargo build --profile gate --locked -p kimo-cli
node examples/graph-edit.mjs target/dials
node examples/graph-edit.mjs target/cut first.mp4 second.mp4
node examples/graph-edit.mjs target/pan first.mp4 second.mp4 --whip
```

Without videos, the example generates two animated dials. With videos, it uses the first 2.4 seconds of each source and overlaps them by 18 frames. Supply clips at least that long. The outgoing and incoming audio gains follow equal-power curves evaluated at each audio sample. The video transition alone never changes audio gain. The output directory contains the batch, the editable project and the MP4.

[motion-kit.mjs](../examples/motion-kit.mjs) exports plain JavaScript builders. Import them in your own scripts, or send the resulting JSON directly to Kimo. The helpers need no npm packages.

```js
import { inkCut } from './examples/motion-kit.mjs'

const operation = {
  tool: 'add_transition',
  args: {
    clip_id: incomingId, kind: 'vfx_graph', duration: 0.6,
    ease: 'in_out_cubic', graph: inkCut({ height: 1080, seed: 92 })
  }
}
```

## How a graph cut works

Use `add_transition` with `kind: "vfx_graph"`. Omitting the graph gives a dissolve. Kimo uses the same automatic overlap rules as a regular transition. Check the returned `same_track` field for handle warnings. On a manual A/B layout set `auto_ab: false`.

- `__from__` is the visible canvas immediately before drawing the incoming clip. It includes all layers underneath the clip.
- `__to__` is the canvas after drawing the incoming clip, including its opacity, mattes, effects, motion and blend mode. On a partially transparent layer this includes the visible underlay.
- The graph replaces that region of the layer stack. Put titles or other elements that must stay unaffected on tracks above the incoming clip.
- Time runs from 0 to 1 with the transition's easing, clamped to that range. Exposure duration stays in seconds. Each shutter sample goes through the easing separately. Decoded inputs stay fixed during that exposure.
- At the end of the window the normal incoming composite takes over. Design custom graphs to match the two endpoints. Splitting during a graph transition preserves the remaining portion of its clock.

A vertical reveal built from a luminance ramp uses this graph.

```json
{
  "nodes": [
    {"id":"ramp","type":"gradient","params":{"angle_deg":90}},
    {"id":"reveal","type":"mix","inputs":{"a":"__from__","b":"__to__","map":"ramp"},
     "params":{"softness":0.05}}
  ],
  "output":"reveal"
}
```

## Synchronized editing

`extract_frames` removes half-open ranges in original timeline coordinates. At 24 fps, the example below removes frames 48–83 and 120–131, or two seconds total. Duplicate and overlapping intervals merge before any clips move. Supply track IDs to limit the edit. Omitting them selects every unlocked track. Explicitly including a locked track rejects the edit.

```json
{"ranges":[[48,72],[60,84],[120,132]],"move_markers":true}
```

By default markers move only when the whole track stack is selected. A point marker inside a removed interval disappears. A region crossing the interval shortens. The command returns the merged ranges and the number of timeline frames removed. One undo restores the edit.

When a cut divides both a graph and its driving layer, Kimo reconnects the right-hand graph to the matching right-hand layer. Select related layers together. Review external references, project-wide animation and camera timing separately after a ripple.

For two clips that overlap at their edges, give the outgoing clip a `fade_out` and the incoming clip a `fade_in` of the same length in seconds. Use `fade_curve` on both `set_audio` calls. Linear is the default. Equal power (`equal_power`) keeps the sum of squared gains constant throughout a matched overlap. Correlated signals can get louder in the middle, so use linear for aligned copies of the same recording. Smooth (`smooth`) gives a cubic curve with zero endpoint slopes. The setting affects both fades on a clip and multiplies the volume and ducking envelopes.

## Multiple live pictures and color correction

Use `input` nodes with `add_vfx_graph` or `vfx_preview`. The graph stays reusable because `clip_inputs` maps each input node ID to a timeline clip outside the graph. Supply a single node to as many downstream branches as needed. Input clips are rendered at the current timeline time, independently of graph retiming. They give transparent black outside their active span. Transition graphs have their own two canvas inputs.

```js
import { compositePlates, secondary, extractFrames } from './examples/motion-kit.mjs'

const composite = compositePlates('clip12', 'clip9', 'clip7', {
  selection: { hue: 116, width: 24, feather: 8, blur: 0.75 },
  correction: { exposure: -0.35, gain_rgb: [1.03, 1, 0.97] }
})

const isolate = secondary('clip24',
  { hue: 354, width: 16, feather: 9, sat_min: 0.22, grow: -1, blur: 1.2 },
  { exposure: 0.25, saturation: 0.82, contrast: 1.06 })

const tighten = extractFrames([[48, 72], [60, 84], [120, 132]])
```

The composition helper uses a separate host layer. It hides the bound source pictures from the main stack with `hide_inputs: true`. This setting hides those layers for their full duration. It does not mute audio. Set the host span accordingly. Ordinary input bindings leave their sources visible. Use a single graph when combining corrections on the same host, since `add_vfx_graph` updates the existing graph by default.

The `qualifier` node measures hue and saturation in nonnegative linear working RGB, with hue in degrees and circular wrap at red. Luminance uses the project's working gamut. Omitting hue selects the full circle. Hue width is a half-angle. `feather`, `sat_soft` and `luma_soft` control falloff outside the selection. `grow` expands positive or contracts negative values in pixels, with fractional interpolation. `blur` is Gaussian sigma in pixels. Inversion follows refinement.

- `output: "mask"` produces opaque grayscale for the mask of a grade or the map of a dissolve.
- `output: "cutout"` multiplies the original alpha by the selection.
- `output: "preview"` shows unselected regions against gray.

The `grade` node accepts a source and an optional grayscale mask. It applies exposure in stops, scalar gain and offset, RGB arrays `lift`, `gain_rgb` and `gamma`, contrast about a linear pivot (default 0.18), then hue rotation and saturation with luminance preservation. Gamma uses a signed power so negative working values survive. The mask and `mix` scale the correction in linear light without changing source coverage. Inspect the result through the intended output transform, since values can exceed SDR white.

## Additional reusable graph nodes

The same nodes work in `add_vfx_graph`, `vfx_preview` and transition graphs. Use current render quality for linear-light filtering of sRGB imagery. Managed scene-linear values stay in working space. Numerical controls accept ordinary keyframe properties.

| Node | Inputs | Behavior |
| --- | --- | --- |
| `mix` | a, b, optional map | Dissolve by coverage-weighted light. Progress defaults to graph time clamped to 0–1. A map reveals low values first. Choose luma, alpha, red, green or blue with `channel`. Use `invert: 1` to reverse the map. Zero softness gives a hard edge. |
| `field` | none | Seeded clouds, ridges, two-channel vector noise or curl derived from analytic noise gradients. `phase` is in turns and defaults to graph time. Scale is in cells per shorter side. Add warp, roughness and up to eight octaves. High frequencies fade out near the pixel limit. |
| `displace` | source, map | Vector mode decodes red and green around neutral 0.5. Height mode uses luma slopes. UV mode maps RG from 0–1 to source pixel centres. Map alpha and mix attenuate the offset. Dispersion offsets red and blue in opposite directions. Default edge mode is mirror. |
| `affine` | source | Signed scale_x and scale_y, horizontal skew in degrees, then clockwise rotation around normalized pivot_x and pivot_y. Translate with x and y in pixels. Optional SVG path. Default edge mode is transparent. |
| `repeater` | source | Affine copies in draw order. Count 0–256 supports a fractional last copy. Each step adds step_x, step_y and step_rotation, multiplies by step_scale and fades by decay. Use delay for staggered transform and opacity curves. The source is evaluated once. |
| `bloom` | source | Diffuse highlights in linear light using a soft threshold and 1–10 levels. Scatter controls broad versus local diffusion. Tint is three linear gains. Use `output: "glow"` to isolate the light, or leave the default composite. |

All three spatial nodes support transparent, clamp, repeat and mirror edges. Transparent affine reduction integrates a rectangular source footprint. For skew and rotation this approximates the true footprint. Tiled edges and displacement use bilinear filtering. Large repeat counts on full-frame images and high exposure sample counts multiply rendering cost.

## Smooth motion between existing keys

`smooth_keyframes` computes editable Bézier handles for an entire clip
property or numeric effect parameter. It keeps authored times and values
and prevents overshoot between consecutive keys. To smooth a camera-like
move on the x axis, use the following arguments with your clip ID.

```json
{"clip_id":"clip3","property":"x","tension":0.2,"endpoints":"rest"}
```

Set `effect_id` when targeting an effect. Default tension is zero, which
uses the weighted harmonic mean of adjacent slopes. A tension of one brings
motion to rest at every key. The default endpoints are at rest. Use
`"endpoints":"linear"` to start and finish at the adjacent segment velocities
before applying tension. Holds stay holds. At plateaus and direction changes
the curve flattens. Live links and expressions must be removed first.

Inspect the result with `key_graph` and revise individual tangents with
`set_key_velocity`. To change several properties together, use `batch`.
For jitter reduction that changes the sampled values, use `smooth_curve`.

## Animate along a path

This example places twelve copies of an existing `mark` layer on a closed curve. SVG coordinates are pixel offsets from the pivot. Progress measures distance along the flattened path. Set `auto_orient` to align the positive x axis with the tangent. Add `normal_offset` to move perpendicular to the curve.

```json
{
  "id":"orbit", "type":"repeater", "inputs":{"source":"mark"},
  "params":{
    "count":12, "step_progress":0.08333333333333333, "auto_orient":1, "wrap":1,
    "path":"M -240 0 C -240 -200 240 -200 240 0 C 240 200 -240 200 -240 0 Z",
    "progress":{"base":0,"keys":[{"t":0,"v":0},{"t":3,"v":1}]}
  }
}
```

## Retime animation independently

For clip graphs, the default clock is clip-local seconds. Pass `graph_time` to `add_vfx_graph` or `vfx_preview` to map clip seconds to animation time. A number freezes the graph. The curve below plays backwards for one second, holds for half a second, then plays forward at double speed. The mix envelope, footage, linked mask and audio keep their own timing.

```json
{
  "graph_time":{"base":1,"keys":[
    {"t":0,"v":1},{"t":1,"v":0,"ease":"hold"},
    {"t":1.5,"v":0},{"t":2,"v":1}
  ]}
}
```

Reapplying a graph replaces its settings, so include the clock when updating or previewing a custom time map. Graph time drives animation parameters and generators. Effects that independently use the timeline frame seed can still vary on a held graph.

## Execution

Kimo retains up to 16 parsed, validated graph plans, each with at most 256 KiB of input JSON. Larger graphs run without caching. Entries contain instructions and live edge counts. Pixels stay local to a render. Cache keys distinguish ordinary graphs from transition graphs and include the complete JSON. Editing a parameter therefore takes effect on the next render.
