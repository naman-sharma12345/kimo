# Real source-handle, waveform-aware audio crossfades

Kimo can now author a true overlapping audio transition at a cut
rather than dipping each clip independently to silence. This is a
non-destructive, sample-clock edit; picture geometry, durations,
source in-points and media asset bytes do not move.

Use two adjacent top-level media clips on the same unlocked track.
The initial rigorous workflow supports **standalone native 48 kHz
PCM16/24/32 or float32 RIFF/WAVE or RF64 files**, mono, stereo or
WAVEFORMATEXTENSIBLE native 5.1(side). Source windows must be
complete actual PCM samples, not an approximate container duration.
Both clips play normally at unity speed. Same channel layout, no
per-clip remaps, pitch/filter/pan/processors, or animated volume/duck
gain. Constant clip volume and duck gain are accounted in measurement.
Picture/audio-linked groups and managed multicam clips need separate
dedicated audio media first; this command does not independently
break their existing clock contracts. Compressed or delayed A/V
containers, arbitrary sample-rate conversion and nonlattice edits
are not claimed by this first exact workflow.

```json
{
  "left_clip_id": "clip12",
  "right_clip_id": "clip13",
  "before_samples": 480,
  "after_samples": 720,
  "law": "auto"
}
```

First call `inspect_audio_crossfade` to verify the actual source
handles and see both exact source-window addresses, the unchanged
cut sample, the overlap interval, correlation and per-channel
correlation, RMS levels and chosen law. Then call
`apply_audio_crossfade` with identical arguments to revalidate
the actual windows and author the transition in one undoable edit.

The before/after lengths are integer samples on the **48 kHz**
clock, not picture frames. Above example gives 10 ms before plus
15 ms after the cut. Total overlap is 2..96,000 samples (up to
two seconds), possibly one-sided. The chosen clips' original
start/duration/in-point must already be on that exact lattice.
No rounding away a fractional picture/source address. The outgoing
clip uses its available post-cut audio handle; the incoming clip
uses its pre-cut handle. Existing audio lead/tail and two edge
fades cause the production mixer to sum the actual two overlapping
waveforms. Third same-track audio overlapping the transition,
insufficient source handles, or unrelated facing fades/split
edits are refused. Adjacent nonintersecting crossfades on the
opposite ends of the same clip may coexist.

## Three authored fade laws

The independent typed **incoming and outgoing** laws do not
override an unrelated other-edge fade curve. The default `auto`
measures normalized waveform dot-product correlation on the
actual two aligned PCM windows after static clip gain, before
any shared track/downstream bus processing:

```
rho = dot(left,right) / (norm(left) * norm(right))
a = cos(pi*u/2), b = sin(pi*u/2)
den = sqrt(1 + 2*rho*a*b)
gain_out = a / den, gain_in = b / den
```

For `rho = 0` this is equal-power. For `rho = 1`, coherent
matched signals retain their exact combined amplitude rather than
creating the +3 dB swell of an uncorrected equal-power crossfade.
For equal-RMS stationary sources and matching correlation the
expected combined power is constant. Intermediate positive
correlations receive the corresponding normalization. Negative
correlation is **never boosted**: mild negative uses rho=0, and
automatic authoring refuses strongly negative aggregate or
significant per-channel correlations. Inspect can still report
the actual negative measurements with auto_refused:true.
Explicit `linear` or `equal_power` remains available with
warnings, not an implicit polarity reversal.

The measured correlation is a frozen data-driven edit choice.
No automatic level matching, transient relocation, polarity
correction or claimed constant perceived loudness with unequal
levels/nonstationary signals. If original media changes, inspect
and re-author as appropriate (or use the project's original-media
pin workflow). The source reader uses checked regular-file
WAVE/RF64 chunks, exact native sample offsets, finite selected
PCM, and bounded 64 KiB streaming buffers, not whole-source
decoding. Advanced RF64 extra-size tables/ambiguous layout are
refused.

## Existing workflow compatibility

- The existing sample-level gain function is shared by stereo,
  native surround and the existing nested/range mixers. Picture
  geometry remains unchanged. The legacy audio fade curve and
  project JSON remain byte-compatible when new edge laws are absent.
- One matching existing authored pair can be re-authored with
  changed overlap duration/law, atomically. `clear_audio_crossfade`
  removes a still-matching pair and restores unextended audio
  without touching the previous/next fade. Independent manual
  changes may invalidate matching; clear explicitly or undo rather
  than assuming arbitrary clips remain paired. Explicit
  `set_audio fade_curve` resets both per-edge laws; editing a
  particular fade duration resets that edge's law, as for an
  ordinary manual fade edit.
- Native exact-frame exports read their real source handles and
  evaluate the same absolute clip-local curve. A requested range
  does not restart the envelope. Stream-copy/fast paths refuse
  nonneutral authored audio settings rather than omit the law.
- Legacy FCP7/FCPXML/OTIO and default AAF/OMF edit interchange
  cannot represent the typed overlap and refuses an active
  transition before writing. Explicitly print/bake the audio or
  clear the transition before interchange. An authored surround
  graph is outside those plain cut document models; successful
  exports explicitly report its omission in notes and
  `audio_losses`. Strict sound-post AAF retains its existing
  validation, and picture-only CMX EDL explicitly carries no audio.
- Saved projects using the new typed edge law require reader
  schema 14 or later. Undo/redo, nested snapshots, template and
  hook references retain this compatibility boundary.

Proof: analytical constant-power law verified at thousands of
independent phase positions/correlations; actual PCM24 and float
RF64/WAVE source-window tests, insufficient or malformed handles,
coherent and inverted waveform measurement. The integrated
MCP fixture compares native print against an uninterrupted source
across the real cut, verifies exact crop/reload/clear plus atomic
replacement/undo/redo, rejects negative automatic correlation
and conflicting edits, and independently checks the ordinary
stereo PCM16 print. Test signals are synthetic nonmusical signals.
