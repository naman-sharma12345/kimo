# Reviewed staggered-camera dailies assembly

Older multicam construction trims every camera to the common overlap and
selects one fixed sound angle. It is unsuitable for reels whose cameras
start/stop at different times, or where separately aligned production
microphones must remain independent across picture edits.

Review an explicit set of native source anchors. For example:

```json
{
  "record_in_frame": 1,
  "record_out_frame": 19,
  "cameras": [
    {"role":"wide","asset_id":"asset1","record_in_frame":0,"record_out_frame":9,"source_in_frame":2},
    {"role":"side","asset_id":"asset2","record_in_frame":6,"record_out_frame":15,"source_in_frame":5},
    {"role":"reverse","asset_id":"asset3","record_in_frame":13,"record_out_frame":21,"source_in_frame":7}
  ],
  "sound": [
    {"role":"boom","asset_id":"asset4","source_in_sample":321},
    {"role":"radio","asset_id":"asset5","source_in_sample":777}
  ],
  "picture_segments": [
    {"angle":0,"record_in_frame":1,"record_out_frame":7},
    {"angle":1,"record_in_frame":7,"record_out_frame":14},
    {"angle":2,"record_in_frame":14,"record_out_frame":19}
  ]
}
```

Pin each original first. Call `plan_native_multicam_assembly` with the
request, review the full picture list, availability and exact independent
sound ranges, then call `apply_native_multicam_assembly` with the same
request and returned `expected_plan_sha256`.

Every camera is a true matching-rate native CFR source. A camera's
declared half-open availability interval can overlap but need not fully
cover the assembled group; two takes from a restarted camera can be
distinct named roles. The first source frame maps to the first declared
available record frame, and every selected segment lies wholly inside its
camera's available window. The authored switch list must be contiguous,
cover the whole group and name a valid camera take.

Each continuous fixed sound strip is a separate original mono/stereo
**native 48,000 Hz** PCM recorder (including compatible BWF). For the
group record boundary at integer picture frame (f), place sound at
the nearest native sample (R(f)=\operatorname{round}(48000f\,d/n)),
where (n/d) is the exact picture clock. Both absolute endpoints are
rounded independently, not the duration or successive cuts. At
30000/1001, the example uses samples **1602 through 30430 exclusive**.
The declared source-in sample addresses the first of those native
record samples; each sound strip consumes exactly 28,828 samples.
The fixed audio is ordinary stereo program routing, not a new surround
bus or a claim that mono-to-stereo conversion is unity amplitude.
96 kHz, lossy PCM alternatives, source time retiming and automatic
recorder-drift correction are not part of this profile; conform separately.

The reviewed source anchors are explicit artist/calibration inputs.
Existing LTC tools can be used to measure or correct recorder clocks,
but this assembly neither infers camera exposure phase nor claims
physical genlock or automatic lip sync.

All used original extents (including available but not currently selected
camera handles) are checked from bounded private SHA-256-matched source
snapshots. Decoder/demux errors, insufficient handles, incomplete or
invalid angle selections, stale plans and originals, collisions, active
solo, hooks and existing surround routing are refused. The output
adds one managed track with stable recipe, picture and fixed sound clip
IDs; no existing tracks are moved or consumed. A successful assembly
has one undo step.

Use the reviewed `plan_multicam_picture_range` and
`apply_multicam_picture_range` for subsequent picture-only angle
replacements. Any future selection must remain inside its camera's
availability, and every continuous recorder clip and unaffected original
track remains byte-identical. Legacy point-switch regeneration refuses
this profile; flatten explicitly for arbitrary manual edits. The reviewed
editorial project merge also preserves the complete fixed recorder
inventory when merging a changed picture recipe across branches.

This profile is persisted with schema 25, preventing an older single-bed
reader from silently regenerating away the independent recorder strips.
Legacy multicam recipes remain unchanged. The focused
`native_multicam_assembly` regression compares a three-take staggered
native NTSC master with an independently constructed direct picture
cut plus every authored PCM sample; it exercises locked/stale source
refusals, schema downgrade, re-angle, one undo, reload and saved project
merge.
