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

A timeline media decode window is still determined by the current render
range, not the complete temporal-effect dependency set. Long-shot retiming
or echo over changing compressed footage can require unprepared source
frames; no exact media-window parity is claimed. A subsequent milestone
must plan/retrieve those source frames under the memory budget, diagnose
unavailable frames explicitly and compare seek/render/export results.
Other host services (auxiliary EXR/depth/ID channels, source vs mask vs
effects layer selectors, host audio, actual composition cameras/shutter,
general color-domain wrappers) remain separate projects; explicit bridged-effect wrappers now fail rather than silently being ignored. A bridged effect
name in the catalog is not evidence that these inputs work.

The vendoring script replaces `crates/kimo-ec/src`; retain and reapply Kimo's
local engine fixes and tests when updating EffectCraft.
