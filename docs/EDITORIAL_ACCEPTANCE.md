# Editorial engine acceptance matrix (next phase)

Scope: source review of `lisa/engine-production` and the integrated/queued
`carl/engine` phase 1–2 changes. Presence means an executable tool/data path
exists, not exhaustive parity or comparative performance. Nine phase-1 edit
regressions ran successfully; phase-2 integrated verification is separate.
FilmCraft is a reference for workflows and independently validated fixtures,
not proof of quality by feature count.

## What exists today

| Workflow | Concrete implementation and evidence | Boundary |
|---|---|---|
| Edit/trim | `edit.rs`, `edit/slices.rs`, `ext/edit_pro.rs`: ripple, roll, slip, slide, insert/lift/extract, three/four-point, J/L, marker edits, sync all. New coherent cross-track splice, frame-addressed roll & group slip, dry-run revision, single undo. `timeline_splice_integrity` phase 1: 9/9 including rendered overlap and PCM cut. | Timeline stores f64 seconds; sync selection per call, no persistent A/V links, sync-lock distinct from hard lock or complete edit algebra. Imported asset durations are metadata, not decoded A/V proof. |
| Source review/conform | `ext/trim_monitor.rs` is four native picture references with VFR PTS, source bounds, no-mutation preview (new); `ext/proxy_tools.rs` auto proxy, content/hash/timestamp checks, byte-identical proxy relink. `proxy.rs`/original review proofs. | Monitor intentionally limited to local, zero-start, 1x forward frame-aligned media, visual handles only; not a dynamic playback/trim transaction or audio validation. `Asset` lacks a durable per-stream source-timecode/channel schema. |
| Multicamera | `ext/editorial_tools.rs` has sync_clips, add_multicam, list/switch/flatten; sync_clips supports supplied SMPTE and bounded audio RMS correlation. `Editorial::Multicam` stores angles, switches and fixed audio angle. | 5 ms correlation steps; 2–16 angles, common intersection only, fixed audio; rebuild replaces entire output track with new IDs, manual modifications can disappear. |
| Nesting | `Source::Precomp{tracks}`; group/ungroup via `commands/tools_1.rs`, recursive picture rendering via `render.rs`. | Embedded copies, not shared editable source sequences. All strict/range audio paths enumerate only top-level Media, so grouped media audio is omitted (confirmed by export peer review). |
| Post/audio | `TrackMix` gain/pan/effects, clip DSP and audio keyframes, production stereo mixer, new explicit discrete 5.1 24-bit WAV/RF64 master with routes. | Track automation/bus DAG absent; 5.1 offline stem deliverable, not persistent mixer topology or general native-multichannel audiovisual sequence/master. |
| Handoff/project | `ext/interchange_tools.rs`, AAF/OMF, EDL, FCP7/FCPXML/OTIO, ALE, captions, `collect_project`, hash/relink, history/autosave, clip-level project_diff/project_merge. | Adapters project to one interchange sequence and report unsupported constructs; project_merge is clip-level only; no demonstrated shared master asset/sequence ownership and revision-safe concurrent multi-project writer semantics. |

## Five must-pass workflows (ranked)

