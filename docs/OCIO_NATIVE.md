# Native OCIO CPU API (review-only implementation)

This is an opt-in Rust/C++ CPU adapter to installed OpenColorIO 2. It does not
replace Kimo's defaults, output transform, Python ACES reference, renderer, or
project model. Configs are not called ACES-certified or production-validated.

## Build

Supply compatible OCIO 2 headers and a shared library, then build with:

```
OCIO_INCLUDE_DIR=/opt/ocio/include OCIO_LIB_DIR=/opt/ocio/lib \
LD_LIBRARY_PATH=/opt/ocio/lib cargo test -p kimo-core --features native-ocio \
  --test color_ocio_config
```

`OCIO_INCLUDE_DIR` contains `OpenColorIO/`. The headers and shared library must
match. Tested with OCIO 2.5.1 headers and the 2.5.1 wheel shared library on
Linux x86_64. No OCIO dependency is downloaded by the build. Default builds need no
OCIO headers/library, keep legacy effects unchanged, and fail closed on explicit
OCIO effects. The C++ adapter uses exception containment and RAII. `cc` is the
only new build dependency. Existing extension discovery stays intact.

## Configs, transforms and tools

`color::ocio_config::Config::from_text/from_file` loads a UTF-8 config of at most
4 MiB using the real OCIO parser. `colorspaces()` includes inactive spaces.
`views()` lists configured views attached to each concrete display, including
shared views. Virtual display templates are not enumerated. The library version is inspectable. No global current
config is set. Search paths/environment variable definitions are cleared in the
local config. Environment-independent display listing uses the all-displays API.

Self-contained configs may contain matrices, log transforms, embedded LUTs,
groups and built-ins supported by the installed OCIO version. External
`FileTransform`s are rejected throughout colorspaces, looks, named transforms,
and view transforms (including nested groups). This is deliberately narrower
than *every arbitrary config*: configs needing external LUT/CLF/CDL files or
context variables need a later asset allowlist/resolver. Native parser resource
use is not a process sandbox. The input cap and catalog/depth limits do not
prove safety against every malicious YAML/OCIO parser input.

`Config::processor(source, destination)` creates a persistent CPU processor.
It retains its own lifetime independently of the config. `Processor::apply`
works on straight/unassociated RGBA float frames, permits signed and HDR RGB,
checks shape/finiteness/alpha, preserves alpha, and is transactional on errors.
A processor marked no-op performs no pixel writes (including signed zero).
Optimized CPU approximations are disabled. Repeated results are deterministic
on the tested build, not promised bit-identical across OCIO versions, compiler
flags or CPU architectures. The RGB-only operation intentionally ignores alpha
terms in OCIO transforms.

Auto-registered tools: `inspect_ocio_config`, `transform_ocio_samples`. No files
are written by these tools. They do not select a project output display view.

## Per-effect working-domain declarations

The enum `WorkingDomain` has `Current`, `SceneLinear`, `DisplayReferred`.
`DomainProcessor::new(config, current, linear, display, domain)` resolves the
required space and compiles both transforms **before** effect evaluation.
`apply` automatically sandwiches the effect and returns to the current space.
Unknown effect kinds fail; mixing the legacy encoding wrapper fails.

The existing `effects::apply` dispatch recognizes an explicit effect string
contract, without model/schema changes:

```
"ocio_domain": "display-referred"   # or scene-linear/current
"ocio_config": "/path/to/config.ocio"
"ocio_working_space": "ACEScg"
"ocio_linear_space": "ACEScg"
"ocio_display_space": "My encoded display space"
```

These strings are declarations supplied by the caller, not inferred metadata.
The caller must ensure the actual incoming frame is in `ocio_working_space`.
There is no renderer-wide propagation or stale-project-domain detection.
Without declarations, all existing effects retain their current behavior.
No automatic classification of existing effect kinds is made. A display-space
sandwich is an invertible colorspace transform, **not** an ACES display-view
rendering operator or a guaranteed invertible tone map. Configured display
spaces that clip/gamut-map may lose information on the round trip.

For realtime/export integration, cache a `DomainProcessor` in the caller.
The string-dispatch convenience path reloads/recompiles per call and is not
performance-qualified. No MCP effect setter is included; existing generic effect string configuration
may be used. The separate forward display-view API below does not change this
invertible effect-domain sandwich.

