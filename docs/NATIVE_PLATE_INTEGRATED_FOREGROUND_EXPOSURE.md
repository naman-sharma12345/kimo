# Native Plan.7: registered foreground visibility, typed PBR, HDR environment, and held CG exposure

The existing render_native_shot_composite_return tool accepts the new explicit kimo.native-shot-composite-plan.7 profile. It combines the reviewed typed opaque PBR texture bundle, scene-linear distant HDR environment probe and registered foreground camera-axis Z/M map in one native joint sample. Plans.1–6 are not reinterpreted. Sharp and held_exposure are the only explicit sampling modes; both require the complete integrated asset profile. Existing return manifest.1, source ordinal clock and strict ingest are unchanged; native-composite-receipt.7 reports both the probe and map contracts.

This is a bounded, caller-authored native shot producer, not automatic depth reconstruction, source light estimation, a physically calibrated camera solve, local reflections, a deep compositor, or path tracing.

## Required reviewed inputs

All existing native plate, source identity, original-rate and explicit limited-range BT.709 8/10-bit YUV444 rules still apply. Use the same exact Plan.2 typed immutable TIFF material bundle and Plan.6 reviewed KIMOPX01 opaque scene-relative linear Rec.709 HDR radiance probe. The declared probe basis/reference white must match the plate, no inferred EXR/HDR primaries, source color or output display transform. Explicit +0 ambient avoids doubling probe fill. The Plan.6 source, gain/yaw, bake, active typed bindings and memory limits apply unchanged.

Additionally provide Plan.5's exact foreground policy and registered row members:

- plate_holdout_policy = foreground_camera_axis_z_binary_v1 and options.pixel_grid = 1.
- Every selected native picture, including handles, has its exact reviewed holdout member, with the existing portable holdout-NNNNNN.exr basename (plate index), bytes, SHA-256, plate_frame, source_ordinal, original source_pts/end interval, source_decoded_sha256, camera.
- One flat full origin-zero square-pixel raw FLOAT32 two-channel Z and M raster exactly matching the plate. M is exact +0 or 1; uncovered Z must be +0, covered finite positive camera-axis Z at most 4e9 in authored scene units. Not Euclidean ray distance, depth inferred from the beauty, alpha, fractional edge coverage, a crop, or a lens remap.
- No hidden pose alias, additional path or missing ordinal; all reviewed asset identities are verified while copying to a private stage and rechecked before publication. Raw foreground bytes retained for portable rerender.

The new schema is opt-in: a Plan.6 environment shot cannot silently include foreground maps, and legacy Plan.5 remains sharp scalar only.

## Fixed camera registration under held exposure

Choose render_sampling = sharp for one existing camera/world pose per native picture. Held_exposure instead uses the exact Plan.3/4/6 selected original CFR intervals at the turnover plate rate, held_observed_picture policy, explicit ordered 2–8 consecutive logical cells with box or triangle integer weights, complete sample camera/world arguments, and the exact first sample alias.

**Every held sample camera must be bit-identical to the per-native row camera and the reviewed foreground map camera.** All eye/pan/tilt/roll/sensor/focal/near bits are checked, including signed-zero identity. Only authored CG world transforms may vary inside a held native picture. Each new native ordinal can use a different registered camera because it has its own separately reviewed foreground map. A changed camera inside the temporal grid would invalidate the same raw Z/M projection; it is rejected, not reprojected or inferred. No physical subframe capture or foreground motion is reconstructed.

## One joint visibility/lighting sample

At each exact spatial sample (grid1) the existing nearest CG and virtual receiver candidates are evaluated. Covered foreground camera-axis Z is converted to the corresponding unnormalized world ray parameter. If the foreground is nearer than or exactly tied with both native candidates, retain the corresponding original opaque source sample bits and bypass CG shading, probe and receiver-shadow transfer. The primary query's original work still counts. The real foreground map cannot cast a ray, shadow or extra occlusion elsewhere.

Otherwise use the exact existing Plan.6 nearest CG/receiver/clear branch with the one reviewed environment: direct beam visibility plus typed sampled native material and indirect split-sum radiance only on visible CG; existing unoccluded cosine probe irradiance once in the receiver's total and visible direct-light transfer ratio. A nearer virtual CG or receiver legitimately supersedes a farther covered foreground; winning foreground is not attenuated or painted. This is primary visibility only, not a new alpha association, local reflection, environmental shadow, or inferred plate lighting.

Held outputs integrate the combined per-tap selected opaque scene-linear color, using the existing ordered f64 integer-weight accumulator and bit-identical original-channel mask. If an input channel remains the same source value across every tap it is preserved exactly, including signed zero and extended HDR source values. Do not independently average beauty, receiver shadow and foreground coverage and combine them afterwards.

## Bounded ownership and evidence

One typed texture set and one prepared probe remain immutable throughout the Sequence. One foreground raster is decoded and borrowed per native ordinal, not copied per tap or retained for other pictures. Existing shared per-output camera/light ray preflight and actual BVH traversal ledger across all taps apply. Foreground primary comparison and distant probe lookup create no additional rays. Foreground path stays serial even with optional band parallelism enabled.

For P pixels and I actual immutable mip+probe bytes, native registered foreground map payload is 16P. Intrinsic mandatory sharp workspace is I+32P and held workspace I+73P (16P map, 16P input, 16P one tap, 24P f64 RGB sum, 1P unchanged mask). Direct callers also account any actual spare map-vector capacity. Optional geometry/light retention can be released under pressure, not required maps/probe/mips. New integrated source/map/texture copies admit the 2MiB+64KiB overlapping copy/digest estimate before copying; map pre/post hash and bounded-header preparse estimates include the concurrently possible raw movie queue, separate from strict actual registered EXR block/decompression reserve. Immediately before raw-to-linear/frame-hash encoding, EXR writing, and strict returned beauty readback, the integrated profile evicts optional caches and checks the additional current-live session reserve including possible concurrent raw queue growth and conservative header estimate. These are disjoint phases, not cumulative scratch. Unlike legacy eviction-only behavior, Plan7 conservatively reserves the existing writer estimate (maximum of writer/readback headroom), including it in native predecode admission. Writer/header margins are conservative estimates rather than exact allocator measurements; the strict EXR block workspace remains exact. No extra per-tap map memory or quality fallback. Drop the map before output EXR write/readback. Existing storage limits and atomic stage cleanup remain.

Receipt.7 records actual successfully decoded foreground map count, per-picture reviewed member, exact held camera/map identity and tap grid/stats, mandatory combined workspace, once-prepared probe/texture evidence, source and exact return lineage. Strict native EXR readback must match all output F32 bits before a new directory can publish. Baked return manifest.1 retains every native source ordinal/handle and exact record map, ready for existing ingest. No original media, project, undo or existing output is modified. Existing Plan.1–6 receipts and sampling behavior remain their original profiles.
