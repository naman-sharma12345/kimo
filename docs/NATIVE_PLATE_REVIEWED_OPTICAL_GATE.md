# Reviewed native off-axis optical gate (plan.8)

The existing `render_native_shot_composite_return` operation can use an explicit,
caller-reviewed square-pixel pinhole that is not centered on the source raster.
This is a sharp, opaque scalar-CG/receiver-shadow profile, not a camera-solve
producer. It does not estimate optical calibration, infer a metric camera,
rectify source lenses, reconstruct rolling shutter or resample the source.
The optical gate does not become a persisted project or general Scene3D
camera property. Plans.1–7 retain their centered behavior.

## Coordinate and source contract

Given a caller-reviewed plate that already satisfies the existing native
square-pixel, tagged limited-range BT.709 4:4:4 intake, use
`schema: "kimo.native-shot-composite-plan.8"` and
`camera_registration: "reviewed_zero_distortion_offaxis_pinhole_v1"` in the
existing scene plan. Use `options.pixel_grid: 1`. Retain the existing plan
identity, scene, scalar material, options, every per-native-ordinal frame and
optional complete world-matrix overrides. Omit texture bundle, environment
probe, render sampling, foreground holdout policy/maps, exposure grid,
temporal policy and temporal samples. No fallback to a centered camera.
The first profile explicitly uses the serial native joint renderer.
No other profile accepts the added packet, including an explicit null.

Add one inline `reviewed_camera_packet` object. The following is a **shape
example for a single row**, not a complete real plate packet (replace hashes,
clocks and rows with actual reviewed turnover values):

```json
{
  "schema": "kimo.reviewed-native-pinhole.1",
  "provenance": "caller_reviewed",
  "plate_manifest_sha256": "<exact reviewed plate-map.json SHA-256>",
  "plate_movie_sha256": "<plate-map.output_sha256>",
  "source_original_sha256": "<plate-map.original_sha256>",
  "plate_rate": {"num": 24000, "den": 1001},
  "source_time_base": {"num": 1, "den": 24000},
  "gate": {
    "width": 1920, "height": 1080,
    "focal_px": 1350.0, "cx_px": 921.125, "cy_px": 554.75,
    "coordinate_convention": "origin_zero_edges_centers_half",
    "k1": 0.0, "k2": 0.0, "p1": 0.0, "p2": 0.0
  },
  "rows": [
    {
      "plate_index": 0, "plate_frame": 1000, "source_ordinal": 2,
      "source_pts": 2002, "source_interval_end_pts": 3003,
      "source_decoded_sha256": "<exact original row.decoded_sha256>",
      "camera": {
        "eye": [0.0, 0.0, 0.0], "pan": 0.0, "tilt": 0.0, "roll": 0.0,
        "sensor_height": 1.0, "focal_length": 1.25, "near": 0.1
      }
    }
  ]
}
```

Every row must mirror its original plate-map row, including all handle
pictures: index, frame, source ordinal, PTS, exclusive interval end and
decoded picture SHA. Clocks must be the same **canonical rational pair**
as the reviewed map, not merely an approximately equivalent FPS. The
original media SHA is an identity recorded in the reviewed turnover, not
a request to reopen the original media/project. The actual turnover MOV
bytes and decoded ordinals are independently verified by the existing
native producer, including final content rechecks. An arbitrary caller
can author/review new numeric poses and a new plan identity. Hashes verify
content, not authenticity, physical calibration or actual solve provenance.

The gate dimensions must equal the reviewed source/plate raster; each axis
is at most 4096. Focal length is a finite 1..1,000,000 pixels, the finite
principal point is inside the edge bounds [0,width] × [0,height]. Distortion
coefficients are explicitly **positive zero**. Pixel edges start at (0,0),
and pixel (i,j) is evaluated at (i+0.5,j+0.5). For camera-local
positive-Z point (X,Y,Z):

```
x = cx_px + focal_px * X / Z
y = cy_px + focal_px * Y / Z
ray = forward + ((x - cx_px) / focal_px) * right
              + ((y - cy_px) / focal_px) * down
```

Camera-v2 geometry/near convention and world axes remain unchanged.
The packet camera for every row must bit-match its existing frame's
camera; the scene's base camera must bit-match the first frame. Require
`sensor_height=1` and `focal_length=focal_px/height` as the same exact
binary64 ratio at every row. Use the reviewed original focal pixel value for
ray construction, avoiding a lossy normalized multiply round-trip.
One immutable gate is shared across all selected picture rows; changing
intrinsics within the turnover is not part of this profile.

The tool rejects unsupported fields, incomplete/mismatched rows, pose
aliases, invalid gate values and nonzero distortion before staging output.
It uses the same ordinary verified raw decode, source-color conversion,
world geometry, native joint visibility/light query limits and strict
stamped F32 EXR return. Only virtual camera rays and resulting CG/receiver
coverage change; source sampling, raster and native return clock do not.
Unmodified source picture pixels preserve their existing scene-linear F32
values exactly. Directional shadow visibility and receiver alignment use
the same virtual gate, not a separately shifted raster pass.

## Receipt/replay

The existing facility return schema and `ingest_native_shot_return` contract
are unchanged. `native-composite-receipt.8` reports the explicit reviewed gate,
caller-reviewed provenance and SHA-256 of the compact typed packet JSON
(declared struct field order, not arbitrary input key ordering). The
caller-reviewed exact scene-plan byte SHA remains authoritative. The plan is
copied unchanged into the published directory; supply this as the next
reviewed plan directory for native replay with the same verified original
plate directory. No dependency on a prior solve session or timeline cache.

For known calibrated footage, review the gate and poses from the actual
source. An arbitrary shift on an existing stock shot is an authored
projection, not evidence that the original real-world camera was solved.
Coverage and shadow regression fixtures use marked native pictures with
known caller-provided optics and an analytic rectangle/receiver oracle.
