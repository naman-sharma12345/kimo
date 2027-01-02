# Reviewed calibrated multi-exposure HDR plate reconstruction

`reconstruct_verified_hdr_bracket_sequence` recovers **observed**
scene-linear detail from independently reviewed exposure brackets. It is
not an HDR look, a tone-mapping curve, a learned highlight synthesizer or
a guess at missing scene content. Long exposures can have clipped
highlights or shadows, while shorter/differently exposed reviewed
measurements retain actual detail. The native reconstruction uses
only sufficiently resolved recorded samples, independently tests the
result against a withheld exposure, and produces ordinary signed/HDR
FLOAT32 pictures.

## Explicitly reviewed input registration

Supply:

- `training`: three or four independently reviewed exposures. Each role
  has explicit positive linear scene-to-capture `gain`, a
  `capture` package and its own separate binary `visibility` package.
- `heldout`: completely separate exposure gain, actual capture and
  reviewed visibility. It must never contribute to the fitted radiance.
- `base`: the existing scene-linear plate to preserve outside repair.
- `repair_region`: exact binary grayscale opaque mask, one frame per
  matching base source frame. Value 1 reconstructs the sample; value 0
  protects the actual base words.

Each package declaration is an absolute directory and the lowercase
SHA256 of its exact `kimo.verified-exr-sequence.1` manifest. Every role
has its own distinct actual canonical directory. The actual decoded
exposure pictures must also have distinct word identities, not copied
captures under another file name. Visibility masks can legitimately
contain identical data but must be explicit separately reviewed role
packages. All roles share exact raster geometry, ordered frame
numbers, rational rate, scene-linear gamut and reference white, with
opaque straight/explicitly declared associated FLOAT32 RGBA storage.
The masks must be exactly RGB=(0,0,0) or (1,1,1), A=1. There is no
automatic resampling, inferred alignment, motion tracking, exposure
normalization, occlusion guess, or threshold selection.

The operator must establish a genuinely registered exposure series,
controlled response and radiometric scale. This may be a locked-off
bracket or previously aligned independent capture, not arbitrary
moving asynchronously exposed footage. Visibility is reviewed upstream:
a zero training mask excludes an occluder/invalid donor sample, and
does not allow invented image content. Independently withheld samples
must remain visibly valid wherever reconstruction or collar is checked.
Identical dimensions/clock and finite residual agreement cannot prove
physical capture independence or actual geometrical alignment by themselves.

## Calibrated response and censored measurements

For each channel declare `black`, `floor`, and `ceiling` vectors,
with finite **exactly FLOAT32-representable** input values in [-16,16],
strictly floor < black < ceiling. Values are measured/declared code
response offsets and clipping endpoints of a known linear camera
profile, not fitted nonlinear sensor response. Exposure gain is
explicit 1/256..64. All gains, including heldout, must differ
by at least a factor 1.125 in sorted order.

```
capture_i = clip(black + gain_i * R, floor, ceiling)
R = Σ gain_i * (capture_i - black) / Σ gain_i²
```

The regression sums include only independently reviewed **visible,
strictly unsaturated** training observations. Every reconstructed RGB
channel needs at least two separated such observations, even if one
exposure alone could estimate it. The engine checks every actual capture
RGB word against the declared endpoint interval before fitting (even
where a mask excludes fitting). An observed exact floor/ceiling is
censored: it can prove an inequality about exposure response but never
chooses or fills a lost-valued sample. A visible non-endpoint sample
inside the explicit guard band is ambiguous and refuses, not quietly
reclassified or used as evidence. The same rules apply in the protected
collar where partial repair meets the base.

For all visible training samples validate the declared clipped response
against the actual recorded words for both f64 fitted and actual encoded
FLOAT32 output radiance. For each censored observation also verify its
unclipped prediction satisfies the associated inequality within the
reviewed capture error. For every unsaturated observation verify direct
capture residual **and** normalized radiance residual (divide by its
actual exposure gain). The independent heldout must be visible and
strictly interior for every reconstructed channel; check its actual
response the same way. The heldout never chooses coefficients, extrapolates,
substitutes a donor or repairs a fit.

Bound each used unsaturated observation's half-ULP stored-FLOAT32
measurement spacing divided by its actual gain, including independent
heldout. Also bound the weighted least-squares rounding propagation
plus final FLOAT32 output encoding discrepancy; both must meet the
explicit radiance-rounding gate. This prevents a very short/underresolved
exposure from masquerading as genuine independent evidence even if
a pooled estimate from other exposures is precise. These arithmetic
bounds apply to the declared exact gain and black values and stored
finite observations; they are not a sensor photon-noise, calibration
error or physical uncertainty certificate. No exposure-weighted
prior, painted fallback, interpolation, or uncertain shoulder estimation.

## Protection and explicit gates

For every repaired sample use the resulting encoded FLOAT32 radiance.
Every protected base pixel remains word-exact, including original signed
zero, negative values and HDR values. The one-pixel 8-connected protected
collar around a partial repair is independently reconstructed and
compared to its original base; a mismatch refuses the whole sequence
rather than hiding a seam. Collar pixels are not edited or used to fit.
Full-frame repair has no protected collar. An entirely inactive repair
sequence refuses rather than pretending to recover detail.

Required explicit numerical gates (absolute scene/capture units):

