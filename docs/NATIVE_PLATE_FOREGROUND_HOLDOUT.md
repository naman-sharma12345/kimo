# Native plate foreground holdout (plan.5)

Use the existing reviewable native ordinal facility-return pipeline when CG
must pass behind an explicitly registered recorded foreground object. Plan.5
is a **sharp opaque scalar** first tier of the joint scene compositor. It
does not perform segmentation, metric depth recovery, match-move, camera
rectification, light casting by photographed foreground, or subpixel matte
reconstruction. No new effect. Legacy native plans.1–4 retain their existing
API and output/receipt behavior; the foreground-map fields only belong to
plan.5.

## Author a registered foreground map

Start from an otherwise valid scalar plan.1 with the same authored centered
undistorted square-pixel camera, and explicit `pixel_grid: 1`. Set the schema
to `kimo.native-shot-composite-plan.5` and add:

```json
{"plate_holdout_policy":"foreground_camera_axis_z_binary_v1"}
```

Every native source row, **including handles**, requires a direct reviewed
foreground-map file. Its name is exactly `holdout-NNNNNN.exr` for the
zero-origin `plate_index` in the reviewed original plate-map. The EXR must
be a single flat part, exactly two float32 channels `Z` and `M`, complete
origin-zero data AND display raster matching the source pixels, square pixel,
lossless encoding, no embedded camera matrices, conflicting alpha association
or unsupported view/warp metadata. The ordinary raw EXR channel decoder is
used without color/transfer or alpha unassociation.

- `M=1`: a **foreground holdout**, at finite positive `Z <= 4e9`, expressed
  as camera-axis Z in the same scene units as the explicit native camera
  and geometry. Never normalized depth, disparity, Euclidean range, or
  inferred device z.
- `M=+0`: no foreground holdout was authored at this pixel; require
  exactly `Z=+0` in the first profile.
- No fractional coverage, negative/nonfinite depths, matte interpolation,
  missing pixels, source depth inference or depth image scaling.

This data isn't a complete reconstruction of the plate. It says a particular
real foreground surface must remain visible when it is in front of native
CG and the authored shadow receiver. Registration, chosen world scale and
depth are supplied/reviewed by the caller, not measured by Kimo.

Each existing plan row contains the exact additional `holdout` object:

```json
{
  "file": "holdout-000000.exr",
  "bytes": 12345,
  "sha256": "<exact reviewed 64 lowercase hexadecimal SHA-256>",
  "plate_frame": 1000,
  "source_ordinal": 12,
  "source_pts": 12012,
  "source_interval_end_pts": 13013,
  "source_decoded_sha256": "<same reviewed source frame SHA-256>",
  "camera": {"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,
             "sensor_height":1,"focal_length":1,"near":0.1}
}
```

All numbers above are illustrative. Supply actual source/plate ordinals,
PTS interval, decoded picture SHA, and same exact typed camera as the
corresponding reviewed plan and original plate-map row. The original source
time base remains that in the reviewed plate-map; no re-timing/resampling
or assumed frame rate. Sharp native ordinal processing does not require
inferring VFR timing as continuous camera motion. Each direct member has
a 192 MiB encoded byte cap; all reviewed foreground maps together are
bounded to 512 MiB and charged to the existing explicit output cap.

## Visibility and output contract

The existing native Camera-v2 world ray is not normalized. Its ideal
camera-axis speed is 1, and the new profile converts authored Z into the
actual ray parameter by dividing by the computed ray direction's dot with
the camera-forward basis (finite positive axis speed required). This uses
the same coordinate basis as native closest CG and analytic receiver depth,
not Euclidean distance along the pixel ray. Numeric ties compare decoded
FLOAT32 Z converted to that parameter and the actual native computed hit;
measurement uncertainty remains the caller's responsibility.

Keep the original CG BVH query, ordering and numeric hit;
**real foreground wins when its parameter is no farther than both the native
closest CG hit and the receiver**, treating absent candidates as infinity.
That branch returns the original plate RGB exactly, including signed/HDR
bits, and performs neither CG shading nor receiver-shadow darkening.
Otherwise the normal nearest CG / receiver-shadow / clear-plate branch
is unchanged. Foreground does not enter caster geometry: no invented
shadows on CG or duplicating recorded shadows onto already photographed
foreground.

Foreground-map input only owns the current ordinal's raw selected-channel
array, 16 bytes/pixel, with complete EXR decode workspace and concurrent
native raw queue admission. No additional collapse frame or map retained
between pictures. The map and opaque input are mandatory, optional immutable
geometry/light caches may evict before workspace admission. Map members
are copied and hash-verified into a private stage, rechecked after actual
data decode, and original and private members rechecked before publication.
This is exact reviewed byte binding, not a cryptographic claim about who
authored geometry or an indefinite file lock. The original source and
project stay untouched; output and copied reviewed maps are atomically
published with the exact plan, unchanged native facility return1 manifest,
original ordinal order, picture stamps and strict EXR readback. The existing
ingest still produces one picture per native ordinal and the original
record mapping.

The plan.5 receipt records all reviewed member identities and per-picture
objective winning foreground, suppressed CG and suppressed receiver counts.
It does not infer real alpha, depth or tracking. First tier deliberately
excludes textured, temporal, multilayer, soft matte and physically refractive
foreground. Plan.1–4 must omit all new fields. Plan.5 explicitly uses the
serial compositor in this first tier, even when native parallel bands were
requested through the engine environment; no parallel execution counters
are emitted for a foreground-map render. The unchanged plan.1–4 band
policy is still selected normally when there is no holdout.

## Verification

Technical tests: real 23.976 tagged lossless source, four reviewed native
pictures including two handles, exact generated raw Z/M files, separately
rendered native sharp and clear-source controls. A nearer foreground covers
CG, equal receiver-depth foreground prevents a photographed area being
darkened, no-map coverage and farther maps leave the pre-existing CG/shadow
samples unchanged. Compare actual FLOAT32 pixels and exact record mapping
after strict native ingest. Additional independent rotated-camera ray
projection and raw map/visibility order tests; malformed coverage, depth,
missing handles, shifted/different raster, mismatched camera/PTS and
changed reviewed bytes refuse without published output. These tests are
synthetic analytic measurements, not a stock-film or full-matchmove claim.
