# Verified scene-linear native VFR facility turnover and record return

The original-native picture conform is an editing clock, not the clock on
which a VFX facility should number physical camera frames. A reverse/hold/
variable-rate shot may display one native picture many times, skip native
pictures, or visit them out of source order. The reviewed native scene plate
workflow separates these two clocks and preserves all physical source context.

## Native scene-linear plate turnover

First review an original managed silent VFR source in the timeline using
`set_original_vfr_conform`. The admitted native color and aperture modes,
constant rational retime, native keyed timewarp and exact retained split
windows are supported. Then call:

```json
{
  "clip_id":"clip7",
  "output_dir":"/absolute/new-scene-plate",
  "handle_frames_before":2,
  "handle_frames_after":3
}
```

with `export_native_vfr_scene_plate`. A top-level current-quality managed
scene-linear reviewed original is required. This read-only export publishes a
new directory, never overwrites an existing master. It independently verifies
the full original bytes, source native presentation intervals and every native
word hash before decoding the admitted physical source envelope.

* The shot envelope starts at its *smallest sampled native ordinal* and ends
  after its *largest sampled native ordinal*. It includes **every** physical
  frame in between, even if that frame is never displayed by the edit.
  Requested before/after handles count actual unused native neighbor pictures,
  not conformed record frames. Insufficient source handles refuse the operation.
* Picture numbering begins at plate frame 1001 for the lowest sampled source
  ordinal; before-handles are numbered immediately before it. The uniform
  EXR ordinal numbering is **not** a replacement VFR playback clock.
* Every plate is an opaque straight full FLOAT32 RGBA EXR in the original
  native raster and the reviewed working linear gamut (Rec.709 or ACEScg).
  Source-native word decode, chroma reconstruction and scene transfer are the
  already-reviewed original routes; a reviewed HLG signal remains
  scene-relative, with no display OOTF or assumed measured camera brightness.
  The header carries declared working chromaticities and white-luminance
  metadata plus plate frame and rational authoring rate. No grade, optical
  aperture, creative translation/opacity or output/view transform is baked
  into these source-native plates.
* `plate-map.json` binds original SHA and source-native binding digest,
  native layout/color/raster, exclusive source extent, every physical PTS
  interval and native-word SHA, each EXR byte and decoded RGBA F32LE SHA,
  exact reviewed optical/creative recipe and the retained record-frame map.
  Record coordinates carry exact reduced native tick numerator and
  denominator as canonical decimal strings; the record map identifies the
  one physical native interval containing that rational sample. Reversals
  and holds are not approximated or reinterpreted.
* Bounds: 0–1000 requested handles per side, at most 2048 physical EXR
  frames and 20,000 record samples, original-native media input limits,
  session memory/time guards and `max_output_mib` (16–32768; default 4096).
  The actual emitted file total must fit the declared cap.

Save the returned `manifest_sha256` independently. Do not ask the facility to
overwrite the original plate directory.

## Facility return and exact detached record project

The facility returns the same complete numbered native EXR inventory including
handles, with exactly matching native raster and declared **same** working
linear gamut and reference-white metadata. This approved profile requires
entirely opaque straight FLOAT32 RGBA facility beauty. Negative and HDR
working values are retained. It does not interpret deep/auxiliary/HALF,
display-referred or alpha-bearing elements as full opaque beauty.

Create `return-manifest.json` beside the returned files in a separate
facility directory. For example, matching the exported source identities:

```json
{
  "schema":"kimo.native-vfr-facility-return.1",
  "plate_manifest_sha256":"<reviewed plate-map.json SHA256>",
  "source_original_sha256":"<original original_sha256>",
  "source_asset_id":"asset1",
  "source_clip_id":"clip7",
  "facility_shot_id":"shot_010",
  "facility_version":"v002",
  "source_raster":[1920,1080],
  "working_gamut":3,
  "reference_white":100,
  "transfer":"scene_linear",
  "alpha":"straight",
  "sample_type":"FLOAT32",
  "frames":[
    {"plate_frame":999,"source_ordinal":40,
     "file":"frame-000999.exr","bytes":12345678,
     "sha256":"<facility EXR SHA256>"}
  ]
}
```

The example row is only illustrative: include **every** physical frame from
the exact exported ledger, in its original numbering and order. Then call
`ingest_native_vfr_scene_return` with both independently reviewed manifest
digests:

