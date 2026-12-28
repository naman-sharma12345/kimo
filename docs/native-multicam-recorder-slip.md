# Certified native-recorder phase and a fixed-strip slip

The reviewed staggered multicam assembly supports explicit separate
recorder source clocks. Its default W27 `legacy_pcm48` mode is unchanged:
the recorder is verified as native 48 kHz PCM using its real packet
clock. To request the direct native WAVE path, add both an explicit
`source_clock: "native_wave"` and the actual `source_rate_hz`:

```json
{
  "sound": [
    {
      "role": "boom",
      "asset_id": "asset4",
      "source_in_sample": 321,
      "source_clock": "native_wave",
      "source_rate_hz": 48000
    },
    {
      "role": "radio",
      "asset_id": "asset5",
      "source_in_sample": 641,
      "source_clock": "native_wave",
      "source_rate_hz": 96000
    }
  ]
}
```

Use these entries in `plan_native_multicam_assembly`, then confirm the
whole plan as before. Native WAVE mode proves content-bound PCM16/24/32
or finite float32 RIFF WAVE mono/stereo, including compatible production
mono BWF from the field recorder expansion. The declared source sample
rate must exactly equal the measured WAVE clock. The specimen is bounded
as in the existing native PCM profile (64 MiB, 120 seconds); there is no
automatic downgrade to FFmpeg playback if the direct proof is unavailable.
All native source certificates are created from the same private,
SHA-256-verified snapshot used for the reviewed original source proof.

The record sample placement stays on the exact 48 kHz editorial grid
independently of media rate. For an NTSC 30000/1001 picture window
[1,13), the fixed sound uses record samples [1602,20821), 19,219 samples.
The 48 kHz source uses 19,219 native words, the 96 kHz source uses 38,438.
At 96 kHz, source origins can be odd native samples without rounding to
a 48 kHz sample boundary. The certified direct, centered 257-tap Kaiser
reconstruction is reused from the native PCM audio engine. Both sides
of every 96 kHz source window require at least 128 real native source
samples; no invented filter handles are admitted. Compatible mono
sources use the existing native constant-power stereo center conversion.

## Review a single recorder's source offset

Given the fixed recorder clip ID returned by the assembly:

```json
{
  "multicam_id": "multicam15",
  "recorder_clip_id": "clip24",
  "delta_native_samples": 1
}
```

Call `plan_multicam_recorder_slip`, then apply the same request with its
`expected_plan_sha256` to `apply_multicam_recorder_slip`.
A positive offset advances the source, a negative offset backs it up.
The example advances the 96 kHz source origin from 641 to 642 without
changing any 48 kHz record time or altering picture. A slip of ±1 native
96 kHz sample changes the certified source phase by half a 48 kHz record
sample, not by rounded record time. The same command supports exact
source-only slips of legacy48 and certified48 recorder strips.

The selected generated strip and its hidden recipe retain their existing
identity; every other picture/recorder clip object, unrelated track and
nonedited project field is unchanged. A successful nonzero slip has one
undo step. Zero delta still verifies source identity/handles, and creates
no history. Locked group track, missing/changed proof, stale review, invalid
source phase/handles, affected live bindings, linked blur fills, hooks,
managed track or master processing and surround routes are explicitly
refused. The slip is for reviewed native multicam, not traditional legacy
single-bed groups. Existing reviewed picture-only re-angle continues to
carry all recorder strips, including the newly slipped exact native phase.

The reader declares schema26 for a managed multicam with a direct native
PCM recorder certificate. Schema25 legacy recorder slips retain schema25.
The ordinary direct native PCM profile remains top-level stereo only;
unsupported nested/canonical native playback or surround configurations
are refused. The W26 reviewed editorial project merge still refuses a
different fixed recorder recipe across branches; it can transfer
picture-only changes when all certified recorder recipes agree. No
automatic reconciliation of source phase or physical sound delay is implied.

The focused native regression uses independently authored PCM24 BWF
words at 48 and 96 kHz, an independent symmetric f64 FIR calculation,
three staggered actual native picture streams, and a full-frame direct
cut oracle. It checks one-native-sample phase adjustment, whole PCM
payload, source/picture/other-strip preservation, rejection of stale
identities and insufficient FIR handles, schema downgrade, undo, redo,
reload and safe picture-only saved project merge.
