# Discover camera-depth atmosphere through MCP

The graph node `volume_scatter` creates camera-ray, depth-terminated fog/haze
with an optional local scattering light. It does **not** infer depth from a
shot, reconstruct a scene, or solve hidden-geometry shadows.

An agent can discover its callable tool without treating the node as a
standalone effect:

1. Call `search_tools` with `{"query":"volumetric fog using camera depth","group":"effects"}`.
2. Call `vfx_graph_describe` to read the node's required inputs and parameters.
3. Attach the node with `add_vfx_graph`, or preview 1–6 clip-local frames with
   `vfx_preview` before committing. Do not call
   `add_effect` with `kind:"volume_scatter"`; that name belongs inside a graph.

For an existing picture clip and a separate, synchronized depth media clip,
an explicit graph might be:

```json
{
  "clip_id": "clip1",
  "graph": {
    "nodes": [
      {"id":"cameraDepth","type":"input"},
      {"id":"air","type":"volume_scatter",
       "inputs":{"source":"__frame__","depth":"cameraDepth"},
       "params":{"channel":"red","depth_units":"normalized","near":"dark",
                 "z_near":0.1,"z_far":30,"fov_y":45,"density":0.06,
                 "missing_depth":"skip","fog_color":[0.05,0.07,0.1]}}
    ],
    "output":"air"
  },
  "clip_inputs":{"cameraDepth":"clip2"},
  "hide_inputs":true,
  "fade":0
}
```

Use actual project clip IDs, the correct vertical camera FOV, depth
convention and consistent distance units. The registered depth picture must
match the plate's placement and timing. In an enabled managed color pipeline,
use `inspect_color_pipeline` to read the `working_gamut`, then set the
raw *normalized depth media clip*'s input to that gamut and linear transfer
0 with `set_clip_input_color`, e.g.
`{"clip_id":"clip2","gamut":3,"transfer":0}` **only if the working gamut is 3**.
Do not apply normal picture grading, display LUTs or exposure to the depth
data. This preserves its channel convention through the input transform;
it does not recover metric depth or precision missing from the file.
For this example, missing depth explicitly skips fog rather than extending
a missing ray to the far plane.

Depth may come from a registered measured/renderer-generated pass, a separately
estimated monocular depth map, or a hand-authored proxy. Keep those categories
distinct in project notes. A painted grayscale ramp aligned to a real stock
clip is an **authored proxy** even when the underlying footage is real. Its
image registration and frame synchronization do not make its values measured
distances. Supply camera measurements only when known; treat approximate FOV
and near/far distances as authored assumptions. This lets another agent
understand exactly what the atmosphere result proves and what it does not.

See the node's dedicated `examples/volume_scatter/README.md` for camera units,
channels, light and output semantics.
