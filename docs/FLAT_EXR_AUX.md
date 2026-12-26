# Registered external flat EXR geometry passes

Kimo can now checkout actual DCC-supplied flat EXR geometry channels for
existing 3D Channel Extract, Depth Matte and Normal Direction Matte. No
depth is derived from RGB, and no normal is inferred from a grade or image.

Import a single flat full-display float32 RGBA EXR beauty as a static
clip in a current, scene-linear managed project with explicit linear input
transfer (0) and source gamut. Then attach the original matching geometry
file *before* adding picture effects:

```json
{
  "clip_id": "clip7",
  "path": "shot_aux.exr",
  "part_index": 0,
  "depth_channel": "Z",
  "coverage_channel": "Coverage",
  "normal_channels": ["N.X", "N.Y", "N.Z"],
  "normal_axes": "camera_right_down_away",
  "beauty_alpha": "straight",
  "depth_convention": "camera_axis_positive",
  "depth_units": "metres"
}
```

- The two originals are SHA-256 bound at attachment, with actual file
  stamps and full original-byte verification at cold/changed checkout.
  Source or auxiliary changes require explicitly reattaching the matched
  pair. Ordinary relocation/collection/relink can preserve identical bytes;
  the external AOV path is a registered effect dependency, the beauty is
  an ordinary asset dependency. This is not a cryptographic assertion
  against an adversary who deliberately edits a live file and forges its
  unchanged file stamp; it is a stat-aware cache with verified original
  hashes. Cache retains at most one bounded immutable set of typed planes.
- Both displays must be equal in position, dimensions and square-pixel
  centered registration; any declared camera/world-to-NDC matrices must
  match exactly and be finite. The beauty covers its full display; the
  AOV can crop/pad within that same registered display grid. Missing
  data-window pixels have zero coverage. No proxy, image rescale, clip
  fit, reframe, source remap, posterize, synthetic motion or source-flow
  interpolation participates. Layer placement/transform occurs after both
  beauty and auxiliary effect, so both move together. Optional
  nonsemantic standard metadata is retained as actual source metadata;
  unsupported custom projection/view/time/texture-wrap metadata fail.
- Both selected files use the native bounded lossless F32 scanline or
  singular-tiled EXR reader (not the generic image decoder and not an
  intermediate quantized or gamma-converted file). Selected utility
  channels are raw, independently named, unit sampled and never color
  managed. Beauty input alpha convention must be declared; associated
  beauty is unassociated before the ordinary working color input
  conversion, rejecting unrepresentable hidden emission at zero alpha.
  Any beauty color metadata must agree with explicit input primaries,
  scene-linear transfer and reference white. Changing that declared source
  interpretation requires reattachment; changing working primaries alone
  does not. Recognized auxiliary color tag declarations do not alter data.
- Z is positive finite camera-axis distance in caller-declared source
  units at every covered pixel. +infinity is permitted only at zero
  coverage and maps to conventional zero invalid depth (read coverage
  independently). No Euclidean-ray or nonlinear depth reinterpretation.
- Explicit coverage is finite 0..1 and checked against *actual incoming
  source alpha* at authoring and each consuming render (absolute tolerance
  2e-5). Native conditional matte weight preserves that existing resolved
  alpha, so fractional edge coverage isn't multiplied twice. This isn't
  an exact recovery of mixed surfaces concealed by a resolved flat pixel.
- Optional normals are signed, nearly unit vectors (length error <=2e-5)
  at each covered sample, not encoded RGB, a motion field, inferred lighting
  or an averaged normal across unrelated surfaces. Declare axes:
  `camera_right_down_away` is Kimo's basis; `camera_right_up_toward` flips
  the Y and Z signs. Covered registered raw vectors otherwise retain their
  input float32 values; no guessing from RGB. Empty coverage has no vector.
- Checkout requires the binding as the first independent source-effect
  entry and the consuming geometry effect before spatial/temporal and
  alpha-changing effects. Only the existing Depth Matte, 3D Channel Extract
  (Z, Coverage or available Camera Normal) and Normal Direction Matte are
  supported. No ObjectID, arbitrary cryptomatte, imported motion, UV,
  deep, live DCC correspondence or generic graph nodes. Existing single-time
  native Scene3D geometry attachment remains independent.

This binding (including hidden nested/unused sequence assets, saved
templates/hooks and history) requires project reader schema 10. The
auxiliary file is part of the registered project dependency inventory.

`flat_exr_aux` tests the real timeline decoder, effect host, conditional
matte, raw signed extract, registered crop, hash mismatch, source/plane
alignment and coverage, and saved schema. SDK-based
`tools/validation/flat_exr_aux_proof.py` generates independent named
float32 source channels, drives the actual compiled MCP, and verifies the
working-float render through the official OpenEXR SDK.
