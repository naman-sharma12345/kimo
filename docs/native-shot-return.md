# Verified native VFX shot return

`ingest_native_shot_return` closes the **native ordinal shot turnover** loop for
one supported facility workflow. It takes an existing verified W15
[`export_native_shot_plate`](native-shot-plate.md) directory, explicitly authored
facility FLOAT32 RGBA EXRs, and two reviewed full SHA-256 manifest identities.
It publishes a new portable record-clock project and provenance directory.
**It does not replace or modify the active project, original edit, original
plate package, camera source, or facility files.** A returned VFX picture is not
expected to match the original camera picture; it may be intentionally changed.

```json
{"plate_directory":"/reviewed/original-plate",
 "plate_manifest_sha256":"<reviewed exact plate-map.json SHA-256>",
 "return_directory":"/reviewed/facility-return",
 "return_manifest_sha256":"<reviewed exact return-manifest.json SHA-256>",
 "output_dir":"/new/verified-return",
 "max_output_mib":4096}
```

All directories are explicit local absolute directories; input and output are
separate, output is new with an existing parent. No symlink members, guessed
sequence patterns, file-name search, remote references, project proxy, or
outside path fields are used. The original plate movie is copied with its exact
full digest and independently decoded again: each picture must match the
reviewed original plate manifest's decoded SHA and rational ordinal time,
correct raster/color, frame count, one picture stream and duration. The original
manifest's native intervals, shot/handle extents and every project sample→native
ordinal/plate number are validated independently before admission. The original
camera need not still be accessible, because the reviewed plate package
contains the exact original evidence covered by its own manifest.

## Facility contract (one EXR per original native plate frame)

The facility explicitly authors `return-manifest.json`. Its `frames` list is
ordered by the original plate's native frame numbers and must provide **all**
shot frames and both requested handles, even if a particular native picture
has no record-frame sample. The facility must assign the actual intended
mapping and review the exact file digests; Kimo cannot determine whether the
creative alteration depicts the intended visual event by analyzing pixels.
Neither missing IDs nor skipped pictures are inferred or silently synthesized.
The file for each declared `plate_frame` is fixed to `frame-NNNNNN.exr`,
zero-padded to six digits, e.g. `frame-001001.exr`. No caller-supplied paths in
frame rows are permitted.

A manifest has this shape (the abbreviated example shows one row; an actual
manifest must have every native frame, including handles):

```json
{
  "schema":"kimo.native-shot-return.1",
  "plate_manifest_sha256":"<original plate-map.json SHA-256>",
  "plate_movie_sha256":"<original plate.mov SHA-256>",
  "source_clip_id":"clip7",
  "source_asset_id":"asset2",
  "source_original_sha256":"<original camera file SHA-256 from plate map>",
  "facility_shot_id":"SH010",
  "facility_version":"v004",
  "width":1920,"height":1080,
  "color":{"transfer":"scene_linear","gamut":3,"reference_white":100,
           "alpha":"associated"},
  "frames":[{"plate_frame":1001,"source_ordinal":154,
             "sha256":"<exact frame-001001.exr file SHA-256>","bytes":4123456}]
}
```

The facility returns precisely the original plate raster and square pixel
aspect (`1:1` original plate SAR required), a single lossless flat EXR part,
zero-origin full display/data windows, exactly unit-sampled FLOAT32 R G B A,
finite signed/HDR RGB and alpha 0…1. Lossless uncompressed/RLE/ZIPS/ZIP/PIZ
scanline or singular tiled storage is supported by the bounded native EXR
reader. Deep, multi-part/channel, HALF or integer, cropped/overscan/nonzero
origin, non-square, variable geometry, mip/rip, lossy compression, undefined
or conflicting color/alpha metadata, camera/projection and unsupported custom
metadata fail rather than modifying the facility picture. Normalize deliberately
upstream if another profile is required; no FFmpeg/8-bit decode fallback.

Explicit scene-linear transfer is a facility assertion, not guessed from
chromaticities. Matching EXR chromaticities and positive `whiteLuminance`
are mandatory, with optional matching recognized color-space aliases and
neutral metadata. Supported `gamut` IDs are Rec.709 D65 0, Rec.2020 D65 1,
P3-D65 2, ACEScg/AP1 D60 3 and ACES2065-1/AP0 D60 4. Reference white is
1…10000 nits, declared by the facility; header float metadata is compared to
the declaration at float-appropriate precision, not treated as a measurement.
No display/view transform, gamma, gamut conversion or white normalization is
performed. An EXR explicitly marked as a display-linear master is refused.
`alpha` is explicitly `straight` or `associated`. An optional EXR text
`kimoAlphaMode` must agree. Optional integer attributes `kimoPlateFrame`,
`kimoPlateRateNum`, `kimoPlateRateDen` must agree with the original ordinal
plate authoring IDs and rational rate (these are **not** timeline frame/time
metadata). Unrecognized authoring/projection metadata is refused; a general
working timeline EXR sequence is not automatically a native ordinal return.

