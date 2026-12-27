# Verified multi-backing element extraction

`multi_backing_extract` is an editable Kimo scene-linear graph node for
**controlled multiple-capture or multiple-render backing variation**. It
solves a per-pixel optical affine model

```
C_j = P + tau * B_j                  scalar transmission / standard matte
C_j = P + tau_rgb ⊙ B_j              diagonal working-RGB transmission
```

where `C_j` is the actual opaque composite capture, `B_j` the corresponding
actual clean backing, `P` the associated foreground contribution independent
of the backing, and `tau` the transmitted fraction. The foreground, geometry,
exposure and lighting must be unchanged across captures; backing samples must
be registered in the same current scene-linear working RGB raster. A
chromatic diagonal model is only valid in the explicitly chosen working RGB
basis. It does not model cross-channel mixing, reflection of a changed
backing, spatial refraction, moving subjects, spill-changing illumination,
or arbitrary single-shot transparency. No generated pixels or inferred
backing are used. Distinct named timeline clip bindings and per-pixel backing
contrast prevent accidental identical role wiring, but do not establish that
the caller's captures are physically independent or accurately registered.
The node validates the actual rendered working frames, not an original-file
hash lock. Register/conform and review real originals upstream.

## Binding and output contract

Use `add_vfx_graph` on an ordinary picture layer with a separate named
`input` for each backing/capture. Bind each to a different actual clip in
`clip_inputs`; never synthesize a missing input inside the graph. Set
`hide_inputs:true` if showing the isolated extracted result. The clip's
full span is processed with static graph mix 1; unlike older creative graph
effects, no fade/ramped mix is admitted. Compose/grade the node's result in
subsequent graph nodes or layers as needed. All input rasters are actual
exactly opaque finite RGBA in the same current scene-linear project canvas.
No resize, clamping or re-normalization in this node. Disable legacy
`hdr_tonemap`, `color_tag_sanity`, `frame_blend_conform`, `adaptive_denoise`;
reference-display mastering and graph color-domain wrappers are refused.

Required direct graph input ports: `capture0`, `backing0`, `capture1`,
`backing1`, `heldout_capture`, `heldout_backing`. Optionally provide **both**
`capture2`, `backing2` for a redundant third training pair. The heldout pair
must be independently reviewed, never used to fit the model. `target` is a
separate opaque backing for output `composite`, required exactly in that
mode. All input node IDs and actual bound clip IDs for this node must be
distinct. Declared clip-reference, nested-source, parent, and live property
link dependency closures cannot cross between training and heldout roles;
arbitrary live expression scripts on role inputs/dependencies must be baked
first. A linked track-matte input is refused instead of reading the isolated
pre-track-matte image. The graph effect cannot use an effect-level
`mask_layer`; intentional downstream graph/layer masking remains available.
Ordinary graph inputs are sampled at the actual timeline time;
if a required capture is outside its span, missing or transparent, refuse.
A removed input is not silently substituted; remove or rebind the graph
before deleting required inputs. Example node (named input nodes and actual
clip IDs supplied separately):

```json
{"id":"extract","type":"multi_backing_extract",
 "inputs":{"capture0":"c0","backing0":"b0","capture1":"c1","backing1":"b1",
           "heldout_capture":"ch","heldout_backing":"bh","target":"target"},
 "params":{"model":"chromatic","output":"composite",
           "min_training_span":0.15,"min_holdout_separation":0.15,
           "max_training_residual":0.00001,"max_holdout_residual":0.00001}}
```

- `model:"scalar"`, `output:"matte"`: opaque grayscale alpha `1-tau`.
- `model:"scalar"`, `output:"cutout"`: reusable **straight** foreground
  `F=P/A` with `A=1-tau`. On a transparent native export the resulting
  associated RGB is `P`. Specify `min_positive_alpha` to refuse ill-conditioned
  tiny positive alpha rather than invent edge color. Exactly clear pixels
  have zero RGBA. Zero alpha with nonzero associated foreground is physically
  incompatible with ordinary RGBA and is refused for every scalar output.
- `output:"composite"`: opaque straight RGB `P+tau⊙B_new` in either model,
  not an arbitrary foreground-over with a fake scalar alpha. Fully transparent
  zero-contribution channels copy their actual target sample exactly.
