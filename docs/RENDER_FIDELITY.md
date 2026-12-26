# Compositing and motion in Kimo

For programmable cuts between live clips, procedural fields, refraction, SVG path animation, repeaters, bloom and independent graph timing, see [Graph editing and motion](GRAPH_EDITING.md).

## Try it from JavaScript

Build the CLI from the repository root. The example requires Node.js and FFmpeg on PATH and uses no npm packages.

```sh
cargo build --profile gate -p kimo-cli --locked
node examples/iris.mjs target/iris
```

The example writes an editable project, the graph JSON and a three-second MP4 to a new directory. Set `KIMO_BIN` to use an existing CLI build. Change the stop colors, orbit speed or shutter duration in [iris.mjs](../examples/iris.mjs) and pass a new directory to compare versions.

## Project settings

The CLI and MCP start fresh projects with current quality. Loading a project preserves its settings. A project without a quality field uses legacy rendering. In Rust, construct a new composition with `Project::fresh()`. For an existing project use `project_set` with the following arguments.

```json
{"render_quality":"current","auto_motion_blur":180}
```

A 180-degree shutter covers half a frame. Use `set_motion_blur` with `shutter_angle: 0` to disable it for a single clip. For fast rotation or large travel, `samples: 0` on an explicit shutter selects adaptive sampling up to 256 samples. The automatic project shutter uses a cheaper fixed sample count. Motion paths participate in both.

Hold interpolation switches to the incoming value exactly at the next key. This timing correction applies to both quality modes. Tracks are searched by time, so keep keys in ascending order when constructing raw properties in Rust or JSON.

Current quality changes these parts of the render.

- The 2D compositor, depth-sorted layers and graph blends share source-over coverage. A half-opaque source over a half-opaque backdrop has 75% coverage. A blend function affects only the overlap.
- Footage and transitions mix in linear light. The timeline keeps its display-space opacity convention for ordinary text, solid, gradient and shape layers. Managed frames already contain linear working color. They skip sRGB conversion during compositing.
- Shrinking a layer integrates texel area, weighted by alpha and light. This covers all contributing texels at large reductions. Full-quality reductions integrate the projected pixel footprint at its actual angle. Only its overlap with each source texel contributes; missing coverage outside the source stays transparent. The cheaper fast shutter-sample path retains its source-axis box approximation. Magnification uses cubic reconstruction outside shutter sampling.
- The canvas stores premultiplied RGBA. Effects, graph buffers and output files use straight RGBA. Nested compositions convert at the boundary. Rust callers of `render_frame_opts(..., true)` receive a premultiplied canvas.
- Retimed frame mixes and optical flow weight colors by coverage, including the fallback where forward and backward flow disagree.

## Timeline transitions and preset motion

With current quality, `whip_left`, `whip_right`, `spin`, `zoom` and `zoom_blur` move both pictures through the cut. Try 0.35 seconds for a whip and 0.6 seconds for a spin. Use `intensity` to reduce travel and blur together. The camera sees the whole composite beneath the cut. Place graphics that should stay still on a track above it.

For a slower reveal, try `page_peel` or `card_wipe` over 0.75 seconds. Set `angle` to change the peel direction and `count` to change the number of cards. A fixed `seed` repeats the same fracture pattern, burn origin or glitch handoff. Legacy projects keep the earlier transition renderer.

`apply_vfx_preset` saves an editable graph for the atmospheric, tape, dream and glitch looks. Its clock starts at the requested clip-local `start_time`. Saved graphs keep their original nodes. To use a new look on an existing shot, remove the old effect and apply the preset again. For direct control, connect a graph node of type `atmosphere` to a `source` input. Set `kind` to `embers`, `snow`, `sparkle`, `aurora`, `sun`, `chrome`, `haze` or `tape`. Animate `amount` from 0 to 1. Use `graph_time` for speed ramps or a freeze.

The `vertigo` preset uses a depth clip to hold a focal plane during a dolly. The `echo` preset uses the whole clip and sets `set_echo` to `trail` mode. This mode normalizes the available exposures by their decay weights so the first frames stay bright and opaque footage shows the trail.

## VFX graph

Use `vfx_graph_describe` for the catalog. Pass the graph object to `add_vfx_graph` for a windowed effect. For a constant mix from the first frame, pass `fade: 0` as in the example. This also supports hard cuts within a time window.

