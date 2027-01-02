# Reviewed native deep volume generation (pure extinction and emission)

The `render_verified_chromatic_deep_volume_sequence` command produces a
**reusable, unculled standard native deep scanline OpenEXR shot** from an
explicitly reviewed camera-space physical voxel field. Unlike a flat fog
overlay or the separate geometric participating-media picture renderer, this
keeps the homogeneous volume intervals themselves available for downstream
joint deep compositing. They can be intersected with other separately authored
native geometry or holdout samples at their actual depths. No plate, matte,
surface occluder, arbitrary opacity estimate, material/lighting inference,
scattering, OpenVDB import, or baked ordinary beauty is part of this command.
The first profile is deliberately bounded, with a centered pinhole camera,
one original sample-center ray per pixel, camera-local axis-aligned regular
grid, and no motion interpolation or spatial antialiasing. Different physical
field files may be supplied for each exact contiguous shot frame.

## Reviewed source format

The renderer uses one compact interoperable-in-the-sense-of-documented
binary physical coefficient profile, not a claim of being an OpenVDB reader.
The producer supplies a real `KDVOL001` file per frame, a complete byte count
and SHA256, and these matching request fields:

```json
{
  "output_dir": "/absolute/new/deep-volume-package",
  "width": 96,
  "height": 54,
  "first_frame": 1001,
  "rate": {"num": 24000, "den": 1001},
  "gamut": 0,
  "reference_white_nits": 100,
  "field_model": "reviewed_camera_space_piecewise_constant_extinction_emission_per_metre_v1",
  "camera_model": "centred_dyadic_pinhole_camera_z_metres_v1",
  "camera_slope_shift": 7,
  "grid": {
    "dimensions": [12, 8, 6],
    "origin_ticks": [-24, -16, 24],
    "cell_ticks": [4, 4, 4],
    "position_shift": 3
  },
  "frames": [
    {"frame": 1001, "source_path": "/absolute/native-field.kdvol",
     "bytes": 16192, "sha256": "<actual full file SHA256>"}
  ],
  "compression": "zips"
}
```

The example byte count is 64 + 12×8×6×28. All integers in the source are
little-endian. The first 64 bytes consist of:

- 8 ASCII magic bytes: `KDVOL001`.
- Three UINT32 dimensions (X,Y,Z).
- INT32 frame mark, exact INT32 FPS numerator and INT32 denominator.
- 32 raw SHA256 bytes of the canonical camera/grid/color descriptor:
  ASCII `KDVOL001/camera-grid-config` followed by a NUL byte, then UINT32
  width, height, camera slope shift, position shift and X,Y,Z dimensions;
  INT32 X,Y,Z origin ticks; UINT32 X,Y,Z cell ticks; UINT32 gamut index;
  native FLOAT reference white nits. All little-endian.

The payload has exactly X×Y×Z entries, x-fastest, then y, then z. Each has
seven native IEEE FLOAT32 little-endian coefficients:
`sigmaA, sigmaR, sigmaG, sigmaB, jR, jG, jB`. The four independent extinction
coefficients are nonnegative finite and at most 10000 per metre. The three
emission density coefficients are finite signed scene-linear radiance units
per metre in the declared common RGB basis. Zero extinction with nonzero
emission is a valid pure-emission cell. Fully zero coefficients produce no
deep record. No arbitrary embedded extra AOVs, state, compressed data or
trailing payload bytes are admitted.

## Camera and optical model

A camera ray at integer pixel indices `x,y` has origin (0,0,0) and
unnormalized camera-space direction
`((2*x+1-W)/2^camera_slope_shift,
(H-2*y-1)/2^camera_slope_shift, 1)`; positive camera Z points forward,
Y up, X right. Z and ZBack are **axial camera metres**, not Euclidean
distance. Grid edges are exactly the reviewed dyadic metre positions
`(origin_ticks + index*cell_ticks)/2^position_shift`. Bounds lie strictly
ahead of the origin. Exact rational slab crossings and half-open cell
ownership determine original intervals; all simultaneous boundary crossings
advance together and never create zero-length tangent records. For an
interval of camera-axial length ΔZ, physical ray length is
`s=ΔZ*sqrt(1+dx²+dy²)`.