```json
{
  "plate_directory":"/absolute/new-scene-plate",
  "plate_manifest_sha256":"<reviewed original manifest SHA256>",
  "return_directory":"/absolute/facility-v002",
  "return_manifest_sha256":"<reviewed facility manifest SHA256>",
  "output_dir":"/absolute/new-detached-return",
  "review_mode":"aperture_only"
}
```

Choose the return mode explicitly:

* `aperture_only` applies the recorded native optical aperture to place each
  facility picture into the record raster, excluding the original's static
  grade, creative x/y translation and opacity. Use this if the facility has
  applied its own look or if the original review grade should stay separate.
* `review_recipe` additionally replays the recorded admitted native affine
  grade using the same evaluator, then exact integer pixel translation and
  static opacity. These changes are made only to separate record-grid
  working still copies. The original facility EXR bytes remain unchanged:
  the source-native returned beauty is never graded again without an
  explicit choice. No generic fitted/interpolated render is substituted.

The published package retains all original plate EXR/manifest bytes under
`original/`, all facility native EXR/manifest bytes under `facility/`, and
one separate full-SHA pinned straight working-linear `.kimopx` record-raster
still per physical native picture under `media/`. Physical handles remain in
the pool. A detached portable `record.kimo` places these stills as authored
record runs, grouping adjacent samples only when they identify the same
native physical ordinal. Thus the exact original hold, reverse, rate changes
and retained split timing relink to the facility results without re-evaluating
an approximate clip speed curve. No active project, original file, source
plate or facility file is modified.

`return-map.json` records the explicit review choice, source/facility
manifest identities, both native and prepared record sample hashes, exact
native-to-record map and placed still runs. Incompletely returned frames,
forged source identities, bad intervals/ordinal numbering, unexpected
raster/color/alpha, malformed file data, stale bytes or occupied destinations
fail closed. The output directory is published only after local verification.

## Independent proof

```sh
python tools/validation/native_vfr_scene_plate_stock.py \
  --speedboat /path/to/speedboat.webm --mount /path/to/mthood.webm \
  --engine /path/to/candidate/kimo-mcp --legacy-engine /path/to/W34/kimo-mcp \
  --out /new/scene-plate-proof
```

Two licensed silent CC0 stock derivatives (bellergy and Pastelitodepapa)
provide reviewed SDR/HLG source words and irregular PTS. Independent Fraction
record queries, full native source geometry and ASWF OpenEXR SDK sample checks
verify source plates and all physical handles. The SDK independently authors
opaque facility stock results with signed/overunity ordinal-dependent patches.
Each exact detached record choice is rendered and compared against the full
independent source/aperture/creative/timing oracle. The accepted native W34
unturned record output is also compared to prove no regression. This is an
opaque flat beauty facility workflow, not HDR-acquisition, deep/roto return,
display delivery, arbitrary shot effects or universal competing-editor parity.

### Measured native stock turnover

![Actual original full-raster plates and detached facility record frames, with independently authored signed/HDR ordinal-dependent verification patches](assets/native-vfr-scene-turnover-w35.png)

Native checkpoint `9bdbfabf7802` (Linux CPU) and official OpenEXR SDK
3.5.5 reproduced 29 complete source-native physical plates including ten
actual pre/post handles; all 7,755,264 source FLOAT32 RGBA bytes matched the
independent native working-color oracle without a differing word. Two
independent facility returns retained all native source and facility EXR
bytes, and both explicit detached record review modes rendered 52 complete
frames. Across 81 complete SDK-read native/returned output comparisons
(16,274,944 FLOAT32 RGBA bytes), maximum absolute channel error was
2.3841858e-7 and all 192,400 transparent exterior pixels were exact zero.
All 26 accepted W34 non-turnover record frame hashes remained identical;
26 additional negative cases across both stock shots exercised actual
malformed/rehashed geometry, clock, gamut, alpha, storage, stale-file,
missing-handle and prior-destination gates. The diagnostic colored patches
are intentionally authored facility verification marks, not a claim of
photorealistic effect or recovered camera detail.

[Measured checkpoint, full sample hashes and typed refusal receipts](assets/native-vfr-scene-turnover-proof-9bdbfabf.json)
