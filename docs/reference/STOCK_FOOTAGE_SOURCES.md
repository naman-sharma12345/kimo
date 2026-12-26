# Real stock footage validation sources

Use these source files in addition to mathematical, synthetic and malformed
media fixtures. Their source pages identify CC0 1.0; both downloaded
originals have one video stream and no audio streams, independently checked
using FFprobe. Keep source pixels unchanged for comparison, and identify all
creative processing as Kimo output.

| File | Author | Resolution / rate | Original duration | SHA-1 of source |
|---|---|---|---|---|
| [Aerial Shot Of Sea With Speedboat](https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm) | bellergy | 2562×1440 / 25 fps | 14.08 s | `c696ff910e3b1f0812b418f39902f472d5be1b8b` |
| [Mt Hood Aerial View](https://commons.wikimedia.org/wiki/File:Mt_Hood_Aerial_View.webm) | Pastelitodepapa | 1184×720 / 25 fps | 6.92 s | `3835d09b8ed499b1f808c39789da5be9c7990381` |

[CC0 1.0 license](https://creativecommons.org/publicdomain/zero/1.0/).
Exact original downloadable sources:
- https://upload.wikimedia.org/wikipedia/commons/c/cf/Aerial_Shot_Of_Sea_With_Speedboat.webm
- https://upload.wikimedia.org/wikipedia/commons/9/99/Mt_Hood_Aerial_View.webm

No original stock media file is included in the Git history. Record the
actual frame/output properties, original checksum and Kimo project for each
validation render. Do not equate a creative shot with a vendor-quality
benchmark, or assign synthesized depth/objects to a flat stock plate as if
they were captured scene geometry.

## Observed native clocks and initial real-output proofs

The actual original VP8 decodes contain different timing patterns despite
both announcing 25 fps. The speedboat source contains 338 decoded pictures,
with 323 adjacent 40 ms intervals and 14 adjacent 80 ms intervals; Mt. Hood
contains 173 pictures with 172 adjacent 40 ms intervals. The integrated
native scene detector consumed every original picture and agreed with
FFprobe's presentation ordinals/timestamps, reporting no scene cuts or
gradual transitions in either continuous original. In particular, these
sources are not both constant-frame-rate merely because the rate label says
25.

A real Kimo speedboat picture/Foley mux delivered 50 lossless picture frames
and 96,000 stereo PCM24 sample frames. Frame-linked head/tail trims then
delivered 20 frames and 38,400 stereo PCM sample frames; independently
decoded frame hashes and every PCM byte equaled the selected master slice.
Foley was newly generated nonmusical sound, not an extracted stock soundtrack.

The creative proof also includes actual Kimo grade, luma-isolated emission
and animated title work on the sea plate, and actual deep compositing of eight
authored beauty layers with 559,623 samples over the flat stock card.
A separate synthetic alpha/depth-only holdout demonstrated depth-aware
occlusion. No camera depth is asserted for the original flat footage.
