# Sealed shared multi-plane shot acquisition

`track_features_masked_set` measures two to four independently visible
planar regions of one native camera plate in one transaction-free source
analysis. One private immutable source stream supplies a common native
registered picture; the planes never share masks, feature identities,
LK pyramids or fitting/held-out roles. This is particularly useful for
moving screens with foreground occluders, signage replacement, holdouts
and multiple separately motion-tracked hard vector masks.

## Acquire and measure

Import an isolated untrimmed 2D video-only FFV1 Matroska plate at the project
native size/rate, full-resolution RGB or gray, progressive square pixels,
without color tag hacks, temporal blending/denoise, geometry transforms,
retime or effects. Review its SHA256 and use the current managed color
pipeline. If an original pin exists, it must agree. The private snapshot
profile admits a local original of at most 256 MiB; 2..120 consecutive
measured frames in the first 512 native pictures. The original source
is neither modified nor relinked, and no project edit/history is created.

Supply common `clip_id`, `expect_source_sha256`, `start` and `end`
(inclusive native clip-local frame indices). Each `planes` entry has a
unique `id`, distinct convex reference `roi`, its own explicit per-frame
binary KIMOPX01 `masks` with SHA256, and all the explicit feature/coverage/KLT
thresholds already required by `track_features_masked`. Shared source/time
fields cannot be overridden by a plane. All independent first-frame and
surviving train/held-out count and reference convex-hull gates must pass
for the whole batch to publish track IDs. A failed plane does not silently
fall back to a prior frame, another ROI, a proxy or a partially published
batch; reject and review the masks/feature visibility instead.

The actual measurement source is one private, bounded, read-only file
snapshot copied from a regular original handle and full-hash checked against
the reviewed SHA. Re-probe the sealed bytes for native FFV1/CFR/raster/color
admission. One owned FFmpeg **measurement pixel stream** delivers each
requested registered native RGBA16 picture, using the same canonical
clock/filter/fit and managed Input16 or ordinary integer-to-FLOAT conversion
as native picture preparation. The separate native clock-admission probe
may itself decode its prefix; `native_decode_launches:1` counts actual
measurement picture streams, not that inspection. Only active decoded
pictures and the prior/new independent pyramids are held in memory. Hidden
pixels are zeroed before each plane's AND-visible pyramids and actual KLT
samples, exactly as in the strict single-plane algorithm. Separate per-plane
LK work and shared aggregate admission bound computation. A batch caps
aggregate mask data at 4 GiB and aggregate KLT work at 1.4 billion work
units, plus native session memory/resource/cancellation limits.

Both the native prefix clock audit and actual measurement decode must
have empty error-level diagnostic streams, not merely zero exit status.
This rejects FFV1 checksum damage even if concealed complete pictures were
returned. At completion require exact frame count, clean child exit, sealed member
identity and original identity again, then recheck every declared mask and
original before publishing all track IDs under the single track-store lock.
On refusal, no new track IDs are published. A transient change to the
external pathname cannot become a different consumed picture: the decoder
reads only the sealed private member. A sustained or changed original at
last verification refuses publication. This does not lock the artist's
external original for all future time. Exact full registered FLOAT and
RGBA8 frame digests, original SHA, per-plane measured rows/losses and a
common acquisition receipt appear in the batch response. Prior ordinary
tracking outputs do **not** retroactively acquire that provenance.

## Independently fit and assemble

Call `fit_track_homography` separately for each returned track ID using its
own reference corners and reviewed fit gates, exactly as before. Each
fit still checks held-out evidence, original and visibility-mask freshness.
To rehearse and apply an editable joint matte, use `apply_track_fit_roto_set`
with its existing reviewed source pin and graph request, plus optional
`require_sealed_measurement:true`. This checks common sealed acquisition
ID and digest, reviewed source SHA, matching authored role IDs and the same
independent fit/visibility/clock constraints from W25. The plan hash binds
that reviewed acquisition and strict flag, so removing the flag for apply
cannot reuse the sealed rehearsal plan hash. The returned acquisition
is an **authoring receipt**, not a new project schema or cryptographic
signature. The saved schema23 graph continues to contain concrete measured
geometry, shape keys and original pin; prior saved graphs and old authoring
requests retain their original semantics. The W25 native decoder still
consumes verified snapshot pixels when subsequently rendering this node.

Measured independent feature identities and held-out agreement are not a
physical ground-truth tracker guarantee: repeated textures, occlusion,
ambiguous features, and poor plane coverage can defeat any fitting workflow.
This feature proves actual source-byte provenance and deterministic common
registered picture acquisition, not naturally inferred motion or scene depth.

## Reproducible tests

- `render::sealed_shot` test creates two genuinely different valid native
  FFV1 pictures with identical byte counts and restored exact modification
  time. After opening a private source stream, the live original is changed
  mid-acquisition. Every later actual registered picture remains identical
  to the reviewed original in both managed resample modes. Restoration
  passes; leaving the decoy in place refuses completion. An actual FFV1
  slice-CRC damaged fixture exercises both strict prefix and strict decoder
  rejection even when the native codec returns complete zero-exit output. No test-only
  production mutation knobs.
- `multi_plane_roto` integration test compares complete registered RGBA
  digests, full raw feature records and independent fit matrices, proves
  atomic all-or-none publication and explicit sealed assembly admission,
  and compares actual final native matte words with ordinary measured
  geometry. Tests wrong masks, SHA, duplicate roles, mixed acquisitions,
  legacy track provenance and reviewed-plan downgrade refusals.
- `tools/validation/sealed_multiplane_stock_proof.py BINARY STOCK_DIR OUT_DIR`
  uses two actual SHA-checked CC0 stock textures and controlled independent
  known motions; compares the old standalone tracking outputs against a
  shared sealed stream, independent full original registered picture SHA
  oracle, and native all-four hard Boolean matte/curved grade EXR evidence.
  The panel displays actual independently tracked feature positions and
  rendered masks/grade, not a claim about naturally captured motion.
