# Native held-plate CG-only temporal exposure (plan.3)

Ordinary recorded footage has already integrated its sensor exposure. Kimo
cannot infer subframe plate radiance, occlusion or camera motion from that
single picture. Plan.3 holds each exact recorded picture while evaluating
**caller-authored** CG camera and geometry poses at bounded logical sample
positions. It averages the *joint* native CG and receiver-shadow composites
in working scene-linear space. This is CG-only temporal exposure, not a
claim of physical source-shutter reconstruction or measured subframe camera
tracking. The original source and project are not modified.

Use existing `export_native_shot_plate`, then `render_native_shot_composite_return`
with reviewed `plate-map.json`, `plate.mov`, and a separate `scene-plan.json`.
The Plan.3 first tier requires opaque scalar materials, existing explicit
centered square-pixel undistorted pinhole registration, tagged limited-range
BT.709 YUV444 8/10 native plate, and **exact CFR original-source picture
intervals within the reviewed turnover span**, at the same rational rate as
the native turnover movie. The reviewed original source PTS and exclusive
interval end of every selected native picture, including handles, must match
`source_ordinal / rate` and `(source_ordinal+1)/rate` exactly. This check does
not assert CFR for omitted pictures elsewhere in the original file. VFR
and differently rated intervals remain supported by the existing Plan.1/2
facilities where admitted; do not relabel their ordinals as time. Conform
such intervals explicitly before using Plan.3. External PBR textures,
optical distortion, translucent geometry, aperture, inferred interpolation,
additional temporal filters and cross-frame exposure are outside this first
profile. Plan.1/2 keep their exact old behavior and reject Plan.3-only fields.

## Plan shape

Start with the existing scalar plan.1 and change `schema` to
`kimo.native-shot-composite-plan.3`. Add these exact fields:

```json
{
  "plate_temporal_policy": "held_observed_picture",
  "exposure": {"cells": 4, "open_cells": 0, "length_cells": 3, "curve": "triangle"}
}
```

The exact ordered sample cells are `open_cells + j`, for `j=0` through
`length_cells-1`. `cells` is 2–8 and the exposure contains 2–8 consecutive
cells wholly inside one native presentation cell. A `box` curve gives equal
integer weights. A `triangle` curve uses `min(2*j+1, 2*n-(2*j+1))`, normalized
by their sum. The above example has phase positions 1/8, 3/8, 5/8 within each
picture interval, with weights 1/5, 3/5, 1/5. These are exact logical sample
positions, not the recorded camera shutter-opening metadata.

Each existing `frames` row still supplies exact `plate_frame`,
`source_ordinal`, `decoded_sha256`, `camera` and optional `node_worlds`. Add
exactly one `samples` row per exposure cell:

```json
{
  "samples": [
    {"cell": 0,
     "camera": {"eye": [0,0,0], "pan": 0, "tilt": 0, "roll": 0,
                "sensor_height": 1, "focal_length": 1, "near": 0.1},
     "node_worlds": null},
    {"cell": 1,
     "camera": {"eye": [0.01,0,0], "pan": 0, "tilt": 0, "roll": 0,
                "sensor_height": 1, "focal_length": 1, "near": 0.1},
     "node_worlds": null},
    {"cell": 2,
     "camera": {"eye": [0.03,0,0], "pan": 0, "tilt": 0, "roll": 0,
                "sensor_height": 1, "focal_length": 1, "near": 0.1},
     "node_worlds": null}
  ]
}
```

Here `null` explicitly selects immutable scene base worlds. A non-null value
must contain one finite affine matrix for every scene node. Every sample
needs an explicit complete camera and node-world field; no missing value,
inheritance from previous sample, synthesized movement, or interpolation.
The legacy per-row camera/world fields now EXACTLY alias the first evaluated
sample (not a purported center/exposure pose). Base scene camera must match
first row's first sample. All rows and handle poses are mandatory. Different
pose or source hashes, incorrect sample count/cell order, extra fields and
invalid transforms fail instead of partially synthesizing frames.

## Composition and bounds

For each sample, native ray shading determines foreground visibility and
receiver shadows together using the same existing scalar scene renderer. If
P is the held source plate, foreground visibility C, foreground radiance G
and receiver transfer T, the joint opaque result is `C*G + (1-C)*P*T`.
Average these complete results with the exact exposure weights. Separately
averaging C and T first is generally wrong because they are correlated.
Each existing sharp spatial composite is FLOAT32; the temporal accumulator
uses ordered f64 RGB sums of integer-weighted already-associated values,
normalizes once and rounds the final FLOAT32. Thus this integrates actual
existing FLOAT32 spatial samples, not an assertion of a new unrounded
continuous physical shader. Exact untouched channel bits (including -0 and
HDR) are preserved. Alpha remains 1, and no display transform or second alpha
association is applied.

The same decoded original picture is held across all sample cameras and CG
poses. Only one mutable tap frame is used at a time along with one held plate,
f64 RGB sum and per-pixel unchanged-channel mask. Existing immutable optional
geometry/light retention is allowed only under the same guarded world identity
and memory admission rules. Planned spatial/temporal camera and light rays
share one complete output-frame 48M upper limit (or a lower session
sample limit); the existing native 200M
traversal-work allowance is shared and depleted across all taps, not reset at
each sample. The total number of native pose evaluations is capped at 4096.
Existing native byte/span/session/deadline/output caps still apply. Exhaustion
or a single failed sample refuses all staged output. No quality reduction or
frozen-color fallback is selected implicitly.

## Evidence and downstream return

The existing `return-manifest.json` `kimo.native-shot-return.1` format, original
picture/handle ordinal count, record-clock map and EXR stamps are unchanged;
one returned picture per original plate ordinal. Existing strict returned EXR
reader independently verifies all actual output FLOAT32 bits before atomic
no-replace publication. The existing `ingest_native_shot_return` works on
the unchanged native return contract. The plan and receipt accompany results.
The `kimo.native-shot-composite-receipt.3` receipt records held-plate policy,
reviewed plan and original/decoded/linear plate hashes, each logical sample
phase/weight/camera, exact world-argument digest (actual authored matrices in
reviewed plan), per-tap counters and shared traversal totals. Time stamps
specify distinct rational seconds for both zero-origin turnover movie
`plate_index` and original CFR `source_ordinal`; no source VFR timing guesses.
All samples share the same verified native picture hash for their row. No
measured subframe semantics or automatic optical reconstruction is asserted.

## Verification scope

Regression fixtures in `scene_beauty/composite/exposure.rs` use independent
correlated visible/occluded/clear sample math and a strict traversal allowance:
two identical real native taps must exhaust a one-tap work budget and succeed
with the exact combined allowance, matching sharp FLOAT32 bits. The cumulative
planned-ray gate must reject three 1080p grid2/one-light taps although each
individually fits. Tests in `native_shot_composite_return.rs` construct actual
23.976 CFR 444 originals with distinct decoded plate samples, two record
pictures and two handles, native single-tap controls and Plan.3 return.
They compare every output channel bit against separately rendered native
controls using the exact independent integer-weighted accumulator; explicit
foreground/receiver shadow/clear geometry measurements at center, signed/HDR
and temporal-change witnesses, exact logical clocks and native ingest, invalid
pose/legacy schema/VFR/source mutation refusals. These are technical synthetic
fixtures, not stock film or a native performance benchmark.