1. **One authoritative edit clock and linked/sync-lock transaction.** Extend the
   existing splice engine, not a second timeline. Persist stable A/V group IDs,
   target/sync-lock membership independently of hard locks, exact rational
   picture frame and audio sample coordinates, and a common plan/apply edit
   transaction. Preserve legacy load and offline editing; validate extended
   retime/transition/caption/marker bindings or reject precisely. Fixture: two
   1-hour projects at 24000/1001 and 30000/1001 (integer oracle for frame and
   48 kHz sample boundaries), 6 tracks containing linked dialog, B-roll,
   captions and locked music. Execute a seeded 1,000-step edit/inverse
   sequence mixing ripple/roll/slip/slide/insert/extract and one forced
   failure. Every frame boundary and sample offset must match the independent
   integer oracle, no cumulative displacement, locks unchanged, IDs and
   bindings sound, failed plan leaves content/history untouched; redo
   restores rendered sample/pixel hashes at probe times. Exact undo of
   serialized content allows the documented transient allocator reseed.
   [Premiere sync/track locks and linked edits](https://helpx.adobe.com/ph_fil/premiere-pro/how-to/trim-video-clips.html);
   [FilmCraft editing and subframe-sync design](https://github.com/storytold/filmcraft/blob/main/docs/architecture.md).

2. **Reusable nested A/V sequences, not merely picture groups.** First fix
   existing group's silent audio omission, then introduce stable
   sequence IDs, independent clocks/canvases, media/reference resolution,
   source-change propagation, cycle rejection and render-cache dependency
   invalidation. Fixture: a 2-second nested sequence of synthetic colored
   frame ordinals and 48 kHz impulse/tone channels. Embed twice with different
   source trims and starts (same rate initially, then a rational-rate
   conversion). Unnested/manual equivalent must have identical reference
   frame IDs and PCM samples for the equal-rate, unprocessed case, exact output
   sample length and documented rate-conversion tolerance; group/ungroup
   must not erase audio. Edit nested source once and observe both instances
   update, without changing either instance's explicitly trimmed interval.
   Reject recursive cycle before mutation; undo/redo and reload equivalent.
   [Premiere nested sequence contract](https://helpx.adobe.com/africa/premiere/desktop/edit-projects/edit-nested-sequences/about-nested-sequences.html).

3. **Robust multicamera dailies sync and nondestructive switching.** Replace
   5 ms envelope precision with a validated sample-accurate correlation
   stage (FilmCraft documents GCC-PHAT); consume recorded timecode/markers
   when available, return confidence and reject ambiguous low-information
   recordings. Retain original coverage outside common angle overlap;
   support a separately recorded fixed audio master, optional audio follows
   video, stable per-cut identity and an explicit angle-switch pass
   transaction. Fixture: 4 generated camera recordings with recoverable
   distinct audio transients, per-camera timecodes, differing in-points,
   offsets +1003 and -4725 samples; one noisy/repeating/silent decoy. On
   unambiguous no-drift fixtures recover within one 48 kHz sample and
   preserve frame-grid video; for a clock-drift fixture state support or
   refuse rather than assert perfect sync. Randomly switch 100 times;
   unchanged cut IDs/effects remain, output video ordinals match selected
   angle, fixed-master PCM uninterrupted; flatten yields identical output
   and undo restores editable group. Compare dry-run rejection and real
   output, not correlation score alone.
   [Premiere multicamera source sequences](https://helpx.adobe.com/premiere/desktop/edit-projects/set-up-multi-camera-sequences-for-editing/create-a-multi-camera-source-sequence.html);
   [FilmCraft architecture](https://github.com/storytold/filmcraft/blob/main/docs/architecture.md).

4. **Persistent multichannel mixer, buses and sample automation.** Evolve
   TrackMix into a validated typed graph (stereo/mono/discrete 5.1,
   track/submix/aux/master, ordered inserts, sends, latency compensation and
   persisted sample-domain envelopes). Share one evaluator across preview,
   audio-only export and movie delivery. Reject feedback/cross-channel loss
   unless explicitly routed; preserve legacy mix semantics. Fixture: six
   impulses in isolated channels, dialog/music/effects tracks routed
   through two buses, one latency-producing insert, time-stamped gain/pan
   changes and side-send. Assert channel assignment, exact sample count,
   known gain values/cancellation, latency-aligned impulse, whole-vs-ranged
   PCM equality within 1e-6 for deterministic algorithms, muted routes and
   unchanged channels; compare actual decoded 24-bit PCM and audiovisual
   mux metadata. Enforce sample peak and report true-peak/loudness
   separately (no claim from sample peaks alone).
   [Premiere audio mixer and automation](https://helpx.adobe.com/premiere/desktop/add-audio-effects/advanced-audio-techniques/about-audio-track-mixer.html);
   [Premiere submixes](https://helpx.adobe.com/ie/premiere/desktop/add-audio-effects/advanced-audio-techniques/create-a-submix.html).

5. **Production-safe long-form assembly and turnover.** Stable source-media
   and sequence identities shared across reel/project boundaries, explicit
   ownership and optimistic revision/lock protocol, fail-closed
   relink/conform and loss-accounted interchange. Build on collect/relink,
   proxy stamps, project_diff/merge and existing adapters rather than
   replacing them. Fixture: two editors handle different reels sharing a
   media pool; two sources have the same filename/size but different digest
   and timecode. Rename/cache-move originals and proxies across Windows path
   roots; a conform must use the exact original, flag ambiguity, preserve
   source-frame identities, and never silently substitute. Simulate stale
   writer vs new revision and process termination during save; old or
   completed new project only, explicit conflict/no overwrites. Assemble
   reels, round-trip their supported edit ranges via FCPXML/OTIO and linked
   audio through AAF; every clip/range/timecode/media identity survives,
   unsupported constructions have a per-item report, no silent loss.
   [Premiere Productions project locking/shared assets](https://helpx.adobe.com/premiere/desktop/collaborate-with-others/collaborate-using-productions/about-productions.html);
   [Premiere proxy linking](https://helpx.adobe.com/in/premiere/desktop/organize-media/ingest-proxy-workflow/attach-proxies-to-full-resolution-media.html);
   [FilmCraft interchange](https://github.com/storytold/filmcraft/blob/main/docs/architecture.md).

## Priority fixture: nested dialogue and picture agreement

A real media fixture, not mock clip metadata. Generate a 64×64 CFR 24fps
two-second video with uniquely colored or ordinal-labeled frames, and
three-second stereo 48kHz PCM containing deterministic speech-like bursts
(tapered noise, no borrowed recording) with isolated short reference pulses at
source sample indices 24000, 48000 and 84000. The inner sequence places video at
0 and dialogue at local 0.125s with source in 0.25s and duration 1.75s. This
gives reference audio events at nest-local times 0.375, 0.875, 1.625s. Keep
levels low (e.g. pulse amplitude 0.1) to avoid a limiter obscuring the oracle.

| Parent instance | Expected PCM event times (sample indices) |
|---|---|
| start 2, source in 0, duration 2, rate 1 | 2.375, 2.875, 3.625s (114000, 138000, 174000) |
| start 5, source in .5, duration 1, rate 1 | only 5.375s (258000); other two clipped |
| start 7, source in 0, duration 1, rate 2 | 7.1875, 7.4375, 7.8125s (345000, 357000, 375000), under exact resampling mode |

At unity speed, compare the full PCM buffer against an explicitly placed
unnested reference at sample precision (no additional limiter pass inside a
nest), and actual video frame ordinals at every project frame. The parent
picture and audio must use the **same** sequence clock: for constant forward
play, inner t = source_in + (outer t - instance start) * rate; include only
the half-open displayed parent range. Existing picture precomp renderer does
not implement this source_offset/speed mapping, so both clocks need correction.
For retime modes with a preserve-pitch processor, separately verify pitch,
declared latency and compensated transient alignment; reverse, freeze and
nonlinear remap either use documented shared conform rules (e.g. freeze is
silent, consistent with current media behavior) or reject until implemented.
Do not silently treat an unsupported group retime as 1x.

Track semantics: inner tracks own their local strips and mute/solo, applied
before the nest's output. Parent group audio mute/volume/fade act once on
nested output on the parent clip-local clock; its destination track's bus
then receives it. E.g. an inner dialogue strip -6.020599913dB and group clip
gain 0.5 must yield ~0.025 from a 0.1 pulse before any outer gain. A muted
child or parent must not leak PCM; solo is scoped to its sequence. A limiter
belongs once at the declared program master, not implicitly at every nest.
Grouping a *subset* of clips upstream of an original shared nonlinear
processor can change its response; either preserve original bus routing or
reject unsupported grouping explicitly, rather than claim transparent
round-trip. Preserve nest source and per-instance strip state on save/load,
one undo for source edit, reject recursive sequence references.
Compare full/range export after crop and adjacent chunk joins.

### Temporary safety gate (proposal only)

Full nested audio rendering is not a small change. Before production audio
delivery takes a structural-silence shortcut, a common checked validator can
look recursively through potentially audible nested media on active tracks.
Skip visual-only sources, known stills, muted/freeze-silent branches, actual
no-audio streams (existing FFprobe source_info returns NoAudioTrack), and
deduplicate resolved source-path checks. If an audio stream is found, fail
with its nested clip ID and instruction to ungroup/print an audio stem; if
probe fails, cannot certify no audio so report the failure. Restrict to
audible/relevant branches when the parent mapping is known, otherwise
conservatively reject unknown retime rather than silently lose audio. The
critical entrypoint is mix_for_studio *before* its no-top-level-media
predicate, plus checked/strict and direct range audio producers (avoid double
validation via internal helpers). Picture-only outputs remain allowed.
Unit/integration proof: visual-only and real video-only media precomps export;
muted nested WAV is intentionally silent; audible nested generated WAV returns
a typed failure before replacing an existing master; ungroup preserves prior
PCM. A project referencing unknown media reports the missing/failed probe,
not a false "no audio."

## Cross-cutting native-media conform gate (playback peer review)

Persist a bounded, validated native presentation index shared across import,
actual picture/audio sampling, source review, edit and proxy. Current
render.rs decode (FFmpeg fps/in-point path) and prepare_window draft seek can
make different decisions; native trim_monitor validates original pictures,
not all those paths. Fixture: VFR 25-tagged media with reordered frames and
191/90000 timestamp jitter, non-grid source in, at 24000/1001 and 30000/1001
output. Include delayed/discontinuous audio PTS with exact synthetic marker.
Independently decode original frame IDs and audio marker times; prove that
full export, cold/warm random seeks, original/proxy preview, split/slip and
reloaded projects, and concatenated chunk renders select the same identity
and consistent media-relative origin under declared conform settings. Any
intentionally different draft policy must be visible, never mistaken for the
exact preview. Explicitly report unsupported clocks, no fabricated frames.

## Gate for superiority

These fixtures establish deterministic engineering correctness, not that Kimo
has already exceeded another product. Run the same supported scenarios on a
Windows laptop and high-end GPU with real codec fixtures; report render/sample
differences, decode errors, project round-trip losses, cancelability, peak
memory and preview latency. Keep clear distinctions: verified behavior,
implemented but untested, intentionally unsupported, and absent. FilmCraft's
published roadmap is a planning source, not independent benchmark data.
Recommended next implementation: nested audio parity and unified timeline
clock/linked group plan first, then multicam and persistent audio graph.

### Embedded picture clock and reversible grouping (implementation)

Embedded precompositions are still copies, not a shared source bin. For a
forward instance with constant rate greater than zero, both picture sampling
and media-window preparation now descend using
`child_time = in_point + instance_local_time * speed`. Nested subframes
remain continuous until an individual source samples its own grid. A
constant reverse picture starts on the last displayed project frame;
freeze holds the chosen clip-local picture time. Nonlinear precomp clocks
or blended precomp retimes fail explicitly. This says nothing about the
availability of reverse or pitch-preserving audio in a given output.

The decoder walks each enclosing instance's trim/rate and bounds, including
echo/posterize on a group, instead of projecting child starts onto the root
timeline. It resolves transition neighbours in their owning sequence. If
two instances need the same embedded media ID at different times, their
identical child descriptors can share the union of the required windows.
A divergent descriptor with the same active cache ID or a window beyond
the memory budget is an error, not permission to hold a convenient frame.

Grouping creates private nested track IDs and records original tracks and
untouched sibling anchors only when used. Ungroup returns unchanged layers
to their source tracks and draw positions after save/load; it refuses a
missing original anchor, hard lock, active mixer strip, cross-boundary
binding, contradictory draw order, duplicate child identity, or a group
whose instance trim/retime/effects/mix would be lost. A J/L split edit
contributes its effective audible extent as well as its picture extent.
Existing legacy groups without stored anchors can recover the original
track ID when available, but not an unrecorded original sibling position.
Use Undo to reverse an arbitrary edit transaction; ungroup is not a bake.
An edit stores the child timings without sample rounding. Sample-aligned,
unity-rate parity does not imply bit-identical flat-vs-nested PCM at arbitrary
fractional-sample offsets: the legacy flat media path has different rounding.

The focused `nested_sequence_picture` gate uses lossless 24 fps FFV1
pictures with known ordinals, exact single-frame cold seeks, windowed
rendering, differently trimmed/rated and overlapping instances, project
reload, undo/redo, and rejection without mutation. It does not benchmark
commercial editors or establish independent source canvases, a reusable
sequence library, arbitrary nonlinear remapping, or Windows GPU throughput.

### Canonical source-bin lifecycle and cross-project transfer

The source bin exposes `create_sequence_source` (empty source, 1–32 local
tracks), `clone_sequence_source` (deep independent DAG fork), and
`delete_sequence_source` (only an unreferenced definition). Forks allocate fresh
canonical sequence/track/layer IDs, preserve scoped mask/parent/graph bindings,
and share the same local original media pool. Deletion never garbage-collects
media or other source definitions. `replace_sequence_instance` keeps the outer
instance ID, existing trim, position, rate, properties and effects; it rejects
locked tracks, stale source revisions, insufficient replacement source duration,
unsupported nonlinear/reverse clocks, and bindings into the discarded projection.

`import_sequence_source` imports the selected canonical definition plus exactly
its reachable source/media closure from a saved project, not unrelated sequences
or source timeline instances. It requires matching canvas, frame rate, nested
render/color settings, and available native, supported original single-file
media. Each original is resolved against the **source project file's** directory,
content-fingerprinted without a cache, probed against its authored metadata, and
stored as an absolute original path in a newly identified destination asset.
Recorded full dependency/proxy-source fingerprints must match; if no prior
full identity exists the result explicitly distinguishes the observed current
bytes from a historically verified original. The full observed identity is
recorded in destination dependencies. No proxy, media bin, source timeline
routing, instance overrides, unrelated project state or media copies are imported.
The initial schema-4 profile rejected fonts and other external effect files;
schema 9 extends this to content-pinned explicit font/LUT originals below.
Opaque graph bindings, unsupported containers and mismatched inherited render
settings still fail closed. This profile does not claim portable relink after
an original moves, cross-canvas conform, external font/LUT packaging or
network/media-manifest dependency discovery.

`sequence_transfer` acceptance uses ordinary public commands, same-named and
equal-sized original/decoy WAVs, a canonical dependency DAG and local matte
reference, differently trimmed instances, actual rendered floating-point
pixels and strict PCM, independent fork revision and relink, undo/redo, source
file nonmutation, pinned-content mismatch, missing original, lock/trim/revision
rejection and unplaced font dependency rejection. Failure leaves project IDs,
state and history unchanged.

#### Content-pinned reusable title and color templates (reader schema 9)

Strict sequence import now accepts explicit source-project-relative or absolute
font files (.ttf/.otf/.ttc, engine face 0) and direct/grade-node .cube LUT files.
It reads and verifies the complete original bytes, validates the native first
font-face / cube parser, checks any recorded full identity, rewrites only the
corresponding authored font/LUT path to the canonical available original, and
records its SHA-256, length and kind in the destination's schema-9 pin registry
and full dependency table. The result exposes source and destination paths,
scope/field, digest, length, historical-identity match status and font face.
Other text properties, variable-font controls, LUT interpolation/domain and
keyframed intensity are unchanged. Font families without an explicit face,
generic graph file parameters, non-cube LUTs and other external inputs are
still refused. No font binaries or .cube files are copied/distributed.

Before picture preparation, every referenced pin is validated by a fresh bounded
byte read; a missing, invalid or mismatched input cannot become a fallback
font, stale/stat-matched LUT, or silent pixel change. A prepared render window
and its export snapshots share immutable verified font bytes and parsed cube
transforms, including if an external writer changes the file after preparation.
Export can reuse those exact bytes across its windows; a fresh preview prepare
revalidates. Path-independent content keys isolate pinned font axes from the
ordinary font cache. Unplaced definitions remain editable when originals are
offline; their actual placement/render requires verification. Pins also protect
detached instances that still use those file paths. Existing non-pinned projects
preserve historical behavior. Maximum 128 pins, 32 MiB per input and 128 MiB
aggregate encoded input bytes. Legacy collect/relink apply cannot atomically
rewrite canonical sources and pin identities, and therefore fails closed on a
pinned project rather than silently downgrade its byte guarantees.

The native `sequence_input_pins` gate renders a real system font and file-backed
cube, with two differently located same-named decoys, checks exact floating
picture equality after transfer and after save/load, preserves text geometry
and animated LUT intensity, rejects lowered schema, recorded-content mismatch
and missing original, proves immutable prepared bytes despite a same-size LUT
mutation, and verifies detach cannot silently remove the content pin.

### Named editorial source revisions (reader schema 10)

Use `save_sequence_revision` to retain a named immutable version of the
canonical root and exactly its reachable canonical source DAG. This is separate
from overall project undo/checkpoint history, and saves authored edit state
(including original media IDs and external paths), not copies of source media
bytes. A version persists with the project, including unplaced sources. Media
referenced only by a historical source cannot be silently removed from the
pool. `list_sequence_revisions` returns bounded summaries, optionally compares
a saved closure with the live definitions, and can inspect one authored source.
Existing labels cannot be overwritten without explicit deletion.

`restore_sequence_revision` publishes a historical DAG under the **same live
root ID** and a new monotonic root revision, preserving canonical local
track/clip identities and outer instance geometry. Exact current descendants
are reused; changed or missing descendants are forked under fresh identities,
with canonical references remapped. Repeated restore of the same graph reuses
the proven historical fork reachable from that root, not unrelated equal-looking
sources, so it is an exact no-op. Other editorial sources using a now-different
shared descendant are never rewritten. Incompatible existing picture/audio
source intervals, canonical track locks/stack positions, locked destination
instances and discarded external projected bindings fail atomically.
`delete_sequence_revision` deletes only one historical definition record; a
live source owning saved revisions cannot be deleted until those records are
explicitly removed. Descendant snapshots may outlive their original independent
live source. Source media relink remains shared-pool semantics; versioning does
not claim source byte archival. Legacy portable collect/relink of historical
title/effect file dependencies fails closed until revision-aware external-path
rewrite exists.

Admission: 16 named revisions per source, 128 per project, 32,768 aggregate
frozen canonical graph nodes and 64 MiB encoded revision state at checkpoint
and persistence. Arc snapshots with weak identity validation avoid copying or
revalidating unchanged frozen DAGs on ordinary small edits. Older readers must
reject schema 10, including saved history that still contains version records.

Native `sequence_revisions` acceptance compares actual float pictures and
every strict PCM sample on two different trims with a shared descendant;
restoring a named version forks the changed descendant without affecting its
other live instance, preserves layer IDs, and supports undo/redo/reload.
Negative coverage includes stale revisions, canonical and destination locks,
too-short source restoration, duplicate labels, historical-only missing media,
forged extraneous dependency definitions, downgraded schema, no-op repeated
restore, and source deletion admission.

### Reusable typed template controls (reader schema 11)

A source author can expose a direct canonical layer via
`define_sequence_control`: text (without source-text keys/indexed style spans),
a source-local color slot, a finite static supported transform/fill property,
or an authored static non-structural effect scalar from the native effect
catalog. Numeric controls have explicit validated minimum/maximum; colors are
RGB triples in [0,1]. No arbitrary field paths, projected layer IDs, animation
curves/expressions, hidden effect provenance or external-file bindings are
override targets. The existing source properties are the source defaults, not
an independent copy.

`set_sequence_control_default` changes the canonical value and advances the
source revision. `place_sequence_instance` accepts optional typed initial
overrides, and `set_sequence_instance_controls` atomically merges independent
instance values (null resets to the live default; replace=true resets
unspecified values). An explicit override equal to the current default remains
an override after later default edits. `inspect_sequence_controls` returns
the stable symbolic key, authored target/default, explicit/effective value
and override status. `remove_sequence_control` rejects still-overridden
controls rather than silently discarding their values. Locked layers/instance
tracks, stale source revisions, unknown controls, conflicting targets and
incompatible source contract changes fail atomically.

The source owns its definitions; a linked precomposition stores only its
independent value map. The existing canonical materialization applies those
values before generating isolated projected IDs. Move, duplicate and split
preserve the values automatically, while a detach keeps the exact baked
materialization and removes linkage/value metadata. Editing source defaults
updates unoverridden instances only. Source clone/import rekeys canonical
control targets while preserving symbolic IDs; a named revision restores
its control definitions with the historical authored properties. A version
or source replacement incompatible with a live override's target contract
must reset that value explicitly first. Scope: direct canonical targets and
alpha-correct top-level linked instances. Wrapping such an instance in an
ordinary group retains its values; publishing that containing group with live
overrides or setting overrides on a canonical child instance is refused
until detached/reset. No nested forwarded controls, expressions or arbitrary
graph/string mutation are claimed.

Admission: 64 controls per source or instance, text 4096 bytes per value,
16 KiB per-instance override text, 8 MiB aggregate live instance override text.
Schema 11 is required even for unplaced control definitions or historical
source versions containing controls; old sources without controls/overrides
serialize as before.

Native `sequence_controls` compares actual floating-point rendered text,
color, static transform and effect values to **separately authored flat
reference pictures**, at distinct instance trims. It verifies independent
source/default revisions, explicit-old-default overrides, scope isolation,
duplicate/split/detach, source version restore, undo/redo, clone, exact
cross-project pinned-font template transfer, reload and lowered schema,
with lock/stale/type/range/duplicate-target refusal and atomic history/ID checks.

### Atomic multi-source conform / turnover

`plan_sequence_conform` computes a read-only simultaneous replacement plan
for 1–32 distinct canonical source pairs. Default scope `timeline` visits
linked uses in the live timeline (including ordinary embedded groups), not
the child projection of a linked source; optional explicit instance IDs
restrict it to a selection. Scope `all` explicitly also visits authored
canonical source DAG references, bumping each modified parent revision once.
The plan reports original and replacement source revision/duration, local
scope/time and embedding path, original picture/audio source intervals, each
use's compatibility blockers, affected canonical parents, and graph-wide
conflicts. Uses are paginated; at most 4096 uses per operation. Mapping pairs
act on the original graph, never cascade: A→B and B→A swap simultaneously.
No media or historical version definitions are rewritten.

`apply_sequence_conform` requires the exact SHA-256 supplied by the plan,
computed by streaming normalized request and complete current serialized
project state (including base-directory/ID context), with a 256 MiB input
budget. Re-plans against the current edit; stale or mismatched input, unmapped
selections, unsupported nonlinear/reverse clocks, insufficient picture/audio
handles, incompatible template controls, explicit or dependent locked
destination tracks, canonical DAG cycles or discarded externally referenced
projection IDs reject the **whole** operation. The candidate is structurally
reconciled and resource-validated before committing; exact projected binding
conflict detection scans bounded JSON string tokens without constructing
another entire JSON tree. A successful conform is one undo entry, outer
instance IDs and existing trim/position/rate values preserved bit-for-bit.
Source bytes and registered pins continue to be the shared media pool's own
identity contract. No automatic retime or source-offset guessing is claimed.

Native `sequence_conform` uses distinct real original PCM impulses and
different picture sources, a canonical child, two differently trimmed
instances and an explicit source-compatible template override. It checks
every output PCM sample and rendered RGB, bit-exact existing edit geometry,
read-only/paginated plan hashes, stale digest, partial/locked/cyclic/too-short
rejection, discarded binding rejection, historical revision isolation,
simultaneous non-cascading swap, save/load and undo/redo. The binding scanner
unit checks exact IDs versus prefix/suffix matches, JSON escapes and write
chunk boundaries.

### Three-way canonical source revision merge

`plan_sequence_revision_merge` compares a named explicit common base, the
current live root and a named incoming revision. Matching uses stable authored
layer/track IDs, including one-to-one historical descendant forks that retained
their canonical track identities. Logical linked reference sites must match
across the three DAGs; ambiguous correspondence, added/deleted linked topology,
or unrelated rekeyed source graphs are refused rather than inferred (perform
an explicit conform first). The tool merges independently changed fields,
typed properties and stable-ID ordered clip/track/effect/mask collections
when their order and edits are compatible. Both branches changing the same
scalar, unkeyed keyframe/curve/list, collection order, structural variant, or
deleting an independently changed item is a conflict. Independently replacing
media and editing its source time/framing is also a conflict, even though the
fields are distinct; so is independently retiming a trimmed or split-edited
source clock. Newly introduced same-track picture and potential audible
interval overlaps absent from both branches are refused (actual J/L handles
use the same effective view and exact half-open 48 kHz sample lattice as the
nested audio engine, including a single duplicated sample). Existing intentional
overlap is retained; independently displaced edges may not erase a clip's PCM
window.
Combined normal dated-media intervals and ordinary forward linked
picture/audio handles must remain in bounds; no automatic media retime or
timeline conflict repair is guessed.

Conflict paths identify authored source/track/clip/property IDs, with size-
bounded base/current/incoming summaries and total count. A valid candidate
preserves the existing live root ID, publishes a new monotonic revision, and
uses the same isolated descendant-fork, track lock, source bounds, template
override and external binding guards as version restore. It never rewrites
unrelated users of a shared descendant. `apply_sequence_revision_merge`
requires the exact deterministic whole-project/request plan SHA-256; stale or
conflicted plans do not modify IDs, project state or history. Success is one
undo entry; an already merged graph is an exact no-op. Named base/incoming
records remain immutable. Merge does not introduce new serialized schema
fields or claim network collaboration/automatic branch inference.

Limits: 16 MiB per encoded source payload, 64 MiB aggregate input payload,
64 nested merge-value depth, 1,000,000 same-track overlap comparisons and 128
reported conflict rows (with uncapped count under those admission bounds).
Normal media replacement and authored numeric effect edits are now permitted
in the scoped canonical in-memory edit allowlist, with the ordinary guard.

Native `sequence_revision_merge` verifies disjoint picture and audio
department edits merging across an actual historical shared-child fork, exact
rendered f32 frames, every strict PCM sample, preserved projected IDs,
unrelated live child instances, stale digest, no-op remerge, save/load and
undo/redo. Negative tests cover same property edits, a new same-track picture
overlap and a new audible overlap between actual separately edited PCM cuts,
concurrent collection order changes, actual media replacement versus trim,
and changed linked-source topology.

### Exact mixed linked/unlinked whole-range extraction

`plan_linked_range_extract` / `apply_linked_range_extract` close one explicit
half-open picture frame range on a named sync-track set. This fills the gap
between the existing generic ripple splice (which cannot alter persisted A/V
links) and linked-only ripple trim (which rejects ordinary material). The
planner uses the authoritative integer frame/48 kHz lattice already used by
persistent A/V links. All selected tracks must be unlocked. Every affected
linked group's complete set of picture/sound members must belong to the scope
and must share one whole-material operation; delete complete contained groups
and shift complete downstream groups together, preserving source ticks and
stable surviving IDs. Independent sound edges crossing the range, incomplete
track scopes, and partially intersected clips refuse the edit rather than
truncate handles; razor/align the desired boundary first with existing tools.

Ordinary affected picture clips require exact frame-interval geometry; ordinary
sound-only clips require an exact 48 kHz interval/source-in. Ordinary media or
nested clips which may carry audio can shift only by an integral native sample
count. A fractional-frame-to-sample displacement therefore requires a linked
clock or a different range; no cumulative rounding of an unlinked sound start
is guessed. Earlier unlinked L-cut tails are evaluated before treating their
picture as unaffected. Whole media, generator/text/shape and supported nested
sources retain source windows and clip-local effects/keys. Transitions,
ambiguous scoped IDs, managed multicam/transcript clocks, opaque/live
cross-layer bindings and global camera/light clocks fail closed where their
semantics would be affected. Manual (not transcript-derived) caption groups
retain the identity of every surviving cue and remove only explicitly extracted
cues. Clip-local properties travel; track/master automation remains anchored to
the existing timeline and is explicitly disclosed in the plan.

`marker_mode` is mandatory: `preserve` leaves all global markers fixed, while
`ripple` removes point/whole-range markers contained in the extraction and
moves frame-aligned downstream markers by the exact delta. A marker range
straddling a cut is refused rather than silently shortened. The explicit track
scope does not implicitly change a protected unselected track.

The read-only plan lists all affected clip/group/marker IDs and old/new exact
clock positions, blockers or a deterministic full-state SHA-256; application
requires that exact reviewed digest, validates the complete candidate project
and creates exactly one undo entry. Explicit removal of caption membership,
grade bindings and saved ungroup-origin metadata is included in the plan;
material/markers entirely before the cut stay unchanged even when off-grid.
No persisted model change. Empty plans are
true no-ops; failed/stale plans never mutate the live project. Bounded scope:
64 tracks, 8,192 changes, 32,768 live layers, exact integer/NTSC rates and the
existing 256 MiB streamed plan-state budget.

Native `av_links` regressions add a real FFV1 source with ordinal frames and
independently parsed signed 16-bit stereo PCM at 30000/1001 fps. They cover
mixed linked dialogue, ordinary B-roll, independent sound, manual captions,
explicit markers, an excluded locked track, independently placed picture
reference, every sample before/after/inverse/reload, explicit lock/cross-scope,
partial-range and live-binding rejection, stale state, fractional unlinked sound
refusal, and an earlier L-cut whose picture ends before the extraction but
whose sound does not. This profile does not claim arbitrary partial clip
extraction, transcript or multicam ripple, or cross-rate nested rendering.

For a fractional NTSC extraction, an existing whole linked sound may
shift only if its projected 48 kHz length and relative sample offset to
the picture anchor remain unchanged. The integer oracle includes both
a one-sample sync drift (picture shift -1601, sound shift -1602) and a
one-sample length increase (3203 to 3204 samples), which are refused
without touching source geometry or history.
The ordinary-clip early shortcut also checks actual PCM placement. A
nested sound ending nominally at sample 3203.1 is earlier than record
frame 2 (3203.2), yet its exact ceil interval contains sample 3203. A
five-frame extract from frame 2 would move later linked sound onto that
audible sample; native PCM marker fixture verifies the collision is
refused instead of silently double-mixing it.

#### Linked edit audible occupancy

Linked move/trim/roll/ripple and duplicate retain their existing picture-track
occupancy guards and additionally check actual potential sound occupancy on
native 48 kHz samples. An unlinked J/L handle is evaluated with the audio
engine's effective audio view, including an earlier L-tail that extends beyond
its visible clip. Unlinked flat media uses its legacy floor-start / floor-
duration placement, while nested and persistent linked sound uses the exact
half-open ceil lattice. Within the existing picture-overlap tolerance, a fractional interval
that contributes no ordinary sound sample remains admissible; even one actually duplicated nested
sample is rejected. Unverified unmuted media is conservatively considered
potential sound rather than assumed silent. Ripple also refuses an earlier
unlinked audible tail crossing the selected sound-member boundary.

Native regression uses real signed PCM16 impulses and an independent full
sample placement oracle: linked move/duplicate/ripple into an earlier ordinary
L-tail refuse atomically; two otherwise identical clips ending 0.1 ns beyond a
sample boundary demonstrate the distinct actual ordinary/nested occupancy.

### Independent authored canonical picture cadence (schema 16)

The source bin accepts an explicit integer or exact NTSC rational `fps` when
creating a same-canvas canonical source. A differently rated reusable source
evaluates its native picture frames by presentation hold: parent-local time
maps through source in-point/rate, then floors to an authored picture tick.
Audio remains continuous on the 48 kHz source clock, not snapped to picture
frames. Nested decode demand and frame-cache identity include each child's
owning source rate. An independently rated branch uses original media and a
strict rational FFmpeg grid, not preview proxies, libav/draft seeks or a
short-buffer last-picture substitution. Same-rate legacy placement is unchanged.

Cross-rate source import, replacement and multi-source conform require explicit
`allow_cross_rate:true`; the conform plan identifies old/new rates. Changing
project FPS underneath canonical definitions or detaching a differently rated
linked DAG is refused. Saved versions and merge correspondence retain authored
canvas/cadence, and older readers cannot open independently rated projects.

Initial supported profile is same canvas, forward non-retimed media inside
canonical definitions, no nonlinear source clocks, project frame-blend conform,
registered reframe/EXR/temporal contracts or bound projective roto, and no
independently rated code clips. Existing stereo nested audio restrictions apply;
there is no new audio time stretching, optical-flow rate conversion, cross-canvas
layout or native multichannel nested routing. The regression
`sequence_rates` compares original lossless frame ordinals on independent
25/24 Hz references against a 30000/1001 Hz record timeline with an integer
picture-address oracle, and compares the continuous stereo sample payload
against independently authored signed 16-bit codes before/after persistence.

### Explicit half-open reverse picture clock (schema 17)

The previous media reverse mode is retained for compatibility. To obtain
the correct half-open picture interval, choose
`set_time_mode(mode="reverse", picture_clock="half_open")`. Source frame
addresses are on the exact authored record cadence, decoded from source-zero
rather than re-seeking to a new in-point. A six-frame source interval displays
5,4,3,2,1,0 once each, not 5,5,4,3,2,1. Reverse is defined on Kimo's
original-media rational conformed grid (not a native-camera ordinal when the
camera rate differs). Missing source frames fail rather than clamping to a
short decode window. Preview/seek/cache use the same original grid.
Audible clips additionally admit an exact 48k sample start/in/duration
interval. Stereo and explicit native discrete tape routes reverse that
complete half-open sample interval. No implicit schema upgrade or reverse
profile transition occurs for old projects.

Initial profile: direct top-level video media, unity speed, no competing
retime/optical flow/posterize/echo/registered source clock, source bounds
and exact frame lattice, no unverified transition handles. Mute sound or
use exact sample-aligned edits; unsupported audio processors, J/L offsets,
and nesting the reverse profile fail closed. Legacy EDL/FCP/OTIO interchange is refused until the reversed interval is printed, since its reverse flag alone cannot preserve the new picture clock. Split and reverse head/tail
trim maintain the original source-zero phase. Unreviewed automated source-window changes fail closed instead of reinterpreting the reverse trim. The regression
`reverse_picture_clock` renders original distinct lossless picture ordinals,
asserts exact signed stereo PCM independently, and checks scrub windows,
split/trim, undo, schema/reload, and the unchanged legacy endpoint behavior.
The existing actual `surround_native_tape_stdio.py` movie fixture also
compares the complete reversed 6-picture/6-channel PCM interval and crop.
