# Sample-accurate moving horizontal sound objects

An authored native surround route can now move one or two sound
objects at sample resolution, not merely choose a fixed rectangular
stereo pan matrix. The moving spatial route uses the existing
decoded stereo track ingress and horizontal 5.1(side) monitor
geometry, before the ordered route inserts, gain, sends, named
submixes and master processing.

```json
{
  "track_id": "track7",
  "source": "stereo_mix",
  "bus": "effects",
  "spatial": {
    "mode": "mono_object",
    "keys": [
      {"sample": 0, "pose": {"azimuth_deg": -30}},
      {"sample": 12000, "pose": {"azimuth_deg": 30}},
      {"sample": 24000, "pose": {"azimuth_deg": 110}},
      {"sample": 48000, "pose": {"azimuth_deg": 250, "lfe": 0.1}},
      {"sample": 72000, "pose": {"azimuth_deg": 330}}
    ]
  }
}
```

Insert this route in `set_surround_mix`. Output speaker order
is the native six-channel order FL, FR, FC, LFE, SL, SR.
Horizontal speaker azimuths: FL −30°, FC 0°, FR +30°, SR +110°,
SL −110°. Positive azimuth means right of screen. The panner
uses the two speakers bracketing each object direction on the
horizontal ring, including the wrap-around rear sector. It
solves the adjacent speaker vector basis and normalizes point
gains so their squared sum is one, excluding the separate LFE.
At an exact speaker azimuth only that speaker receives the
point. Other horizontal channels have no leakage.

## Object modes and automation

- **mono_object**: the original stereo track's arithmetic
  average `(L+R)/2` feeds one moving point. This is explicit
  downmixing, not a claim that a stereo recording is a native
  mono source; opposite-polarity components can cancel.
- **stereo_objects** (default): L and R remain distinct sources,
  panned to `azimuth − spread/2` and `azimuth + spread/2`.
  `spread_deg` defaults to 60°; at screen center that places
  the original left and right signals exactly on FL and FR.
  Spread may vary 0..180°. A mono object has no spread field.
  Correlated stereo objects can sum when steered to overlapping
  speaker pairs; no automatic gain matching or destructive
  spatial re-normalization is applied.
- `lfe` is a separate explicit 0..1 gain on the original
  stereo average, default zero. It does not add another
  horizontal speaker or enter the point-power normalization.
  It does not silently low-pass or perform bass management;
  use appropriate explicit downstream filtration for LFE.
- Without automation keys, `pose` is a static object position.
  With keys, their poses interpolate linearly on absolute native
  48,000 Hz sample addresses and hold before the first/after the
  last, following the authored gain-key convention. Azimuth
  values are finite **unwrapped** degrees in −3600..3600. Use
  350°→370° for a forward 20° move through north, or
  350°→10° for the intended long reverse traversal; no hidden
  shortest-path choice. LFE and stereo spread interpolate too.
  Up to 4096 strictly increasing keys; decimal sample strings
  represent long programme addresses without the generic tool
  number ceiling. Crop exports evaluate the same absolute
  key clock; the panner has no history/reset or added latency.

The moving route is exclusive with the existing static
`map` or `pan`. It requires `stereo_mix` ingress, not native
already-discrete 5.1 channels, so Kimo does not secretly
reinterpret an existing sound field as stereo objects.
The legacy one-shot routes request remains static-only;
author the saved graph for moving objects. Legacy stereo mixing
has its own semantics.

This is discrete **horizontal speaker-basis amplitude panning**
for native 5.1 print, not height channels, Dolby Atmos, head
tracking, binaural rendering, distance delay, room prediction,
or ambisonic rotation. The project uses existing bus spools and
sample clock; no additional duration-sized buffer is needed
beyond the existing decoded stereo track stem. A static pose
caches its matrix; animated poses evaluate directly per sample.
Saved projects with moving spatial routes require schema 15 or
later; the optional field is absent in historical graph shapes.

Proof: independent direction vector reconstruction and point
energy normalization for 3,601 angular samples around the
complete ring; exact speaker anchoring, wrap continuity and
stereo/mono/LFE conventions; large absolute sample keys and
exclusive route validation. The actual MCP fixture compares
native float PCM to an independent Cartesian 2×2 speaker-basis
solve on every sample of two moving/width-automated test
objects, verifies exact crop and reload, and rejects incompatible
native, static, or malformed routes.
