# Prepared-generation layer silhouettes

Layer-driven particle silhouettes are a rendering input, not a global asset
cache. A prepared decode generation owns a bounded optional alpha memo. A
fresh prepare (including failed preparation) invalidates the prior generation.
An exact snapshot may share its generation. Each emitter checks the actual
prepared project content and immutable reachable clip allocation identities
once, not once for every historical bin.

The initial persistent subset is plain native procedural solid/gradient/shape
sources and audited deterministic native graph operations with explicit named
bindings. Parent/mask/grade/unknown host effects, moving decoded media,
unverified external file readers, nested/temporal/independent scopes and
live expressions are rendered uncached. That restriction does not assert a
new historical-media decode policy: legacy media lookup can still clamp
outside its prepared window. An exact history resolver is separate work.
Using the previous process-global plane as a workaround is no longer allowed.

Optional plane storage is bounded by both entry count and a global byte cap
of min(128 MiB, configured/effective heap divided by 12), across prepared
generations. The accounting ledger holds weak references, not image data;
eviction cannot reissue credit while another consumer holds the allocation.
A missing cap opportunity simply bypasses retention. The compositor reserves
future optional growth once; retention is enabled only by a successful
compositor batch admission, never by the export-mode flag alone. Unadmitted
direct frame, PNG and preview routes therefore compute fresh. Persistent
clip keys are limited to 128 bytes and charged conservative metadata in
addition to plane data. Required live emitter/collider masks have
separate per-worker conservative workspace accounting.

Historical source alpha is consumed one plane at a time; point lists preserve
the old row-major subsampling algorithm without retaining a full-resolution
tuple per opaque pixel. Independent TLS strong alpha caches are removed.
Emitter-local mask state is scope-restored across nesting and failures.
This retains useful exact procedural-silhouette reuse. Unsupported media and
host-effect surfaces may rerender more frequently, and a real throughput
measurement is needed before broadening the cacheability contract.

The native pre-change red proof changes only a bound matte opacity from 1
to .25, keeping owner and emitter serialized values fixed. A warm process
placed the resulting particles left of frame center while a fresh process
placed them at the authored fallback on the right; 1,157 of 9,216 decoded
RGBA16 pixels differed on the exact same saved edited project. Regression
must render bit-identical warm/fresh complete frames after the correction.
