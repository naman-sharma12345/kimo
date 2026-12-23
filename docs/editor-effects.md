# Ten editable effects for KIMO

Each preset adds a separate VFX graph to a clip. You can stack them and use the returned `effect_id` with `remove_effect` or `add_vfx_graph`. The graph is saved in the project and renders without the preset installer.

## Using the Windows pack

1. Play **Ten Effects.mp4** to compare the source and the result. The five moving shots use stills from KIMO's demo frames with a slow camera push. The reel is silent. The labels, two-second cuts, and short fades on the two color examples are part of the demonstration.
2. Run **Open Low Load.cmd** and open **Ten Effects.kimo** to inspect the marked examples. Keep the Shots folder beside the project.
3. To use the pack on your own work, save your project and drag its .kimo file onto **Apply Effect.cmd**. Pick a clip, choose an effect number, and press Enter for defaults or type settings such as `x=0.4 y=0.55 zoom=1.8`.
4. Open the new project next to the original, named for the effect. The installer leaves the original intact and refuses to overwrite an existing copy. Use the new copy as input to stack another effect. Use Current render quality for the same blending and blur as the previews.

The installer uses the graph tools in the bundled editor. The native preset names in the next section require a build containing the updated Rust command. The low-load launcher requests one core, one render worker, below-normal priority, software decoding and a 350 MiB KIMO budget for the preview session. This budget excludes some GUI and helper memory. Watching the MP4 is the lightest option.

## Choosing an effect

The time column gives the start of each example. Position and rectangular dimensions are fractions of the frame, measured from the top left. Radius is a fraction of the short side. The default intensity is 1. Use `start_time` and `end_time` in clip-local seconds to retime the move. Without an end time, a short animation plays once and holds its final state.

| Time | Preset | Use and controls |
| --- | --- | --- |
| 00:00 | `snap_zoom` | Punch in with a brief overshoot and shutter blur. Aim with `x`, `y` and set `zoom` from 1 to 4. The default move lasts 0.62 s. |
| 00:02 | `impact_hit` | Add a short camera kick with roll and damped recoil. Place the start on a hit or beat. The default move lasts 0.55 s. |
| 00:04 | `focus_pull` | Start soft and settle into focus with highlight diffusion and subtle lens breathing. This is a full-frame effect. |
| 00:06 | `detail_loupe` | Magnify a feature inside a bordered circle. Use `x`, `y`, `radius` and `zoom` from 1 to 5. Optional `to_x` and `to_y` animate the center. |
| 00:08 | `privacy_mosaic` | Blur and pixelate a rectangular patch. Set `x`, `y`, `width`, `height`, optional `to_x` and `to_y`, and `block` in 1080p pixels. Placement is manual. Use full intensity and check coverage on every frame before sharing sensitive footage. |
| 00:10 | `selective_color` | Keep a chosen hue in color against monochrome. `hue=0 width=24` selects reds. Width is the half-angle in degrees. |
| 00:12 | `film_print` | Warm the highlights, cool the toe, soften bright edges and add fine moving grain. Adjust intensity for the shot. |
| 00:14 | `product_glint` | Sweep a wide reflection and narrow catchlight over bright surfaces. `angle` tilts the reflection in degrees. |
| 00:16 | `luma_reveal` | Bring highlights in before shadows with a short bloom. Put this on the incoming upper clip over an overlapping outgoing shot. |
| 00:18 | `ink_reveal` | Reveal the upper clip with a textured paper edge. Change `seed` for another pattern. |

For both reveals, start the incoming clip where the reveal should begin. Leave `start_time` at zero. Before a nonzero start the clip is unmodified. Extend the lower shot under the full reveal.

## Native command

With the updated source build, send the following arguments to `apply_vfx_preset`.

```json
{
  "clip_id": "clip9",
  "preset": "detail_loupe",
  "start_time": 0.25,
  "end_time": 2.5,
  "controls": { "x": 0.34, "y": 0.45, "to_x": 0.55, "radius": 0.22, "zoom": 2 }
}
```

The standalone bridge in `crates/kimo-core/examples/editor_effects.rs` shares the same graph builder. Its `--list` option prints the controls. With `--graph`, it reads the same JSON plus clip `duration` in seconds and frame `height` in pixels on stdin and prints arguments for `add_vfx_graph` without touching a project.
