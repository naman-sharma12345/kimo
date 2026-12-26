# Registered raw STMap interchange

`export_st_map` previously exported normalized Nuke-style UV as a 16-bit
RGB PNG, clamping map coordinates outside the normalized source. It now
also exports lossless full-float `.exr` when that extension is selected.
The EXR preserves signed and >1 coordinates, R=S, G=T, B=0, A=1. The legacy
PNG path and its clamping report remain unchanged.

```json
{"path":"lens_undistort.exr","direction":"undistort","width":1920,"height":1080,
 "focal_px":1200,"k1":0.12,"k2":0.01,"p1":0.004,"p2":-0.002}
```

Use `attach_st_map` on an independent picture layer, not a color-converted
media clip pretending to be vector data:

```json
{"clip_id":"clip7","path":"lens_undistort.exr","part_index":0,
 "s_channel":"R","t_channel":"G","filter":"bilinear"}
```

An explicit `validity_channel` (e.g. "A") optionally gates coverage from 0
to 1; absent it, every defined data-window pixel is valid. EXR channels
are not divided by alpha, transfer-decoded, converted into project
primaries, clipped, or interpreted as luminance. Explicitly routed channels
must be distinct F32 channels. Lossless scanline or singular tiled EXR,
with an explicit part selection, square pixel aspect, canonical centered
screen window and no color, temporal/view/projection/wrap or unknown custom
metadata. Explicit extraction into a raw EXR upstream is required when such
metadata is present; Kimo doesn't guess. Maps are static, not sequences.

Coordinates specify an inverse map, from an output pixel center to source
position in normalized image coordinates. S=0 at left, T=0 at bottom.
An identity at output pixel (x,y) is exactly S=(x+.5)/W, T=1-(y+.5)/H.
The selected EXR display-window width and height must match the independent
source canvas; its signed origin registers the data window relative to that
display window. There is no implicit resize. Missing data-window pixels,
zero validity and any coordinates outside [0,1] resolve to transparent.
Bilinear samples outside the source at the outer edge contribute transparent
zero taps, never edge clamping. Exact integer-center maps, including
non-power-of-two dimensions, copy defined source pixels without interpolation
drift.

The bilinear filter accumulates premultiplied RGB and coverage in linear
light, then resolves straight RGBA; managed working RGB remains signed
and unclipped above nominal white, and RGB at zero alpha is not copied into
visible edges. A non-managed source is explicitly decoded/encoded sRGB for
fractional sampling only. Nearest sampling is also available. Neither is an
anisotropic area/EWA minification filter, rolling shutter simulation or
motion-flow estimate, and output cannot recover unseen source pixels.

The layer effect participates in ordinary ordered source-effect stacks and
temporal layer-prefix evaluation. It is not allowed in a generic graph node
that would hide its file dependency or in an independent-less adjustment
backdrop. The exact project base resolver and registered
`Effect.strings.aux_path` support existing dependency enumeration/collection/
relinking. File identity includes canonical path, route, dimensions, length,
modification stamp and Unix inode/device; changes are decoded again rather
than replaying a stale map. Concurrent cold decoding is serialized. At most
one immutable map within the cache/session limits stays resident. Bounded
EXR headers, chunk/workspace admission and cancellation are shared with
flat EXR channel extraction. Any larger map still requires actual resource
admission and is not retained in the process cache.

Persisted map declarations require reader schema 8, including nested/unused
sequence, history, template and hook declarations. No existing project is
bumped simply by exporting an EXR map. `st_map` integration fixtures verify
exact identity and translation, signed window registration, explicit
validity, fractional silhouette, cache invalidation, lossless analytic lens
map round trip, schema/ref integration and malformed/unsupported metadata.