```json
{
  "nodes": [
    {"id":"paint","type":"gradient","params":{
      "kind":"radial","space":"linear","radius":0.3,
      "stops":[[0,[1,0.75,0.3,1]],[1,[1,0.15,0,0]]]
    }},
    {"id":"move","type":"transform","inputs":{"source":"paint"},"params":{
      "x":{"base":0,"keys":[{"t":0,"v":-200},{"t":1,"v":200}]}
    }},
    {"id":"picture","type":"blend","inputs":{"a":"__frame__","b":"move"},"params":{"mode":"screen"}},
    {"id":"out","type":"exposure","inputs":{"source":"picture"},"params":{"duration":0.02,"samples":8,"curve":"triangle"}}
  ],
  "output":"out"
}
```

- **Gradient** accepts 2–64 RGB or RGBA stops. Positions and individual channels accept numbers or keyframed properties. Choose linear, radial or conic geometry. Radius is a fraction of the shorter side. Conic angle starts at the positive x-axis and increases clockwise. Interpolation spaces are native, linear and Oklab. Oklab is available for unmanaged sRGB projects.
- **Transform** uses pixel offsets x and y, positive scale and clockwise rotation in degrees around the frame center. A branch may feed several consumers. The interpreter releases its frame after the last use and skips disconnected nodes.
- **Blend** puts b over a. In current projects the default space is linear. Choose native to blend in stored values. **Mask apply** accepts alpha, luma, red, green, blue or auto. Explicit luma treats opaque black as zero. Auto treats a wholly black mask as an alpha matte.
- **Exposure** must be the output. Duration is in seconds, independent of project FPS. For shutter angle A at rate F, use A / (360 × F). Phase is the opening offset in multiples of the duration and defaults to −0.5. The graph evaluates 2–64 subframes with box, triangle, gaussian or custom shutter weights. Source footage and external mask clips stay at the requested frame. Use timeline retiming for interpolation between decoded frames. Cost grows with the sample count.
- **Preview** takes clip-local seconds. It renders an isolated clip with the candidate graph at full strength, in place of its first existing graph. It omits the committed mix ramp and other timeline layers.

### Holdouts and stencil coverage

Use the **alpha_composite** graph node when you want to choose which silhouette survives, not merely change the color in the overlap. For example, cut the connected matte out of the picture and retain the original picture's edge color:

```json
{"id":"holdout","type":"alpha_composite","inputs":{"source":"__mask_clip__","backdrop":"__frame__"},"params":{"op":"destination_out"}}
```

The mask's **alpha** controls the hole. An opaque grayscale mask must be converted to alpha first. Swap to `destination_in` to keep the backdrop only inside the source; use `source_atop` to paint the source onto the backdrop without changing the backdrop's coverage. `xor` keeps only the two non-overlapping regions. The node supports all twelve classic Porter–Duff operators, using fractional independent coverage (not geometric/deep samples). Optional `source_opacity` scales source coverage **before** the operation; it is not a dissolve with the finished result. Colors are straight on input/output; linear-light mixing is the default, and `space:"native"` requests stored-value mixing.

## Delivery

`export_alpha` writes straight alpha; existing calls remain picture-only. Pass `audio: true` for an embedded 48 kHz stereo mix: uncompressed 24-bit PCM in ProRes 4444 MOV or Opus at 192 kb/s in VP9 WebM. Audio is trimmed at the selected picture-frame sample boundaries. An explicitly requested empty mix becomes a stereo silence track. The mix uses the existing timeline mixer and its memory limits; audible material uses temporary float PCM scratch beside the output. Movie outputs publish only after encoding succeeds; PNG sequences cannot embed audio and retain their existing per-file semantics. For 16-bit PNG sequences use an output pattern such as `frames/shot_%05d.png` and format `png16`. Create the directory first. The existing `png` option writes 8-bit RGBA. ProRes 4444 receives 16-bit RGBA from Kimo before FFmpeg converts to 10-bit YUVA. A managed project must target sRGB output (gamut 0, transfer 1) for alpha delivery.

## Verification

```sh
cargo test --profile gate --locked -p kimo-core --test engine_fidelity --test quality_v10 --test golden_frames
```

The fidelity tests use known values for coverage, hidden color, 16:1 reduction and shutter integration. They also decode actual PNG16 and ProRes output with FFmpeg. Reference frames are checked separately for compatibility.

For a simple delivery check, blend 50% blue over 50% red with the graph's normal mode, export a transparent PNG16 frame and sample the result. The current renderer gives straight sRGB values near `[0.6125, 0, 0.8360, 0.75]`. Blue contributes two thirds of the visible light. Legacy gives `[0.5, 0, 0.5, 1]`, which loses the transparency entirely.