## Proven tests

The small test config is authored here, not an Academy shipping config or a
complete ACES output config. Its reference domain is AP1 scene-linear. The
ACEScct space uses the installed OCIO built-in encoding curve. DisplayGamma2 is
synthetic and explicitly not an ACES ODT.

Published ACEScct Equation 1 from
https://docs.acescentral.com/encodings/acescct/ supplies independent expectations
for signed/toe/breakpoint/gray/white/HDR samples. Maximum allowed encoded error
is 2e-6; round-trip tolerance is 1e-5. Tests cover listing, repeated transforms,
processor lifetime, bit-exact no-op and alpha, malformed/oversize/NUL/nested
external-file rejection, bad inputs, effect sandwiches, error rollback, string
dispatch, missing native feature and tool registration. They do not prove an
ACES output view, the full ACES 2 suite, hostile-parser sandboxing, GPU output,
render-wide integration, throughput or industry parity.

An optional integration test loads the official built-in ACES2 CG config when
`KIMO_TEST_NATIVE_ACES_CONFIG` points to its serialized .ocio file. It checks
space/view discovery and ACEScg-to-ACEScct gray, not its output display views.


## Forward display-view CPU pipeline

`Config::display_processor(source, display, view)` compiles an OCIO
DisplayViewTransform in the forward direction with configured looks ENABLED.
This is the full pipeline defined by that config/view (including ACES output
rendering where the config defines it), not a source-to-display colorspace
sandwich. It reuses transactional RGB-only Processor application, preserves
alpha and may outlive Config. Wrong display/view combinations fail.

`transform_ocio_view_samples` takes config_path, source, display, view and flat
rgba (1..4096 samples). Signed/HDR floats are allowed; alpha0..1. It returns
unquantized transformed samples, no project changes. Arbitrary source/output
semantics remain caller-declared, not inferred from names.

`render_ocio_display_view` is an explicit SDR still-preview path. Required fields:
config_path, source, display, view, time, path (.png), output_encoding=sRGB_SDR.
The project must be managed AP1/D60 scene-linear (working_gamut3); source must
represent those pixels in the selected config. Caller explicitly declares the
view produces sRGB SDR, never PQ/HLG. It renders one frame, bypasses the configured
project output transform, applies the forward view and writes an 8-bit PNG.
Out-of-range pixel count is reported; PNG quantizes/clips0..1. The config remains
self-contained, with external FileTransforms rejected. No video export, GPU,
HDR image encoding, display calibration, global config changes or defaults.

Native library2.5.1 proof uses its official built-in
cg-config-v4.0.0_aces-v2.0_ocio-v2.5 serialized config, sourceACEScg,
display "sRGB - Display", view "ACES 2.0 - SDR 100 nits (Rec.709)".
The real-footage still is SDR-origin, explicitly decoded sRGB then converted to
AP1 by Kimo before the selected display-view transform. Actual pixels inspected.
A separate1280x720 declared-AP1 float fixture matches Python DisplayViewTransform
from the SAME OCIO library exactly (3,686,400 RGBA samples). That is API parity,
not an independent ACES implementation, full conformance suite or camera proof.
Configured-look inclusion and wrong names/input rollback are regression-tested.

## Pinned forward SDR view delivery (optional patched OCIO 2.5.2)

