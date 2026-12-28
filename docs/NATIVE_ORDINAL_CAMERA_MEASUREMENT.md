# Native source-ordinal camera measurement

The existing solve_camera tool now accepts an explicit stateless native_plate
profile for an already reviewed native turnover. It produces measured pose
candidates for the reviewed Plan8 optical-gate shot workflow, not a camera
automatically applied to the timeline.

The legacy solver still measures fitted project-rate clip samples and its
solve_id, centered scene packet, ground-plane/lens/keyframe operations and
saved-project behavior are unchanged. Do not relabel a timeline solve as exact
original-source measurement. Native turnovers can include original handles;
record-clock samples can hold or skip original pictures. A source file SHA
does not identify which actual pictures fed a project-rate tracker.

## Request

Supply exactly one top-level native_plate key, not any legacy clip/range/step/
calibration options. Example shape (replace digest and gate with reviewed
actual source values):

    {
      "native_plate": {
        "plate_directory": "/absolute/reviewed/plate",
        "plate_manifest_sha256": "<exact plate-map.json SHA-256>",
        "optical_gate": {
          "width": 1280, "height": 720,
          "focal_px": 900.0, "cx_px": 602.125, "cy_px": 369.75,
          "coordinate_convention": "origin_zero_edges_centers_half",
          "k1": 0.0, "k2": 0.0, "p1": 0.0, "p2": 0.0
        },
        "mode": "full",
        "world_units_per_solver_unit": 1.0,
        "near": 0.1,
        "max_features": 200,
        "max_keyframes": 12,
        "reproj_thresh": 2.0
      }
    }

- Supply a reviewed fixed square-pixel zero-distortion gate intended for
  Plan8. Intrinsics are not self-calibrated/refined here. The input must
  already be undistorted in this coordinate system; the gate is a caller
  assertion, not evidence of actual real-world intrinsics. Positive-zero
  distortion required, no input correction.
- Choose full (translating monocular geometry with parallax) or rotation
  (orientation under a stated rotation-only hypothesis). No fallback
  hypothesis or filled missing pose. Success does not guarantee that
  the specified hypothesis describes a photographed world.
- Admit all selected native pictures including handles: 4–32 pictures,
  dimensions at least 64 and at most 4096 each, at most 1,048,576 pixels,
  at most 256 MiB encoded MOV and raw span. Existing actual native turnover
  profile: tagged limited-range BT.709 square-pixel yuv444p or yuv444p10le
  lossless H.264 MOV. No resampling, subset, resize, cache, source proxy
  or hidden timeline time remapping. This is a bounded short-shot profile.
- Max features 100–300; max keyframes 4–16; reprojection threshold
  0.5–4 px. Existing robust estimator uses the exact known focal and
  principal point. Tracking/solver workspace preflight and cooperative
  cancellation checks bound execution; no large-shot throughput claim.
- Explicit scale and near specify scene units. Monocular full solutions
  have arbitrary similarity gauge; the caller's scene scale does not
  establish metric physical dimensions. Rotation-only points are directions.

## Source and sample identity

Reuse existing reviewed plate/member parsing, full byte SHA verification,
transient private separate source copy, forced file-only MOV probe/decode
(external references disabled), verified native turnover picture hashes and
rational output clock. Every actual raw decoded picture is checked before
tracking. Require actual stdout EOF and successful child exit after the
exact span: no silent truncated/extra/clamped sample. Recheck original MOV
and private copy bytes plus exact manifest after solving before returning
the packet. The original camera media SHA and original PTS intervals are
recorded in the reviewed turnover; the tool verifies the actual delivered
turnover, not a fresh read/signature/reconstruction of upstream camera media.

The tracker uses actual Y-plane storage codes directly. Eight-bit codes
are exact floats; ten-bit divided by four retains quarter-code precision
and excursions. No RGB matrix, OETF, display transform, grayscale resize
or timeline pixel conversion. Each raw luma SHA identifies actual input
plane bytes. KLT detection/interpolation uses array-index centers: add
+0.5 to each observed x,y exactly once after KLT and before geometric
estimation. This reconciles native Plan8 edge-origin pixel coordinates,
without shifting the old timeline tracking path.

## Result and review

Schema kimo.native-ordinal-camera-measurement.1 is a standalone measured
result, not a legacy solve ID. It reports objective registered picture
count, point/track counts, per-picture inlier support and recomputed RMS
(solver inlier rule <3× requested threshold), actual decoded-source/luma
hashes, source and geometry scope, and an authored-optics pose candidate.
All native rows including handles need finite proper rigid poses and
finite measured support, at least ten inlier observations for full or
eight for rotation. An incomplete/unsupported solve refuses; no carried,
interpolated or extrapolated poses, no automatic hypothesis change.
No project or legacy solve-store changes.

The nested camera_packet_candidate uses the Plan8 reviewed pinhole shape
but deliberately sets provenance to requires_caller_review. Plan8 refuses
it in this state. The caller must assess exact source, gate, hypotheses,
pose/reprojection evidence and scene; only after explicit review may the
caller supply its own caller_reviewed declaration and the resulting exact
scene-plan byte digest to Plan8. The engine cannot confer caller approval.
The candidate SHA is over the compact candidate JSON returned by this
engine, not a signature or the digest of a future revised caller packet.

Native Camera-v2 poses use optical-eye convention, sensor_height=1 and
exact focal_length=focal_px/height. No timeline focal-offset or measured
ground transform. Actual scene placement and ground require separate
authored scene information.

## Verification

Test-only independent analytic VFR source fixture: known pure rotation of
a continuous textured world, an omitted original picture, nonzero source
in-point plus handles. Four record-grid frames map to [2,2,3,4]; five native
pictures have original ordinals [1,2,3,4,5] and source PTS [100,200,400,500,600]
at 1/1000. Compare measured poses to the independently authored
original-picture rotation, not a uniform clock; exact native/luma hashes,
unchanged project, explicit review refusal and test-only reviewed native
Plan8 return. A second independent noiseless nonplanar translating point
fixture verifies known off-axis full solve against the source
similarity-gauged transform. Raw EOF/short/extra/cancel/nonzero-exit tests
exercise strict stream ownership.
