# Embedded composition audio

A `group_clips` composition can carry real dialogue. Its stereo output is
rendered through the same production sample mixer as a media clip, not printed
to a temporary media asset or inferred from the file extension. Checked export,
strict/high-bit export, stereo surround stem routes, and preview all read it.

### Clock and routing

- The parent includes timeline samples in **[start, start + duration)**. The
  child time is **source in + (timeline time – start) × speed**, as for the
  nested picture. The group envelope uses *parent-local* time, not the source
  clock. An integer-sample 1× edit copies stereo frames exactly; genuinely
  fractional starts and offsets are evaluated on the absolute 48 kHz lattice.
  Old flat-media playback truncates placement to an integer sample; a group
  created from an off-grid flat edit can therefore differ from its former PCM.
  Flat/group bit-identity applies to sample-aligned, neutral unity edits.
- Instance varispeed is tape-style from 1/16× through 8×: pitch follows speed.
  Fractional samples use a 512-phase normalized Blackman-windowed sinc kernel;
  above unity the cutoff shrinks and the filter length grows with playback
  speed. It is symmetric (offline, no uncompensated delay), with zero padding
  at actual edit edges. This is not a pitch-preserving stretch. Picture holds
  are silent. Audible unsupported instance clocks, reverse and temporal clip
  inserts are refused rather than played incorrectly. Supported media child
  clocks: normal 1× and the separately checked picture-linked constant reverse
  and analytic conform modes; ordinary atempo/hand-keyed media ramps inside
  a nest need to be printed. Real sources are required to verify audibility.
- Each composition applies its *own* track mute/solo selection. The existing
  track rule is preserved: with a solo, only solo tracks play; without one,
  muted tracks do not play. Clip mute is always absolute. Nested clip
  volume/duck/pan and fades act exactly once, followed by the destination
  track strip. Distinct, persisted track IDs permit `set_track_mix` on an inner
  track ID from `get_project`; ambiguous legacy track IDs cannot receive an
  active strip. Group/ungroup has separate edit preconditions so shared
  nonlinear processing is not silently reassigned.
- Raw stems can exceed full scale before a later strip attenuates them.
  Speech levelling and the limiter run **once at the stereo program master**.
  This intentionally corrects older flat mixes with strips that implicitly
  ran master processing on individual stems. Such mixes can sound different,
  especially when large signals cancel after summing. Discrete surround
  `stereo_mix` routes use the pre-master stereo track signal and sum into
  the independent six-channel print master (see SURROUND_GRAPH.md). Native 5.1 routes never
  downmix an audible nest; explicitly choose a stereo route or supply native
  lossless multichannel media.
- Checked nested source decoding starts at the file origin, preserves a delayed
  first audio PTS and trims on 48 kHz samples after conversion. The source's
  timestamp resolution bounds which discontinuities are distinguishable; PTS
  jitter inside a coarse container tick is not interpreted as an audio edit.
  Unreadable media, resource limits and unsupported processing produce errors.
  Rendering a picture-only output does not require an audio decode.

### Operational limits

Embedded groups are stored by value; this does **not** introduce independently
editable, linked master sequences. A reference submix is currently computed
continuously to preserve insert and master state. Preview windows cache the
program per audio revision; short range exports on a long nested program can
still hit the memory budget rather than approximating state. The mixer caps
recursion at 32 levels. For a long job that exceeds the continuous limit, print
shorter stems. No real-time throughput or Windows hardware claim is implied.

`nested_submix` covers scoped selection, high intermediate levels, parent and
child gain, fractional-start phase and a 1.5× anti-alias rejection probe.
`tests/nested_audio_guard_stdio.py` compares decoded 24-bit stereo to an
explicit flat edit, including 1× and 2× impulse positions, and checks that a
failed processor does not replace prior masters. `tests/nested_av_clock_stdio.py`
reads frame ordinals **and** PCM from lossless FFV1 masters of an independently
placed flat clip and a trimmed/repositioned group: 15 output frames, source
frames 6–17, 30,000 stereo sample frames, including a pulse at the final sample.
Run each script with the MCP binary as its first argument.
