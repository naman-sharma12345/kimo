# Exact layer follow history on the original decoded picture grid

A 2D layer-follow emitter or following collider can ask for past donor
silhouettes at its own birth/time bins (0.1 seconds). The output range alone
is not the source range. An independently reproduced native bug rendered the
same saved project at frame 12 (0.5 seconds) differently when exported alone
versus as part of frames 0–12: 1,598 of 9,216 RGBA16 pixels differed, with the
isolated export losing all 672 left-side historical particle pixels.
The original 48-frame FFV1 BGRA plate was independently verified lossless.

The ordinary sequence decode plan now includes the current sample and exact
bounded history-bin interval of each active following emitter. It traverses
supported named native graph donor bindings on the owning root timeline and
intersects every dependency's half-open visible span. A clip legitimately
outside that span is transparent. Media history donors are marked explicitly:
canonical fixed-origin decode of a regular local original asset, no preview proxy,
analysis proxy, deep/rough seek or alternate libav route. A dedicated
source/clip/grid/settings signature prevents aliasing unproven ordinary
decoded windows. Normal unrelated media decoding is not changed.

This first exact tier supports directly composited root-timeline emitters,
normal project-rate media/stills and audited
native generator/pointwise/affine/transform/bloom named-input donor graphs
with named bindings (including bindings hidden from the main composite),
without implicit held source checkout. A strict emitter cannot itself be
used as an auxiliary matte, driver, sprite or outgoing transition picture;
pre-render it first. Retimed, internal particle-shutter, independently rated,
external/unknown/temporal, parented, all nested media-history emitters or nested media-source donors, live or 3D routes
that cannot prove their source history fail explicitly; do not substitute
the current frame. Pure procedural histories retain their existing behaviour.
Sparse effect-time checkouts do not implicitly expand unrelated ordinary
history windows; an actual unsupported historical source request there
fails explicitly (including a sampled same-rate nested child).

Before using an in-span history sample the renderer verifies the dedicated
prepared original frame-grid signature and actual decoded frame coverage.
The source identity stamp is captured from the same stat as the decode
signature, checked before and after decoding and when installed/read. It
proves ordinary size/mtime identity, not same-stat content integrity; use
the existing pinned-media contract for content-SHA verification.
Checked clip-alone errors propagate through the emitter's Result path,
rather than becoming apparently transparent input/center particles. Each
alpha plane is still converted/consumed incrementally. Range union uses the
existing cache/decoder-wave admission: if a required history span cannot fit,
reduce the admitted output range, then refuse with a bounded-cache error
instead of clipping history. It does not allocate all source footage or
introduce global media caching. The prior audited procedural memo remains
unchanged; media history is initially uncached.

Proof: the exact same original media, scene and selected frame must match
bit-for-bit between origin-containing range export and isolated late export.
A small prepared-window fixture tests missing/ordinary-grid coverage errors,
and insufficient explicit decode-cache budget must refuse before launching
even one decoder. Deep canonical, retiming, other source contracts and
sparse history optimization remain separately constrained rather than
promised by the initial route.
