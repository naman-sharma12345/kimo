# EffectCraft host contract for film finishing

The EffectCraft-derived code in `crates/kimo-ec` retains its upstream MIT OR
Apache-2.0 terms, copyright notices and original revision. The host adapter and
the following fixes are Kimo code. The upstream reference inspected was
[EffectCraft 4d57c38](https://github.com/storytold/effectcraft/tree/4d57c38),
especially `docs/effects.md`, `docs/target-app-parity.md` and `docs/gaps.md`.
Its catalog includes 32-bit effects, but its own readiness/fidelity discussion
does not establish a complete studio workflow or measured Adobe equivalence.
No branding or proprietary Adobe implementation is used.

## What changed
- The clip host is scoped to a synchronous borrowed renderer call. Nested
  accesses restore the outer scope even on unwind. Host services return no
  data when called from a different worker thread.
- Temporal prefix reads resolve the precise effect instance, including
  repeated instances with identical names and parameters. They run the real
  preceding stack with per-effect mask and driven-input handling at the
  sampled composition time, without double-applying the later grade stack.
  Clip-level masks continue to follow the stack, as in Kimo's main renderer.
- Nested temporal reads have a bounded host depth of eight, use clip-local
  time, and observe the render cancellation token. Real prefix render errors and
  exceeded recursion limits fail the render rather than quietly losing samples.
- Host parameter queries map evaluated keyframes and expressions into the
  same EffectCraft parameter IDs and units used for the current frame.
  Timewarp integrates animated speed through the upstream midpoint algorithm;
  its static-speed fast path remains available. Other bridged simulations
  that call the same host methods can obtain their changing parameters.
- In a managed project the bridge passes the actual linear working gamut and
  float-depth policy. Levels (Individual Controls) no longer treats its
  default 32-bit unclipped mode as display-depth data. Explicit clipping
  remains available. Legacy/unmanaged clipping is unchanged.
- Color Profile Converter recognizes Rec.709, Rec.2020, P3-D65, ACES AP1
  and AP0 working gamuts. It will not guess sRGB for an unsupported camera
  gamut; use explicit native `color_managed` conversion for ARRI WG3 and
  Sony camera gamuts. The converter transforms pixels, not the project's
  declared gamut metadata, and does not take another domain wrapper.

## Verification and limits

Run `cargo test --locked -p kimo-core --test ec_temporal_host --test ec_working_domain`
and, for scoped unwind behavior,
`cargo test --locked -p kimo-core --lib ec_bridge::tests::scoped_host_restores_on_nested_panic`.
These fixtures check procedural frames, a nested animation and signed HDR
against independent expected values; they are not Adobe or DNEG comparisons.

Compressed-media temporal requests now resolve the actual requested instant on
the project-rate conform grid (not a guessed native frame number). A prepared
canonical window or still is reused only when it covers the required source
frames, including retime interpolation and flow neighbours. Otherwise a sparse
reader decodes the same selected file from the clip's conform origin; a small
bounded recent window amortizes nearby reads. It does not read all the pictures
between distant taps into RAM. Output seeks do not truncate a VFR hold at an
artificial input EOF. EC's time batch retains original timestamps, not
microsecond-rounded times that can fall onto a preceding picture.

Windowed children of a temporal precomp and native multi-layer/mask drivers
are prepared on the sampled sequence clock. A compound dependency pins each
prepared clip to its actual underlying file, including a validated preview
proxy. It will not silently substitute an original if that pinned source fails. A read past available media, missing
code-frame slot, unsupported particle-history dependency, changed source or refused allocation is an error, not a
repeated edge frame. Individual sparse misses serialize admission per process.
The retained sparse window is at most eight frames or 32 MiB and a quarter of
the decode budget; minimum required frames may be transiently larger if
admitted. Batch image retrieval has a separate working-set admission check.

Run `cargo test --locked -p kimo-core --test ec_temporal_media` for the H.264
VFR/long-GOP tests and independent uninterrupted FFmpeg conform. Distant
sparse misses may scan from the in-point and time out on very long or slow
sources: this is a correctness path, not a real-time playback guarantee.
No complete GPU/large-studio performance or vendor parity is claimed.

Other host services (auxiliary EXR/depth/ID channels, host audio, actual composition cameras/shutter,
general color-domain wrappers) remain separate projects; explicit bridged-effect wrappers now fail rather than silently being ignored. A bridged effect
name in the catalog is not evidence that these inputs work.

The vendoring script replaces `crates/kimo-ec/src`; retain and reapply Kimo's
local engine fixes and tests when updating EffectCraft.

### Layer parameter stages

For a vendored effect with a layer parameter, set its string to the ID of a
clip in the **same composition**. Its numeric `<param>_stage` chooses the
checkout stage. For example:

```json
{"clip_id":"clip9","kind":"blend","strings":{"blend_with_layer":"clip3"},
 "params":{"blend_with_layer_stage":1}}
```

- **-1, or absent**: the effect's own default stage. For example, Blend asks
  for Effects & Masks; Time Difference normally asks for Source.
- **0 Source**: decoded or generated source, after input color management,
  before clip effects, grade graph, clip grade scopes, and masks.
- **1 Masks**: the same source plus the clip mask and active mask layers.
- **2 Effects & Masks**: the timeline effect stack (including per-effect
  masks and driven inputs), clip grade graph and clip grade scopes, then the
  clip masks in Kimo's normal order. Timeline grades are not applied here.

These are three *layer-space* inputs, not three variants of drawing a
clip on an otherwise empty timeline. None includes placement, track mattes,
transition, layer opacity, or the composition backdrop. Signed scene-linear
RGB with fractional alpha is premultiplied once on the Kimo → EffectCraft
boundary. Geometry-generating shape operators are part of the native source.
Sample times use the target clip's own local clock; outside its active span
the layer is transparent. The stage applies to both current and offset-time
requests, including effects that have separate sampling paths for each.
Numeric selectors round to the nearest stage; use hold keys for switches.

Own Source and Masks reads are allowed; own Effects & Masks, recursive
layer wiring, missing named targets, standalone adjustment-layer sources,
and stacks that need the composition backdrop are errors. Precompose when
a dependency actually needs the backdrop. Adjustment-layer effects can use
ordinary named source layers, but cannot retime the backdrop. Unbound
parameters retain the effect's documented fallback. Layer-space buffers are
currently fitted to Kimo's canvas, not cropped to native footage bounds.
A generic VFX graph `effect` node may run an unbound EC effect, but cannot
embed a clip ID in its JSON parameters. Put a bound EC effect on the clip's
timeline effect stack, or connect explicit `clip_inputs` to a graph operator.
This keeps clip dependencies visible to grouping, deletion and frame checkout.
Audio and EXR/3D auxiliary channels are not supplied by this adapter.

Run `cargo test --locked -p kimo-core --test ec_layer_stages` for render-path
checks, including signed HDR, 50% coverage, transforms excluded from the map,
an offset-time animated map, recursive/absent targets and deleting a binding.
