# Strict original-media identity and online/offline relink

For professional turnover, don't guess original camera files by basename,
size, nominal rate, or a stat-cache result. This opt-in profile records a
**full uncached SHA-256 of the original file bytes** per stable media-pool
asset ID, plus the imported width/height/duration/fps and decoding suffix.
It is separate from `Asset.hash` (which may represent canonical PCM content),
proxy fingerprints and the path-pinned sequence font/LUT registry. Projects
with explicit original pins require reader schema 11. Ordinary projects keep
their historical reader gates.

## Workflow

1. While the originals are available, call
   `pin_original_media {asset_ids:[...]}`. This verifies the actual local
   single-file media, full hash and imported geometry/clock without changing
   source bytes or paths. It refuses a conflicting previously recorded full
   dependency or proxy's original identity. A historical head/tail digest is
   freshly compared before establishing the current full pin, but the reply
   distinguishes edge-only prior evidence from a historical whole-file proof.
2. Offline projects can still open, inspect their bins, edit and save. Call
   `verify_original_media {}` (or explicit asset IDs) for separately reported
   verified, changed, offline/unreadable originals. No source is substituted.
3. To relink, provide an explicit asset ID to candidate absolute local file
   map: `plan_verified_media_relink {paths:{asset1:"/local/relocated.mov", ...}}`.
   The plan rehashes each candidate uncached and checks the actual geometry and
   existing identity. Same basename, same bytes *count*, or same modified time
   never substitutes for hash equality. The media decoding extension must
   remain compatible (same case-normalized suffix; canonical lowercase
   `.kimopx`). It reports old/new paths, exact identity, whether a registered
   proxy will be detached, and the SHA-256 plan ID.
4. For an already-offline unpinned asset, the explicitly requested
   `adopt_recorded_full_hash:true` may use a prior full SHA-256 dependency
   record. A partial/head-tail, name/size or missing record cannot be adopted.
   This is evidence against the prior recorded identity, not a claim that
   recording itself was performed at camera ingest.
5. Apply the plan using
   `apply_verified_media_relink {paths:{...},plan_id:"...",adopt_recorded_full_hash?:...}`
   with the same options. The plan is rebuilt, every candidate is rehashed
   again before publication, and stale/mismatching/conflicting evidence rejects
   the entire batch. The asset IDs and every source/record clock, effect,
   track, clip, canonical sequence definition, materialized instance and
   revision reference remain unchanged. Only the stored original paths and
   matching dependency/pin metadata update. The old records are retained as
   evidence; obsolete per-asset proxy mappings detach without deleting proxy
   files. One undo restores the original path and proxy mapping.
6. `unpin_original_media {asset_ids:[...]}` is an explicit undoable decision
   to stop strict protection. Existing historical dependency records and all
   source/derivative files remain.

The strict media profile is limited to local, regular, recognized
single-file media (no image sequence patterns, URL/playlist/concat manifest
or missing original during an initial pin). It verifies the stored source
interpretation, not new proxy or mezzanine transcodes. Those are **different
bytes** and are never silently relinked as originals. At most 128 selections
per operation and 4096 pinned asset records.

## Actual media use and compatibility

- Picture preparation performs a fresh full original SHA check before cache
  reuse; source/path identity is retained within an export or preview
  playback generation, with path/stat checks at subsequent decode windows
  and active cached media. Another seek/restart or explicit preview hashes
  from fresh evidence. Temporal source sampling and nested media use the same
  original guards; registered, automatic and analysis proxies are bypassed
  for pinned originals rather than silently falling back to a derivative.
  A pinned original that is offline cannot be rendered merely using an
  unverified substitute. Unplaced offline bin items do not block unrelated
  pictures.
- Direct picture tools outside the normal prepared renderer also honor the
  pin: the native source trim monitor verifies only the selected and actual
  abutting original asset IDs before indexing/reading them (an unavailable
  adjacent source is reported without a substituted picture); registered
  `.kimopx` pixel reads verify their exact asset identity; Lottie embedded
  stills verify the native original and the full actual bytes admitted to
  the output, with its 12 MiB still limit. Selected external Lottie still
  links also verify exact current bytes, with an explicit warning that
  external paths carry no durable content identity in the downstream file.
  Lottie glyph outlining uses
  immutable prepared bytes for its actually referenced pinned fonts rather
  than the host path/font cache. Unused bin resources are not probed.
  Clip-only import, differing-registry project merges and media-free literal
  template exports refuse unsupported pinned font/LUT transfers instead of
  dropping the resource identity; use verified reusable sequence transfer.
- Shared stereo/strict/range audio preflight and native 5.1 source reads
  enforce original identity. Sound uses the original, never a proxy. Exact
  byte identity also preserves the native file's actual presentation/sample
  timestamps, including when nominal rate alone is misleading.
- Direct audio edit/perception tools honor only the explicitly selected
  clip/asset IDs, including loudness/normalization, samples, spectrum,
  transient/beat analysis, audio-to-keyframes, time remix, source stem
  separation, and speech/caption/rough-cut recipes. A memoized speech
  analysis must freshly verify its selected clip/track/mix before returning
  cached PCM; external replacement can leave the serialized project intact.
  A changed pin is an error before source reads, derived output writes or
  edit authoring, not a silent/unknown analysis result. Bin metadata queries
  remain usable offline; the optional actual audio-stream probe checks only
  the returned matches. Literal file-path targets remain explicitly requested
  direct reads rather than stable project asset-ID references.
- Strict AAF/reel EDL, native scene analysis/razor/conform, and reusable
  sequence import preserve or check the exact source pin. Cross-project
  canonical sequence transfer remaps pins to new stable destination asset
  IDs after byte verification; revisions in one project share the original
  pool identity across relinks.
- Legacy heuristic relink and partial-digest-deduplicating collect are
  intentionally refused in content-pinned projects. Clip-only legacy import
  cannot transfer content pins safely; use verified canonical sequence
  transfer (or duplicate within the original project). Clip-only project
  merge refuses differing pin registries. Media-free recipe/template
  exports reject direct literal references to pinned assets: recipes don't
  carry original bytes or identity, so parameterized new media inputs must
  be pinned deliberately in their receiving project. Fast/direct and
  hybrid picture bypass are disabled for this strict profile, ensuring the
  native verified renderer handles original media.
- Uncached full verification is deliberately more expensive than name/stat
  detection. Original media must remain immutable during an admitted playback
  or export job; this is an identity/evidence contract, not a claim to hold
  filesystem snapshots or defend against a malicious concurrent same-stat
  rewrite during an already admitted operation.

The integration test writes two actual valid H.264 MOV sources with identical
geometry, native rate, duration and file byte counts but different encoded
and decoded pixels. A second pair of stereo PCM WAVs have identical byte
counts/rate/duration but different test tones. It exercises changed bytes
with the original modification timestamp, warmed preview and proxy caches,
an explicitly verified offline multi-asset relink, candidate replacement
after review, actual picture and PCM equality, stable canonical sequence
references, undo/redo, transfer and schema downgrade refusal. Deliberately
wrong alternatives are rejected without modifying original media or any
selected paths.

A separate `pinned_picture_reads` integration gate checks actual same-size,
same-mtime valid MOV, native KIMOPX and PNG decoys against these direct readers;
verifies unchanged/relocated picture references, actual embedded still bytes,
no emitted output on identity failure, genuine font glyph outlines and
transactional resource transfer refusals.
