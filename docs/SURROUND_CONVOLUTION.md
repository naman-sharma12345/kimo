# Pinned native multichannel room convolution

The authored 5.1 graph now supports long causal impulse-response inserts
on a route, submix, or the final master. This is actual linear convolution,
not a short synthetic reverberator, a stereo downmix, or the existing
129-tap symmetric FIR. Use your own recorded/exported impulse-response
WAVE file:

1. `import_media {path:"my-room-ir.wav"}` registers the IR as an ordinary
   project asset. Do **not** put the IR itself on the timeline.
2. `inspect_surround_ir {asset_id:"asset7"}` validates the native WAVE,
   reports sample-frame length, layout and measured nonzero onset/peaks,
   and returns a ready-to-author insert with the SHA256 of the exact file.
3. Add that insert to the chosen stage in `set_surround_mix`:

```json
{
  "kind": "convolution",
  "asset_id": "asset7",
  "sha256": "<exact lowercase SHA256 returned by inspect_surround_ir>",
  "wet": 0.35,
  "wet_gain_db": -3,
  "anchor_sample": 0
}
```

- **Mono**: the exact same IR is convolved independently with every
  speaker. The relative spatial mix is kept. **5.1(side)**: six separate
  diagonal kernels correspond exactly to FL, FR, FC, LFE, SL, SR; requires
  the source WAVEFORMATEXTENSIBLE 0x60f channel mask. No cross-speaker
  matrix convolution or artificial LFE filtering is applied.
- PCM16/24/32 or float32 RIFF/WAVE, native 48,000 Hz only, 1 to 384,000
  sample frames (8 seconds). Nonfinite float, ambiguous layouts, invalid
  chunks/rates or unsupported encoding are rejected. Coefficients are
  preserved as authored; no file resampling, normalization, guessing or
  onset trimming. Finite float overs are accepted.
- Dry gain = 1 - wet. Wet gain = wet × 10^(wet_gain_db/20), with wet in
  0..1 and gain dB in -96..24. `wet:0` is a bit-exact dry bypass.
- Explicit `anchor_sample` selects where the IR is aligned: output sample
  n receives the convolution result at n + anchor_sample. Default zero
  preserves measured acoustic delay, predelay and phase. An explicitly
  aligned unit IR with unity wet gain is bit-exact. No anchor is inferred
  from the nonzero onset or a peak.
- Processing includes the complete programme, then selects the requested
  output crop. It has no crop reset, circular wrap or block latency. An
  IR's tail can continue through the programme's silence. It **does not
  extend programme duration**: extend your timeline to retain more of a
  tail beyond its existing endpoint. Outside the programme input is
  exactly zero. Explicit alignment may use subsequent programme samples.
- Ordered insert stage/fader/send/detector/limiter processing is unchanged.
  Native surround print and the existing stem taps receive the same signal;
  legacy stereo mix has separate semantics.

## Implementation and safeguards

Uses existing rustfft f64 FFTs, Hermitian kernel spectra, overlap-add with
N >= 2M and hop N-M+1 (M = exact IR sample count). Long asymmetric
kernels retain phase and each valid sample's linear convolution, unlike a
short linear-phase FIR or frequency-magnitude approximation. Each
channel is processed independently; only one working FFT is live. The
resource reservation includes transforms/plans/scratch, IR spectra,
multichannel block and overlap. Memory depends on IR size, not programme
duration. Programme intermediate buses remain existing disk-backed
float32 spools. The graph supports at most sixteen convolution inserts
and at most eight ordered inserts per stage. Cancellation is checked
during bounded file reads, PCM decoding, transform blocks, and writes,
and existing staged export publication retains the previous output on
failure.

At graph authoring every IR reference must be a registered asset, each
exact WAVE SHA256 must match the authored pin, and the anchor must fall
within its actual sample count. On render it reads the same resolved
asset path and hashes the actual decoded file bytes, not size/mtime or
an asset metadata hash. A replaced/missing IR fails closed. Normal
project dependency/relink/collect tools retain the registered asset;
relinking to identical bytes is permitted. A new IR is an explicit
inspect/re-author operation, not an implicit project change.

This insert requires **saved-project schema 11** so earlier readers
cannot silently omit room processing.

Proof: production DSP is compared with an independent time-domain
scalar convolution on dense mono and long asymmetric diagonal kernels,
including overlap boundaries, programme end, nonzero anchor, wet/dry
mix, exact unit/bypass, malformed WAVE and memory preflight. The
integrated MCP fixture exports native float taps and actual PCM24
master with synthetic test impulses, checks an independent sparse sum,
exact crop/reload, and refuses a same-size/same-mtime IR mutation without
replacing an existing export.