For independent extinction σ per metre, native associated opacity is
`A=-expm1(-σ*s)`. For RGB coefficient j, emitted associated radiance is
`j*(-expm1(-σ*s))/σ`, or `j*s` in the zero-extinction limit. The general
A uses its own original σA, never an average or substitute for RGB
extinction. Each nonempty original interval writes actual native FLOAT
`A,AB,AG,AR,B,G,R,Z,ZBack`, sorted by axial depth, nonoverlapping, and
unoccluded by other materials. Standard `deepImageState=TIDY` is valid for
these generated encoded intervals. No camera projection is invented from
photographic footage, and no physical world transform is claimed by the
common centered EXR display-registration header. The exact calibrated
camera-local projection, grid geometry, source physical units, color, and
rational source clock are bound by the sealed configuration descriptor and
per-frame header. Downstream plates must be independently reviewed as
having these same camera-depth/raster/optical conventions.

Native depth endpoints use exact rational nearest-even FLOAT rounding;
adjacent cells share the same rounded boundary. A nonzero interval whose
endpoints collapse, an encoded depth span differing from its true exact
rational interval length by more than **1%**, a positive extinction whose
FLOAT opacity collapses to zero or one, or finite nonzero emitted radiance
outside native finite nonzero FLOAT representation is refused rather than
silently misrepresented. The span gate compares exact integer/rational
native and physical interval lengths rather than using a floating threshold.
Distinct rounded endpoints alone are not sufficient: the adversarial
geometric grazing interval 701923328/979 to 648866816/905 metres survives
rounding yet stretches from about 0.00115576 m to 0.0625 m (>54x), so it is
refused. This gate bounds relative homogeneous interval distribution
length distortion, not arbitrary geometry intersection error.
Optical integration uses the actual unrounded physical length and stable
binary64 exponential evaluation. Reopened native words match generated
words exactly; optical/depth storage error statistics are measured against
the engine's continuous binary64 calculation. These statistics are not a
proof of arbitrary post-split recomposition exactness or exact real-valued
transcendental evaluation.

## Verification and delivery

The field bytes consumed into memory are hashed as read, with canonical and
actual retained physical-file identity pins across the entire transaction.
Both the exact opened initial load and every actual final fingerprint
stream handle must match the original retained native file identity.
The same original field cannot masquerade via a distinct canonical hardlink.
The native EXR count and every channel word are hashed on generation and
independently reopened by the native deep reader. All original paths, actual
source bytes, physical identities, output EXRs, manifest and provenance are
reverified. Exact finite regular-file membership in the privately staged
directory is checked immediately before atomic no-clobber publication.
Grid dimensions 1–64, dyadic edge bounds, at most 1024×1024 pixels and 64
contiguous frames, aggregate ray visit/work/sample/encoded byte and memory
limits bound the profile. The raw native deep package is not an ordinary
editorial RGBA sequence; use a joint deep contribution render with reviewed
separately registered plates and optional opaque backing to obtain a
verified ordinary beauty sequence.

`tools/validation/deep_volume_reference.py` authors independent physical
coefficient fields and genuine external SDK geometry/holdout plates. Its
geometry oracle intersects the ray with every candidate Cartesian cell via
exact rational slab enumeration, not the native event traversal. It compares
every independent OpenEXR SDK decoded native count and all nine FLOAT
channels against 200-digit physical continuous emission/absorption and
exact rational nearest-even depth; separate encoded-record and continuous
physical joint optics quantify native quantization. OpenEXR Python 3.5.5
cannot expose the registered standard DeepImageState enum in its modern
deep-array reader. The proof checks the untouched original type/value
(TIDY), receipt SHA, native reopen and original header completeness using
the legacy SDK, then reads counts/all channel words through a temporary
SDK compatibility view omitting only that attribute and rebasing the
absolute chunk offsets. All other original attribute bytes and every
packed chunk byte must match, and the original SHA must remain unchanged.
The joint native route consumes the actual original TIDY EXRs, not this
temporary SDK compatibility view. The all-empty SDK channel enum is also
inferred from sample arrays rather than header pixel type; the proof
checks the complete original FLOAT chlist bytes and permits the SDK's
empty-type sentinel only if every sample array in that plane is empty. It includes alternate
codec, fully empty fields, exact finite physical depth collapse and surviving severe relative depth-span distortion, negative or
nonfinite coefficients, stale or wrong field configuration/clock, source
hardlink/symlink, and destination refusal cases.

`tools/validation/deep_volume_stock.py` uses actual licensed CC0 ocean
footage as a flat opaque backing, with independently authored moving 3D
emission/absorption fields plus native point surfaces front/inside/behind the
volume and a separate interval holdout. No captured stock depth or inferred
world geometry is claimed. It audits every native record, all complete
joint optical contribution planes and ordinary beauty words, continuous
physical difference, unchanged exterior pixels, native editorial replay
and project reload, and actual late same-stat source change, same-byte
physical source replacement, private stage member/word changes and
competing destination races.