## Exact samples and nondestructive editable return

The new directory contains:

- `original/plate-map.json` and `original/plate.mov`: exact verified copies of
  the original reviewed native shot plate and evidence, with no overwrite.
- `facility/return-manifest.json` and the entire returned EXR frame set: exact
  original facility bytes, full SHA and byte counts preserved, independently
  verified before and after native decode. No re-encoding of these files.
- `media/frame-NNNNNN.kimopx`: native straight **working-linear RGBA f32**
  checkout per returned native frame, including handles. Direct FLOAT samples
  remain exact; associated RGB is explicitly unassociated in float32. The
  original associated EXR bytes are kept, so this declared arithmetic is
  not falsely claimed to preserve associated RGB bit patterns. Nonzero
  associated RGB at zero alpha (unrepresentable hidden/emissive energy) or
  unassociation overflow is refused; straight-alpha hidden RGB is retained
  in the working pixels. Every staged working pixel is independently decoded
  and compared bit-for-bit, and full file and raw decoded sample SHA-256 are
  recorded. No temporal interpolation, clipping, scale, transfer conversion
  or display output is used.
- `record.kimo`: fresh current-quality managed scene-linear project with the
  original rational project fps, original plate dimensions, declared matching
  working gamut/white, original record placement, and one separate returned
  picture track. Every native picture including handles is registered as a
  portable full-SHA pinned single-file still asset; no unrelated active edit
  is inspected or touched. Adjacent record samples referring to the same
  native plate picture form a held still clip, while omitted record samples
  do not remove any returned native picture from the pool. No clip gaps are
  filled or native frames fabricated. The separate project's empty span before
  the original record in is intentional. There is no audio, original edit
  effects/transform reapplication or automatic shot replacement.
- `return-map.json`: original and facility manifest/movie SHA-256, clip/asset/
  original identity, facility shot+version, exact original record mapping,
  original EXR and normalized sample identities, working asset IDs, explicit
  placed clip runs and new project's full digest. The original picture's
  visual equivalence is explicitly **not** asserted.

This is a portable shot checkout, not a general EXR image-sequence codec,
VFX tracking or color-management interchange for arbitrary workspaces, nor a
release of complete editorial automation. The KIMOPX working samples are in
the declared project gamut; do not insert them into a different working color
pipeline as though they were already converted. Load the separate `record.kimo`
in its package directory; direct relative pin Save As guards protect it from
stranding. The original edit is unchanged, so later use/replacement is a
separate explicit editorial choice. To preserve original alpha-dependent HDR
appearance, the source EXR files and the working-linear associated/unassociated
contract are always retained separately from composited view output.

Initial profile bounds: 1…2048 native return pictures and 1…20,000 record
samples, original native plate/raster/time limits, file/heap/decode/job and
session guards, and total output cap `max_output_mib` 16…32768 (default4096),
including copied original plate, all EXRs and derived working pixels; metadata
files at most 32 MiB each. This intentionally costs more storage than a
lossy preview proxy. Private sibling staging, durable individual writes,
verified file digests and no-replace atomic Linux/Windows directory publication
ensure failed or incomplete return does not expose a successful package or
clobber existing files. The direct local original/facility evidence is never
modified; this is not a host filesystem snapshot service.

## Regression

`native_shot_return` uses real H.264 B-frame VFR camera footage with a missing
native 0.5s picture. Kimo exports the original shot and two native handles on
each side, then the fixture facility authors seven distinct exact REAL FLOAT
RGBA OpenEXR files with signed HDR RGB and fractional/zero coverage. The native
return tool must reconstruct record sample mapping `3,4,4,5` → plate numbers
`1001,1002,1002,1003`, verify exact decoded bits, preserve original EXR bytes,
restore actual transparent rendering at record frames 12–15 after all source
inputs are physically offline and package relocated, and refuse changed
pinned working pixels. The regression additionally checks a straight-alpha
return retains hidden RGB, exact reviewed manifest/digest identity, handle/ID
and storage admission, independently wrong actual valid EXR alpha/frame/gamut
metadata, physically inconsistent associated zero-alpha energy, no overwrite
and no original project or history mutation. Native compile/run evidence is
separate; no industry-parity claim based on source checks alone.
