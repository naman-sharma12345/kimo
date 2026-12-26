# Phase-linear complementary multiband dynamics

The authored native 5.1 graph can split a route, named submix or master
into two, three or four frequency bands and process each with its own
linked compressor and gain. Unlike adding independently designed
bandpass filters, the crossover bank is mathematically complementary:
adjacent lowpasses form difference bands and the last high band is the
original signal minus the last lowpass. Its neutral sum is the original
sample, not a phase-rotated all-pass crossover. The whole bank is
centered and compensated for its exact integer delay.

```json
{
  "kind": "multiband",
  "crossovers_hz": [120, 2500],
  "taps": 4097,
  "speakers": ["FL", "FR", "FC", "SL", "SR"],
  "bands": [
    {
      "compressor": {
        "threshold_db": -26,
        "ratio": 3,
        "knee_db": 3,
        "detector": "rms",
        "detector_speakers": ["FL", "FR", "FC"],
        "rms_ms": 12,
        "attack_ms": 15,
        "release_ms": 120,
        "lookahead_ms": 2
      }
    },
    {},
    {"gain_db": -1.5}
  ]
}
```

Add to an ordered stage in `set_surround_mix`. The number of bands
must equal the number of crossover frequencies plus one, in
low-to-high order. An empty band object is unity. Each band may
independently specify `compressor`, post-compressor `gain_db` in
-96..24, or `mute:true`. To inspect one band's signal, temporarily
mute the other bands. Speakers default to all six; any speaker not
selected is copied through bit-exactly at this insert, including if
every band is muted. For example, exclude LFE when keeping it on a
separate unprocessed bass-management path.

## Signal contract

- Uses f64 FFT overlap-add of a DC-normalized, symmetric four-term
  Blackman-Harris windowed-sinc lowpass per crossover. Internal
  differences are phase-aligned and complementary. No independent
  IIR phase rotations, assumed brickwall or crop-relative block
  reset. The filter's amplitude response transitions around the
  authored cutoff (approximately -6 dB there), rather than infinitely
  sharp separation. When bands are processed unequally, a long
  symmetric FIR can expose pre/post ringing around transients; neutral
  reconstruction cancels these complementary responses. Choose taps
  to balance spectral isolation against transient behavior.
- Crossovers: ascending 20..20,000 Hz, one to three. Tap counts:
  257, 513, 1025, 2049, 4097, 8193, 16385 (default 4097). A
  conservative spacing of eight times 48,000/(taps-1) Hz is required
  between adjacent cutoffs, and half that distance from DC and
  Nyquist. Longer filters resolve lower or closer bands without
  pretending a short filter can isolate narrow frequencies.
- Per band, the existing native linked peak/RMS compressor uses
  selected internal band speakers, shared gain across the processed
  channel set, actual absolute sample history, attack/release, knee
  and lookahead. Detector speakers must be a subset of the selected
  speakers. External compressor key_bus is unsupported inside this
  insert (use the separate ordinary linked sidechain on a submix).
  Band gain is applied after dynamics. Final selected sum is done in
  f64 before conversion to the stage float32 output.
- Each split band is an actual native float32 spool, so separately
  isolated bands recombine to float32 precision. All neutral bands
  (unity unmuted trim, no active dynamics or makeup) invoke an exact
  bit-preserving bypass. Independently compressed bands intentionally
  change spectral dynamics. The same feature does not silently alter
  the separate legacy stereo mixer.
- Absolute programme boundaries are zero support; compensation may
  use future in-programme samples. The complete programme is processed
  before requested crop. No added program length, sample offset, clock
  change or reset of compressor history. This is an offline print
  processor, not an advertised real-time latency guarantee.

## Resource and compatibility

The bank shares one source FFT per speaker/block, stores only the
required half-spectra and finite overlap tails, and processes each
band's dynamics using existing disk-backed bus streams. FFT memory
depends on taps and number of bands, never programme duration.
Reserve memory before work and preflight available disk for all
audible dynamic band spools plus one replacement (muted bands are never
materialized; static-only trims/mutes stream directly to one output bus); all operations
remain bounded by existing session resource/cancellation guards.
On failure the staged export preserves the previous published file.
A graph may author at most sixteen multiband inserts (eight total
ordered inserts per stage). The graph persists this insert only at
saved-project schema 13 or later. Older graph shapes and their reader
schema requirements are unchanged.

Proof: independent scalar time-domain centered convolution around
FFT hops and programme boundaries, complementary float sum, explicit
DC/symmetry/cutoff/pass/stop response, actual disk-bus multiband
compression versus independent direct detector oracle, exact
unselected samples and neutral bypass, unknown external key and
detector-speaker refusal, and memory admission. The actual MCP
fixture independently measures three band responses with original
nonmusical test oscillators, validates full linked compression
against per-sample future-peak math, and checks exact crop/reload.