- `output:"transmittance"`: opaque diagnostic numeric RGB tau, repeated
  scalar if applicable. Do not apply image display/grade transforms to raw
  transport data for numeric interchange.
- `output:"associated_foreground"`: opaque diagnostic numeric RGB `P`, not
  a straight foreground or scalar coverage. In chromatic mode a nonzero P
  can coexist with one/full channel transmission, as in an additive element.
  Chromatic mode explicitly rejects scalar matte and RGBA cutout. Its
  transmittance and P can be exported separately for calibrated flat transport.

## Admission and accuracy

At each pixel, training backing span must exceed a reviewed `min_training_span`:
maximum pairwise Euclidean RGB distance for scalar, range of each channel for
chromatic. The heldout backing must be separated from **every** training
backing by `min_holdout_separation` (Euclidean RGB or per-channel absolute).
These are data identifiability and independent validation gates; even a
transparent exterior does not bypass them.

Compute means over training only; regress the centered capture variation
against centered backing variation using f64 covariance/variance. Scalar
uses one shared slope from the sum over channels; chromatic uses three
independent slopes. Exact training endpoints (capture matches backing bits,
or captures are all identical) take exact clear/opaque coefficients; chromatic
can identify endpoint channels independently. The heldout capture never
chooses endpoints, slopes, intercepts, model or quantization. Any slope
outside [0,1] is explicitly refused, not clamped. Signed working RGB and HDR
are preserved. For every training pair **and** the heldout pair check the
maximum absolute channel residual against independent caller-reviewed gates,
using both the fitted f64 equation and the actual published FLOAT32 model.
For straight scalar cutout also check the actual native managed-linear
Porter-Duff source-over FLOAT32 arithmetic against the opaque captures. Finite
output and physical scalar zero-coverage checks apply, and a single failed
pixel refuses the whole frame with its coordinate/role. No silent edge
replacement, fabricated matte, fallback keyer, occlusion fill or relaxed
threshold. Exact unmodified target pixels are returned where training and
heldout captures match their original backings. Snapshot math is not a
claim all physically possible scenes fit this optical profile.

Explicit static numeric gates: `min_training_span`, `min_holdout_separation`
1e-4..64; `max_training_residual`, `max_holdout_residual` 1e-7..0.1 absolute
scene-linear units; scalar cutout `min_positive_alpha` 1e-6..0.05. No defaults
for optical review thresholds. Full frame max 8,388,608 pixels and session
memory/pixel limits; finite signed RGB magnitude ≤1e6 per input sample.
Pixel-local regression is O(pixels × pairs), no whole-image covariance or
extra full-frame coefficient storage. It is a distinct reader-schema 22
feature including stored/nested graphs and literal template/hook data. A
project with this feature must not claim a lower schema, and invalid
color-domain/graph wrappers and adjustment/transition hosts refuse.

## Independent native real-stock proof

`python3 tools/validation/multi_backing_stock_proof.py KIMO_MCP STOCK_DIR NEW_OUT`
requires FFmpeg, NumPy, Pillow and official OpenEXR SDK. `STOCK_DIR` contains
the reviewed original CC0 `speedboat.webm` and `mthood.webm`; both exact SHA1
and SHA256 are required. The independently decoded SDR stock textures have
explicit authored sRGB-to-linear interpretation, not measured camera
radiometry. A controlled irregular soft oval/wisp shape and HDR foreground
texture are authored on three clean backing variants plus separate heldout;
a separate diagonal RGB transport element contains no displaced backdrop
sampling. Native graph extraction generates actual full-float matte,
associated transparent cutout, P diagnostic, RGB transmission, and novel
stock recomposites. All complete RGBA pixels are compared against independent
known coefficients; clear exterior exact. Native direct still renders of
target and selected captures compare to exact authored FLOAT words. A
small heldout-only perturbation leaves fit output bit-identical, two-pair
admission is checked, and independent bad captured/backing/opacity/model/
role cases refuse without publishing output. `comparison.png` shows actual
native graph outputs and the authored inputs; do not infer real captured
set geometry, natural transparency, optical refraction or universal keying
quality from this controlled fixture.