The legacy optional 2.5.1 unpinned view remains a compatibility/reference route.
The new explicitly selected production route requires exact patched OCIO 2.5.2
and matching build headers. Upstream 2.5.2 fixes a LUT parser security advisory
([release](https://github.com/AcademySoftwareFoundation/OpenColorIO/releases/tag/v2.5.2)).
Use only trusted self-contained config files. The native parser is not a sandbox.
OpenColorIO is BSD-3-Clause licensed; obtain matching headers/library from the
[official project](https://github.com/AcademySoftwareFoundation/OpenColorIO)
and the [official Python package](https://pypi.org/project/opencolorio/2.5.2/).
No new third-party binary or source is vendored by this patch.

Example `set_pinned_ocio_view_delivery` arguments for managed working gamut0
(Rec709 D65 scene-linear) with `reference_white=100` already configured:

```json
{"selection":{"config_path":"/project/view.ocio","source":"LinearRec709",
 "display":"Reference monitor","view":"Pinned sRGB example","input_gamut":0,
 "output_gamut":0,"output_transfer":1},"reference_white_nits":100}
```

Kimo hashes the exact UTF8 bytes loaded from a local regular .ocio (max 4MiB)
and validates the matching declared source names/gamut/reference white and forward
display/view processor. The pin is generated, never supplied by the setter.
Source/view encoding is caller-declared, not inferred from config labels or
footage. The source must be an exact listed non-data colorspace, not a
default-rule or role alias. No config search paths, context variables, external FileTransforms,
ambient optimization/view overrides or dynamic context resolution are allowed in
this narrow route. Rejecting these does not establish universal parser safety.
Config byte identity is distinct from the independent source media/effect
references in the project. Matching OCIO version, actual bytes and current
source declaration are checked whenever inspecting or rendering this route;
one immutable processor is used during a video export. The ordinary configured
output transformation and old unpinned selection remain unchanged. Existing
specialized fast/hybrid exports may reject projects with any OCIO delivery
selection; the ordinary high-bit renderer itself remains independent.

- `inspect_pinned_ocio_view_delivery`: readiness and exact pin; errors if stale
  or optional native runtime unavailable.
- `render_pinned_ocio_view_still`: encoded Rec709/sRGB RGBA16 PNG, same forward
  processor (including looks) as the explicit video route; does not apply
  configured project output or additional color finishing.
- `export_ocio_view_video`: FFV1 RGB16 MKV or HEVC10 MP4, actual Rec709/sRGB
  signaling (limited range Rec709 matrix for HEVC10; chroma subsampling is not
  lossless). Audio retained via native export mechanics. Native output outside
  nominal [0,1] (apart from a tiny floating roundoff tolerance) errors rather than
  clipping. Both routes also require full opaque coverage at 16-bit precision;
  the RGB-only movie encoder must not silently discard partial alpha.
  Still and master destinations are staged, so late invalid samples
  cannot replace an earlier valid deliverable. PNG contains encoded samples,
  not calibrated display metadata or HDR.
- `set_pinned_ocio_view_delivery {"clear":true}` removes an existing pinned
  selection only; ordinary configured high-bit rendering does not need clearing. Other settings may
  be edited; explicitly inspect/rebind if reference white or gamut changes.
  Scene-linear project required, no legacy decoder tone mapping or retagging,
  no simultaneous configured SDR display-finish profile or HLG display master;
  require native linear resampling with encoded FPS blending disabled, and
  refuse declared PQ display-light source clips in this scene-view route.
  Pinned stills must select exact delivered frame time, not subframe samples.
  Pinned video explicitly refuses surround-mix projects rather than silently
  using a separate stereo path; export their surround audio separately.

Pinned project files require schema18. Old readers must not silently apply a
different view. A new default build without native-ocio can load the declaration,
report unavailable and still use ordinary output; explicit pinned processing
fails closed. Old ordinary projects remain compatible.

Proof (requires installed *matching isolated* official 2.5.2 headers/shared
library and Python wheel; no auto downloads):

```
cargo test -p kimo-core --test pinned_ocio_view
OCIO_INCLUDE_DIR=/opt/ocio/include OCIO_LIB_DIR=/opt/ocio/lib \
LD_LIBRARY_PATH=/opt/ocio/lib cargo test -p kimo-core --features native-ocio --test pinned_ocio_view
python examples/pinned_ocio_view_proof.py /path/to/native-kimo-mcp NEW_OUT \
    --baseline /path/to/previous-kimo-mcp --default /path/to/default-kimo-mcp
```

Independent official PyOpenColorIO 2.5.2 forward CPU comparison, actual two
different native RGB16 frames, exact still/master parity, real HEVC10 tags,
same-size-and-mtime byte tamper rejection, stale source white, no external
FileTransform, late illegal RGB output prior-master preservation, no-profile
legacy identity, and older-reader schema refusal. This validates a reproducible
explicit output transform, not ACES certification, creative look quality, or
arbitrary external config completeness.

## Explicit pinned scene-to-display-linear Rec2020 → PQ signal

This additional opt-in native OCIO 2.5.2 route keeps the original schema18
Rec709/sRGB view unchanged. It does **not** accept a view that already outputs
PQ or infer HDR light from an arbitrary config's names. Use
`set_pinned_ocio_pq_view_delivery` with:

```json
{
  "selection": {
    "config_path": "/project/reviewed-view.ocio",
    "source": "SceneRec2020",
    "display": "Reference HDR signal",
    "view": "Pinned linear output",
    "input_gamut": 1,
    "output_gamut": 1,
    "output_transfer": 6
  },
  "reference_white_nits": 203,
  "pq_display_linear": {
    "output_space": "DisplayLinearRec2020",
    "display_linear_unit_nits": 400,
    "target_peak_nits": 1000
  }
}
```

- The caller declares the working source gamut/white and the **post-view**
  Rec2020 display-linear signal independently. The value 1.0 after the view
  represents `display_linear_unit_nits`, which need not equal the scene's
  `reference_white_nits`. The declared unit is 1..target peak nits; target
  peak is 100..10000 nits. These are explicit declarations, not measured
  mastering/display characteristics.
- The exact source must be a listed, non-data scene-reference colorspace
  with encoding `scene-linear`. The exact selected destination must be a
  listed, non-data display-reference colorspace with encoding
  `display-linear`, **no to/from-display-reference color transform**, and
  an explicit forward scene-to-display `ViewTransform`. Destination aliases,
  a scene-reference output, a second display encoding transform, and an
  already-encoded source/destination are refused. Configuration labels do
  not prove the physical gamut, units or creative mapping; that remains
  an author declaration and exact config SHA256 pin.
- The existing self-contained config and current scene-linear pipeline
  constraints remain: source white/gamut pin, no environmental lookup or
  external files, no decoder tone map/retag/encoded FPS blend, no declared
  display-light PQ input or HLG reference master, no configured SDR finish.
- Apply the immutable view including looks exactly once. Test each resulting
  RGB component in the declared physical range 0..target peak nits and reject
  excursions before encoding (only small floating roundoff tolerance).
  Encode native ST2084 from absolute light **once**, without another matrix,
  output view, project transfer, tone map, or gamut compression. Full
  opaque 16-bit coverage is required by the RGB-only deliverable.
- Existing `inspect_pinned_ocio_view_delivery`, `render_pinned_ocio_view_still`,
  and `export_ocio_view_video` select the stored pinned profile explicitly.
  `render_pinned_ocio_view_still` emits **signal** PNG16 codes, not an HDR
  display playback file. `export_ocio_view_video` supports full-range
  Rec2020/PQ RGB16 FFV1 MKV or limited-range Rec2020/PQ BT2020nc YUV42010
  HEVC MP4. Stereo audio follows the existing explicit export route.
- No automatic static mastering metadata: the unrelated ordinary project
  mastering display, MaxCLL and MaxFALL are not inherited. A caller-declared
  target peak is not a measured mastering report or HDR10 certification.
  No HLG, dynamic metadata, DV, ACES or calibrated-display claim in this
  path. Other project exports retain the existing ordinary pipeline.
- `set_pinned_ocio_view_delivery {"clear":true}` clears either explicit
  pinned profile. PQ pin/template persistence requires **schema19**; SDR
  pin alone remains schema18 and ordinary projects retain their previous
  schema. Readers without native OCIO may load valid declarations; only
  explicit view processing fails closed.

The authored `tests/data/pinned_rec2020_display_linear.ocio` fixture uses
an explicit noncommuting scene-to-display matrix and display-linear identity
output. `examples/pinned_ocio_pq_proof.py` evaluates it using independent
PyOpenColorIO 2.5.2 and the analytic matrix + ST2084 equations. It checks
exact still/FFV1 master signal bytes, HEVC10 tags and limited matrix sample,
absence of inherited mastering metadata, physical peak and opaque coverage,
stale config/white, refusal of double-encoding output and HLG, atomic late
failures, old-reader refusal and default/ordinary pixel parity. No external
assets are downloaded; the tiny charts are code-authored numerical fixtures.

```
cargo test -p kimo-core --test pinned_ocio_pq
cargo test -p kimo-core --features native-ocio --test pinned_ocio_pq
cargo test -p kimo-core --lib pinned_pq_units_peak_and_preflight_are_absolute
python examples/pinned_ocio_pq_proof.py /path/native-mcp NEW_OUT \
    --baseline /path/pre-PQ-schema18-mcp --default /path/default-schema19-mcp
```

The optional build requires the exact matching official OCIO2.5.2 runtime,
headers and Python module from the existing pinned view prerequisites.

### Pinned nominal BT.2100 reference HLG output (schema21)

`set_pinned_ocio_hlg_view_delivery` extends the exact same self-contained,
immutable OCIO2.5.2 view contract. It does **not** reinterpret an already
encoded HLG or PQ view as scene light. Separate caller declarations are
required: scene input gamut/reference white, and physical Rec2020
**display-linear** output space, nits represented by a unit of display
linear RGB (`display_linear_unit_nits`, 1..target peak) and zero-black
reference target (`target_peak_nits`, 400..2000). The unit is not inferred
from the source white, output name, or target monitor. Example:

```json
{"selection":{"config_path":"view.ocio","source":"SceneRec2020","display":"Reference HDR signal","view":"Pinned linear output","input_gamut":1,"output_gamut":1,"output_transfer":7},"reference_white_nits":203,"hlg_display_linear":{"output_space":"DisplayLinearRec2020","display_linear_unit_nits":400,"target_peak_nits":1000}}
```

A listed non-data scene-reference `scene-linear` source and an explicit
forward scene-to-display ViewTransform are required. Its exact listed
non-data display-reference destination must have encoding `display-linear`
and no to/from-reference transform. The config and source reference white
remain SHA256/version/identity pinned. Looks are included once. The
post-view display-light declaration is trusted only as an explicit contract;
a config name cannot prove a physical gamut or luminance calibration.

The view result is translated to absolute display Rec2020 nits. The
[ITU-R BT.2100-3](https://www.itu.int/rec/R-REC-BT.2100-3-202502-I/en)
Table 5 nominal reference display (Notes 5f/5i) is inverted: normalized
RGB display light `d = unit_nits * rgb / target_peak_nits`,
`Yd = dot(d,[0.2627,0.6780,0.0593])`, system gamma
`g = 1.2 + 0.42 log10(target_peak_nits/1000)`, and scene RGB
`s = d * Yd^((1-g)/g)` (black maps to black). Apply the HLG OETF once to
`s`. There is no second output view, gamut matrix, tone map, gamut
compression, ordinary project output transfer or inherited mastering data.
The exact whole-frame preflight refuses physical components outside the
nominal target and saturated highlights where inverse OOTF scene RGB
would exceed one, even when each physical display component is below the
peak. Only tiny floating roundoff tolerance is accepted; no hidden clipping
of headroom. Unlike the production/exchange excursions described in
BT.2100-3 Note 5h, this is a strict **nominal reference delivery** profile,
not a general extended-range HLG interchange path.

The existing explicit inspect, 16-bit signal PNG still and video routes
select the pinned profile. Video supports full-range RGB16
Rec2020/HLG FFV1 MKV and limited-range YUV42010 Rec2020/HLG BT2020 nonconstant
luminance HEVC MP4. Both require opaque 16-bit coverage and staged
transactional output; late invalid frames preserve an existing completed
master. The selected unit, target, system gamma and zero black are project
and receipt declarations. No measured mastering, black lift, adaptive
surround, headroom, calibrated playback, static mastering or dynamic
metadata claim. The PNG encodes signal samples rather than a calibrated
HDR preview. Ordinary project delivery is unchanged. Clear with the same
`set_pinned_ocio_view_delivery {"clear":true}`. A binding cannot be both
pinned PQ and pinned HLG.

HLG pin or literal HLG templates require schema21. A schema20 reader that
predates the feature refuses these saves; tempo-only schema20, pinned
PQ19, SDR18 and ordinary unchanged files retain their prior gates. A valid
HLG21 declaration can be loaded without the optional native feature, but
explicit view processing fails closed.

The original noncommuting matrix fixture is exercised independently using
analytic matrix and BT.2100 equations plus official PyOpenColorIO2.5.2.
The proof uses original tiny numerical charts: 1000- and 600-nit targets,
independent scene white203 and display units400/240, exact still/FFV1
master bytes, HEVC10 tag and limited Y sample, stale pin/destination
refusal, saturated inverse capacity and overpeak transactional refusal,
reopen parity, unchanged ordinary output and old/default-reader behavior.
The Rust numerical reference also covers 400 and 2000 nits. It is signal
validation, not a visual HDR fidelity or film mastering assessment.

```sh
cargo test -p kimo-core --test pinned_ocio_hlg
cargo test -p kimo-core --features native-ocio --test pinned_ocio_hlg
cargo test -p kimo-core --lib pinned_hlg_units_multipeak_luma_and_atomic_saturation_refusal
python examples/pinned_ocio_hlg_proof.py /path/native-mcp NEW_OUT \
    --baseline /path/pre-HLG-schema20-mcp --default /path/default-schema21-mcp
```

### Explicit per-export pinned PQ static HDR10 metadata

For a pinned PQ19 view with a known mastering display and separately
obtained content-light declaration, use `export_pinned_ocio_pq_hdr10`.
The existing `export_ocio_view_video` remains metadata-free for a pinned
view. This new **read-only export** does not modify the saved selection,
ordinary project's Mastering, any schema version or either still route.

```json
{
  "path": "master-hdr10.mp4",
  "crf": 16,
  "metadata": {
    "red": [0.68, 0.32],
    "green": [0.265, 0.69],
    "blue": [0.15, 0.06],
    "white": [0.3127, 0.329],
    "min_nits": 0.005,
    "max_nits": 1000,
    "max_cll": 1000,
    "max_fall": 400
  }
}
```

This is an example declaration, not measured mastering values. Caller
must supply the actual display primaries, white and luminance limits, and
separately supply nonzero MaxCLL and MaxFALL from their known content
measurement/declaration. These quantities are not inferred from the pin,
tone map, source header, or from the display peak. The display maximum
must equal the pinned PQ target peak after quantization to the static SEI
precision. Valid colors are quantized to 0.00002 xy and luminance to
0.0001 cd/m², then the quantized physical triangle, nonzero primary y,
white-inside-triangle and luminance range are checked again. The existing
ordinary project metadata route is unmodified.

The pinned OCIO2.5.2 view still produces explicitly declared Rec2020
display-linear values and the native inverse ST2084 EOTF once.
This operation only admits HEVC10 MP4, Rec2020/PQ limited-range BT2020nc
YUV42010, opaque output and existing stereo audio. SDR, reference HLG,
legacy or unbound view, incompatible scene declarations, stale pinned
config/white, implicit output finish, or surround delivery are refused.
The encoder receives the explicit static mastering and content light SEI
fields; no inherited ordinary project metadata, dynamic metadata, Dolby
Vision, or additional tone mapping is applied. See
[official x265 options](https://x265.readthedocs.io/en/master/cli.html)
and [FFmpeg mastering display metadata](https://ffmpeg.org/doxygen/trunk/structAVMasteringDisplayMetadata.html).

The complete video and optional audio mux are written into the existing
transactional stage. Before any replacement of the requested output, a
forced local MP4 demuxer verifies video codec, high-bit sampling, dimensions
and all color tags; a bounded first-32-packet decode verifies each returned
frame's pixel format, dimensions and color tags, plus both mastering
display and content light SEI on the **first decoded video frame**.
Exact rational comparison accepts equivalent representations of the
quantized values; malformed side-data structures, duplicate or changed
fields, differing decoded-frame tags and missing first-frame SEI refuse. Metadata on subsequent decoded frames in the bounded interval,
if present, must agree. This checks actual published-intent bytes, not
only encoder options; it is not an all-frame decoding/conformance scan.
The receipt records the actual decoder-reported tags and SEI, exact
quantized expected values and the limited verification scope. Any
verification failure leaves an existing completed output untouched and
does not publish a new file.

```sh
cargo test -p kimo-core --lib pinned_mastering_
cargo test -p kimo-core --test pinned_ocio_hdr10
cargo test -p kimo-core --features native-ocio --test pinned_ocio_hdr10
python examples/pinned_ocio_hdr10_proof.py /path/native-mcp NEW_OUT \
    --baseline /path/previous-native-mcp --default /path/default-mcp
```

The proof uses the same original independent matrix/PQ fixture, two tiny
frames and an original non-musical PCM pulse to exercise actual audio
mux. It independently reads stream tags and exact SEI rationals from the
completed file, checks metadata-free ordinary pinned export, unchanged
schema19 and stills, and invalid/stale/late-frame transaction refusal.
Synthetic probe tests deliberately reject missing, wrong, duplicated or
malformed decoded metadata and verify that failed staging preserves the
prior destination. Metadata is caller-declared signal information, not
measured MaxCLL/FALL, calibrated HDR viewing or blanket HDR10 certification.
