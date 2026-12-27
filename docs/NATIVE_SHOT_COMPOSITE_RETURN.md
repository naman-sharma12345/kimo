# Native shot composite return: exact ordinal CGI without manual relabeling

`render_native_shot_composite_return` connects a verified `export_native_shot_plate` turnover to the existing `ingest_native_shot_return` facility-return profile. It emits native scene-linear associated FLOAT EXRs and the existing return manifest; the editorial project is not mutated. This is a narrow *authored-camera* path, not automatic footage tracking, metric reconstruction, or lens correction.

## Contract and scope

The original plate must be the verified lossless native ordinal MOV, explicitly tagged limited-range BT.709 matrix, primaries and transfer, square pixels, and planar `yuv444p` or `yuv444p10le`. No implicit chroma upsampling, source-gamut guess, HDR, camera raw/log, display gamma, or rectification. Code values use 16..235 luma / 16..240 chroma at 8 bit and exact ×4 at 10 bit; BT.709 NCL matrix then signed inverse BT.709 OETF, not display BT.1886. Values remain scene-relative linear Rec.709 with the explicit reference white declaration; no tone or display transform. Superblack, superwhite and signed matrix excursions survive. Full-rate decode is bounded to 256 MiB of native raw pictures (not an unbounded movie cache); the tool fails before rendering oversized shots. Use a shorter verified turnover for larger originals. All handles, including reused/discarded VFR record samples, are required, each **native picture ordinal** exactly once.

The caller must supply the correct undistorted origin-zero centered pinhole camera for each native picture. The tool checks frame labels, actual decoded original SHA-256 and full reviewed plan bytes, but does not infer or certify the real lens/solve. Use known calibrated camera samples when available; no guessed pose extrapolation. The finite receiver is authored in the same scene units and may occlude CG. Opaque scalar native material geometry, directional/point/sun/area lighting, and joint subpixel CG/receiver visibility inherit the single-frame composite contract. No textures in this first return profile (external assets need verified identity), no GI or plate reflection.

## Authoring

1. Call `export_native_shot_plate` with appropriate native handle extents. Keep `plate-map.json` and `plate.mov` unchanged. Review its manifest SHA-256.
2. Write `scene-plan.json` in a separate directory. Read `plate_frames` verbatim from the reviewed plate map. Provide matching `plate_frame`, `source_ordinal`, and `decoded_sha256` on **every** row, in the same order. `scene.camera` equals the first frame's camera; each row's `camera` replaces it. Optional `node_worlds` is the complete replacement array of row-major affine node world matrices for that frame, or omit it to use the base scene. Nothing is interpolated or retimed. Example excerpt (the real plan must include the full row set):

```json
{
  "schema": "kimo.native-shot-composite-plan.1",
  "plate_manifest_sha256": "<reviewed full SHA-256>",
  "plate_movie_sha256": "<plate map output_sha256>",
  "facility_shot_id": "shot001",
  "facility_version": "v001",
  "camera_registration": "authored_undistorted_centered_pinhole",
  "conform": "bt709_limited_444_inverse_oetf",
  "reference_white_nits": 100,
  "scene": {
    "sources": [], "nodes": [], "materials": [], "lights": [],
    "camera": {"eye": [0,0,0], "pan": 0, "tilt": 0, "roll": 0,
      "sensor_height": 1, "focal_length": 1, "near": 0.1}
  },
  "options": {
    "receiver": {"center": [0,0,10], "normal": [0,0,-1],
      "u_axis": [1,0,0], "half_size": [20,20]},
    "ambient_irradiance": [0.5,0.5,0.5], "pixel_grid": 2
  },
  "frames": [
    {"plate_frame": 1000, "source_ordinal": 17, "decoded_sha256": "<exact row hash>",
      "camera": {"eye": [0,0,0], "pan": 0, "tilt": 0, "roll": 0,
        "sensor_height": 1, "focal_length": 1, "near": 0.1}}
  ]
}
```

3. Review and hash the exact plan file. Call `render_native_shot_composite_return` with absolute `plate_directory`, `plate_manifest_sha256`, `plan_directory`, `plan_manifest_sha256`, new `output_dir`, optional `max_output_mib`. The renderer opens only the verified original bytes in a private stage, checks each decoded picture against its map, applies the explicit float conform, and invokes the joint native composite. Each EXR receives `kimoPlateFrame`, `kimoPlateRateNum`, `kimoPlateRateDen`, scene-linear chromaticities/white and associated alpha. The existing facility EXR reader must give identical float bits back before publication. No partial return or overwrite.
4. The generated `return-manifest.json` SHA-256 and exact original plate manifest SHA-256 are the inputs to `ingest_native_shot_return` (select a different new output directory). The normal ingest independently checks the original movie, clocks, frame files, hashes and RGBA; publishes a separate pinned record project with precise native-to-record timing. Retain `scene-plan.json` and `native-composite-receipt.json` as editable render provenance. The latter records every source raw hash, exact input float sample hash, authored camera and render statistics.

The renderer may retain one bounded, validated scene geometry/BVH and immutable lighting set across consecutive samples with bit-identical node world matrices. Cameras, plate pixels, visibility and limits are evaluated independently for every ordinal. Changed transforms drop the old geometry before rebuilding; memory pressure releases retained resources. The receipt reports actual geometry compilations/reuses and memory evictions, not a claimed universal speed multiplier.

Sequence reuse is optional and does not change native samples. The return receipt reports exact geometry/lighting preparation counts and stage workspace admission estimates. Reuse is capped by the effective session/process heap, rechecked before decode, linear hash staging, EXR writing and strict EXR readback, and evicted before any changed world transform is rebuilt. The readback workspace uses the exact shared registered decoder formula for the actual writer tile/channel encoding (including nominal tiles on clipped images); a late typed memory reserve refusal may evict and retry that same immutable EXR read once, never rerender or bypass strict sample verification. These are bounded workspace admission estimates, not measured peak memory or a performance claim.
