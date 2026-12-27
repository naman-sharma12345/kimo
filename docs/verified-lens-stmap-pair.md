# Verified bidirectional calibrated lens STMap turnover

The existing `export_st_map`, `lens_undistort` and `lens_redistort`
retain their historical arithmetic. The new stricter
`export_verified_lens_stmap_pair` exports both directions of the same
static Brown-Conrady lens in a single reviewed native raw-map directory.
Unlike a fixed-iteration inverse, it refuses a profile without a
continuous nonfolding/inverse-existence certificate or a pixel with
inadequate inverse residual/encoded roundtrip accuracy.

Example with reviewed explicit lens parameters at the exact output grid:

```json
{"dest_dir":"/absolute/new/lens-pair","width":320,"height":180,
 "lens":{"focal_px":240,"cx_px":155,"cy_px":93,
         "k1":-0.08,"k2":0.015,"p1":0.008,"p2":-0.006},
 "certified_radius":1.3,"max_roundtrip_px":0.001}
```

`cx_px,cy_px` are **pixel** coordinates (top-left raster origin), not
fractions. Alternatively provide `saved_calibration:{clip_id,effect_id}`
instead of `lens`, referring to a static persistent calibrated lens
effect of the same registered aspect. This snapshots its actual scaled
coefficients; the original attachment SHA is historical provenance, not
a fresh physical lens measurement. Explicit and saved routes cannot be
combined. No implicit latest solve or animated lens.

The caller must provide a genuinely calibrated normalized disk radius R
(in focal-length units). Do not increase R merely to get an extrapolated
map accepted. For Brown-Conrady normalized ideal point p, write
F(p) = s(|p|²)p + 2(t·p)p + t|p|², with s(u)=1+k1u+k2u² and
t=(p2,p1). Its Jacobian is symmetric. The radial part has eigenvalues
s(u) and 1+3k1u+5k2u²; compute their minimum over 0≤u≤R² using the actual
quadratic endpoints and extrema. The tangential Hessian spectral norm
is bounded by 6R|t|. With a conservative arithmetic allowance, the
combined lower eigenvalue must be at least 0.05 everywhere in the
disk. The lens is then strongly monotone and injective there. The
minimum outward component at radius R is
R*s(R²)-3R²|t|, which must exceed the farthest normalized distorted
raster corner. That supplies an interior unique inverse for every
requested distorted center, not just endpoint/Jacobian samples.

The inverse uses safeguarded f64 Newton line search inside the reviewed
disk, with residual-based error bound from strong monotonicity and
arithmetic allowance. Budget exhaustion, ambiguous folds or insufficient
boundary coverage refuse. Export maps:
- `undistort.exr`: ideal output center → distorted source position F(p).
- `redistort.exr`: distorted output center → unique ideal source inverse.

Both are raw FLOAT32, full zero-origin display/data windows, square
pixels, lossless, R=S=source_x/width, G=T=1-source_y/height, B=0,
A=binary validity. No color profile, transfer, alpha association or
output transform. Invalid coordinates remain finite signed/raw, are not
clamped, and A=0 unless **both** analytic and encoded consumer coordinates
lie in the fully supported pixel-center raster. Valid samples are
checked by actual consumer coordinate conversion and an independent-
direction analytic roundtrip bound. This certifies map coordinates,
not that resampling an image twice preserves its original samples.

The manifest records exact lens, continuous certificate, actual per-map
validity counts and encoded error bounds, file lengths and full SHA256
digests. Before atomic no-replace publication, both files reopen through
the actual native raw STMap parser and every S/T/A word is checked.
Windows/Linux existing parent directory, new bundle only. No user files
or prior output are replaced.

When receiving a copied/relocated bundle, run
`verify_lens_stmap_pair {directory,expect_manifest_sha256}` with the
exact reviewed manifest digest. It validates canonical pair roles,
no symlink files, strict one-part raw registration and full byte hashes
without metadata cache, recertifies the continuous mapping and
recomputes every native FLOAT coordinate and validity word and verifies the reserved B=0 lane. Both file digests are rechecked at completion; this is not a lock against future file edits. Near a
floating rounding boundary, a different platform's arithmetic may
fail this exact-bit recheck rather than silently lowering the gate.

For native picture application, use the appropriate EXR with the
existing `attach_st_map` and **validity_channel:"A"**, on an exactly
matching registered canvas. The certified pair/verify command is a
read-only turnover contract; the legacy STMap effect's independent
stat-based caching/ordinary path references are unchanged. Reverify
the bundle before use or after relocation; this does not claim newly
persisted per-render hash pinning of an attached legacy effect.

Bounds: 8,388,608 pixels per direction, 16,384 per axis, normalized
radius 0.01..8, 0.0001..0.1 pixel encoded roundtrip limit, finite
explicit focal≥1 and bounded coefficients, bounded Newton and
line searches and session/process memory. This is a two-radial/two-
tangential Brown-Conrady profile, not automatic lens calibration,
anamorphic/fisheye models, rolling shutter, chromatic aberration,
breathing/zoom, or overscan outside the explicitly reviewed domain.

For optical-map turnover evidence on actual real CC0 stock, run
`python3 tools/validation/verified_lens_stock_proof.py KIMO_MCP SPEEDBOAT_WEBM NEW_OUT`
with official OpenEXR SDK, NumPy, Pillow and FFmpeg. The driver uses the
verified original stock SHA1 and lossless RGB16 derivative; a deliberately
authored static lens is independently evaluated by vectorized
finite-difference inverse solving. It checks every raw FLOAT ST/validity
sample and every actual native warped RGBA pixel against an independent
associated bilinear oracle, both directions, using actual associated transparent full-float sequence
exports with explicit invalid coverage (ordinary still rendering starts
on opaque black). The proof also exercises occupied destination, folded lens,
insufficient certified domain, bad manifest digest and same-length tampered
map refusal; the exact relocated copy is accepted before tampering. No natural camera calibration claim.