- `min_interior_margin`: 1e-6..0.1, strictly greater than twice the
  declared capture residual gate, and supported by the response range.
- `max_capture_residual`: 1e-7..0.02.
- `max_radiance_residual`: 1e-6..0.2, independently checks short
  exposure amplification.
- `max_rounding_radiance_bound`: 1e-8..0.01, no greater than the
  radiance residual gate.
- `max_collar_residual`: 0..0.1.

Metrics count actual upper/lower censored channels that are reconstructed
using independent interior data, not "recovered" clipped values guessed
from a single exposure. Counts report interior/excluded/clipped
training observations per role on repaired pixels, minimum interior
support and gain span, all residual maxima, per-observation and fit
rounding bounds, and original protected collar agreement.

## Ordinary atomic verified output

Every source uses the existing bounded reviewed private snapshot
decoder. Actual original digests and manifest are verified before
processing and after every complete staged EXR has been written/reopened
at the final commit boundary. The new output directory must not exist.
The whole package either publishes verified, opaque straight scene-linear
FLOAT32 EXRs with the original exact frame clock and working registration,
or abandons staging; no project or existing source/output is modified.
No display clipping or tone mapping. The result may be reingested with
`ingest_verified_exr_sequence`.

Bounds: 1..16 matched frames, 1..4096 raster axes and at most 8,388,608
output pixels, at most 12 simultaneously reviewed picture roles,
192 million total decoded role-pixel visits subject to session limits,
eight GiB aggregate encoded original bytes, explicit retained raster
memory check and cancellation. Work is O(capture-role pixels), with
no image-wide dense mapping or temporal motion inference. Inputs and
recovered radiance are finite signed/HDR within a bounded magnitude.
The strict controlled-exposure renderer does not recover samples that
were saturated in every measured exposure.

## Independent real-stock reproduction

`python3 tools/validation/verified_hdr_bracket_stock_proof.py KIMO_MCP STOCK_DIR NEW_OUT`

Requires NumPy, Pillow, ffmpeg, official OpenEXR Python SDK and reviewed
CC0 speedboat and Mount Hood originals. Independently authored controlled
HDR radiometric derivatives use actual decoded licensed texture, with
known signed and HDR signals. Four actual SDK exposure files per frame
are independently generated and clipped at declared endpoints; the
nominal base really loses highlights/shadow values. Another gain and
capture are withheld. Authored moving foreground occlusion corrupts
one actual donor but explicit reviewed visibility permits the other
valid independent observations. The direct known scene radiance, not a
reimplementation of the fitted least squares, is the full-word output
oracle; the original protected base supplies all outside words. Both
upper/lower clipping counts and excluded evidence are checked
independently. A separate changed independent heldout exposure must
produce the identical native result.

Explicit negative cases exercise source digest/role and capture aliasing,
incorrect frame clock, unknown/ambiguous response and gain, out-of-range
captured samples, an unmasked actual foreground obstruction, false
clipping, insufficient unsaturated support, invisible/saturated/wrong
heldout, underresolved training and independent heldout rounding,
protected collar mismatch, late invalid region/alpha, same-stat source
substitution and occupied destination. The rendered panel shows the
actual nominal clipping, native reconstruction and known independent
radiometric control, using the same display-only rolloff. It is not
a physically photographed calibrated HDR acquisition claim; the controlled
capture fixture establishes the declared algorithmic result.

**Measured integrated native checkpoint `9bdbfabf7802`**
([portable source and measured result evidence](assets/verified-hdr-bracket-proof-9bdbfabf.json)).
Official OpenEXR 3.5.5 reopened three complete native stock picture
frames. All 184,320/184,320 output FLOAT32 words matched the independently
known scene and protected base exactly. The engine recovered 17,666
actual upper-censored and 2,016 lower-censored RGB channels from at least
two independently reviewed separated visible unsaturated recordings.
All 11,520 protected pixels remained exact, including 1,356 separately
checked surrounding collar pixels. Both training and independent heldout
response errors were zero for the dyadic controlled fixture, maximum
fitted radiance rounding bound 2.8611e-7. A different independently
authored heldout exposure produced the identical complete output.
Twenty-two invalid requests refused without partial destination or
project change; all three native outputs reimported as verified originals.

![Native HDR reconstruction versus actually clipped nominal and independent known scene.](assets/verified-hdr-bracket-stock-w35.png)

**Larger measured study on the same integrated native executable**:
`python3 tools/validation/verified_hdr_bracket_mountain_study.py KIMO_MCP STOCK_DIR NEW_OUT`.
The actual licensed Mount Hood texture was independently authored into
a controlled 960×540 HDR scene derivative with genuine *recorded*
clipping in its nominal-exposure EXR. The shorter reviewed captures
retain the missing mountain/sky detail. All 2,073,600/2,073,600 complete
native output FLOAT32 words matched the independent known radiance
and protected base. Recovered 410,479 upper-censored RGB channels,
with 80,864 protected pixels bit-exact; peak actual scene-linear
radiance 6.1201171875. The PNG comparison uses the same -3-stop
display exposure for both pictures, with exact 2x detail crops.

![Actual native recovered mountain detail from reviewed shorter exposures, not inferred from the clipped picture.](assets/verified-hdr-mountain-study-w35.png)
