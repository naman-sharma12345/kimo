# Carl engine quality-first milestone

Base: `lisa/engine-production` at `9784dd8`. Scope: engine only; desktop UI unchanged. Windows is the deployment priority; Linux is the available validation host. Preserve correctness on ordinary CPU laptops and support scalable GPU paths; neither Windows nor discrete-GPU runtime performance is claimed here.

## What this milestone actually adds

- Editing: transactional command failure handling, stable overlap paint order, synchronized insert and frame-addressed roll edits across tracks with source-handle checks.
- Source review: exact original-media SDR preview mode; proxy verification uses per-frame VFR presentation timestamps and checks HDR declarations; generation-scoped transport and fused byte-exact draft packing.
- Deliverables: verify staged jobs before replacing an existing master, route authored audio track changes through the mixer, optionally attach synchronized PCM/Opus to transparent ProRes/VP9 movies.
- Compositing: true projected-pixel overlap for full-quality rotated reductions, alpha-aware signed/extended-range math, twelve Porter–Duff graph operators.
- Finishing: signed-HDR blur precision and buffer reuse; bounded known-Gaussian PSF restoration, with explicit color encoding and alpha confidence.
- Motion: correct backward offset loops, linear-time dense key merges, editable XYZ rails for layers/cameras, persistent 3D membership across zero depth.

## Reference projects / upstream scope

Inspected the repository's existing Craft parity backlog and source paths; also resolved upstream public `main` revisions on 2026-12-26: [EffectCraft 4d57c38](https://github.com/storytold/effectcraft/tree/4d57c38aa7eb10e184dc8c2d9525de24b168fdca), [FilmCraft 4ef95a7](https://github.com/storytold/filmcraft/tree/4ef95a732e822f78ff1aef9b28add26af7b1e263). Both upstream workspace manifests and NOTICE files offer MIT OR Apache-2.0; brand assets have distinct restrictions. No upstream source, assets, dependencies, or trademark material were newly imported in this milestone. Preserve existing vendored notices and source provenance when porting new modules. The upstream gap documents themselves state that they have no established head-to-head fidelity comparison against Adobe. This is inspiration, not proof of parity.

## Next quality gates (prioritized)

1. Full layer-dependent effect host: scoped safe host context, exact effect-instance identity, source-versus-effect/mask semantics, correctly provided temporal properties, camera/light/shutter, auxiliary depth/object IDs, file/mask/path/gradient parameters. Explicitly distinguish signed scene-linear support from display-range effects, testing HDR and soft mattes per effect. Do not advertise unavailable host inputs.
2. Preserve truly discrete studio multichannel audio. FilmCraft-derived `channels.rs` already provides native routing and panning; Kimo's current six-channel output route first mixes to stereo. Add explicit six-channel bus plus track panning and output layout; six isolated sample-aligned impulses are the acceptance fixture.
3. Frame-accurate four-reference trim/slip proof and source handle availability, including true VFR and A/V-linked tracks. Extend coordinated splices to timeline command paths still operating independently.
4. Real project workflow corpus: creative editorial, VFX compositing, HDR delivery, animated 3D scenes, surround film sound, media relink, recovery, and reproducible export. Use licensed/synthetic media, matched formats/settings, independent output verification, and blind output review. Record quality before throughput/latency, memory and GPU utilization. Test on Windows ordinary laptop and discrete GPU, plus Linux reference host.

These gates are incremental; the milestone is not a claim that Kimo exceeds Premiere Pro or After Effects in all workflows.

## Expanded feature-film target (owner direction)

DNEG publicly describes a production pipeline combining commercial software with in-house and open-source tools ([DNEG VFX](https://www.dneg.com/vfx)); this is the class of workflows we target, not a claim to have replicated its private pipeline. Treat the following official product capabilities as distinct benchmarks:

- [Foundry Nuke](https://www.foundry.com/products/nuke-family/nuke): scalable node-based image processing, multichannel and deep compositing, OpenEXR, projections and USD interchange. Kimo needs losslessly handled named render passes, explicit depth samples, robust color/alpha, holdouts, tracking and repeatable shot graphs.
- [SideFX Houdini FX](https://www.sidefx.com/products/houdini/fx-features/) and [Solaris](https://www.sidefx.com/products/houdini/solaris/): procedural geometry, physical dynamic simulations, USD scene assembly, look development, lighting and distributed work. Kimo needs separately validated particles, volume/fluid, rigid/soft-body and cloth solvers, procedural assets, scene interchange, render passes, and controlled CPU/GPU parity.
- [Autodesk Maya](https://www.autodesk.com/products/maya/overview.htm) and [rigging overview](https://www.autodesk.com/solutions/media-entertainment/character-rigging-software): rigged character and creature animation, skinning, IK/FK, animation layers, assets, materials and renderer-independent interchange. Kimo needs skeletons/skin weights, animation curves, camera and lens exchange, editable 3D scenes and robust interchange, not only 2.5D layers.

Use permissively licensed upstream projects and established standards wherever actual integration improves outcome; verify the license of the specific version/module (including transitive dependencies), retain attribution, and distinguish standalone tool integration from linked code. Allocate acceptance by complete workflow, not by checkbox count. Track unsupported capabilities plainly. The first phase-2 candidates are genuine named AOV compositing, VFX effect host safety/color context, OpenUSD camera interchange, discrete surround delivery, source trim/slip evidence, and coherent multi-track editorial changes.

## Local golden comparison provenance

The pre-change branch and phase-1 integrated branch were independently built in separate worktrees on the Linux host, with Rust 1.99.1, CMake 3.31.10, FFmpeg 7.1.6 and the same unoptimized test profile (`CARGO_PROFILE_TEST_DEBUG=0`, `CARGO_INCREMENTAL=0`). Both generated exactly the same float hash `1b80a7aa475a0fb1` for `scene3d` at 0.1/0.5/0.9 versus the checked-in `22480d58c8fb8632`; the byte RGBA8 hash remained exactly `e393a6b57485191d`. No image golden was re-pinned. This confirms the local-profile discrepancy was already present in the input branch, not an observed new change from these commits; a release/gate-profile and Windows reproduction remains a separate check.

Phase 1 caught and corrected the test expectation about undo/redo reseeding the transient ID allocator at a floor of 1000; the corrected regression independently checks serialized project content plus the actual allocator contract and passed all nine timeline cases. Existing export cancellation race and lost encoder stderr were also identified by combined legacy tests. The phase-2 corrections preserve the original error and in-flight chunk visibility rather than weakening the tests.

## Phase 2 implementation and validation

Second-wave engine paths: named flat multipart OpenEXR extraction with registered windows and bounded per-part reads; safe/scoped EffectCraft host and exact effect-instance temporal sampling; correct managed float/gamut context; animated OpenUSD camera export plus validated baked-pose import bridge; native and explicitly routed stereo stems in a discrete 5.1 PCM24 master, including sample-clock/gap and no-clobber checks; four-picture VFR trim monitor and coordinated multi-clip source slip; export worker/encoder cleanup and cancellation/diagnostic fixes; explicit rejection of audible/unknown nested compositions before publishing audio rather than delivering silence. Full recursive nested audio, full scene/deep EXR interoperability, and long compressed-source temporal dependency windows remain open. The new tools' individual docs describe exact contracts.

Validation on Linux x86-64, Rust 1.99.1/CMake/FFmpeg above: default-feature engine and actual MCP process compiled; 26 targeted integration suites ran, **130 passed, four ignored by test declarations, one existing golden-profile mismatch** as independently reproduced above. Three targeted native unit tests (hybrid worker ownership, actual encoder reap and effect-host nested unwind) passed; six HDR-blur raster tests passed. Both earlier export test failures (in-flight cancellation and encoder diagnostic retention) pass in the final build; five export SIGKILL/recovery tests pass. Four actual MCP stdio proofs pass: `alpha_movie_audio_stdio.py`, `export_job_publish_stdio.py`, `surround_master_stdio.py`, `nested_audio_guard_stdio.py`. Camera export test used independently installed OpenUSD 26.11 and observed max projection error 0.000036869 pixels. Native HDR/EXR tests include independent signed/alpha numeric checks and malformed-file cases. `tests/gate_check.py` passes 509 entries (100 fast, 396 full, 13 helper; no explicit skip entries). The full gate and Windows/GPU hardware runtime are not run; test manifest completeness is not full test execution. One concurrent unit+integration build was terminated for resource limits; serial/partitioned builds succeeded. No image hash repinning, UI modifications, new mandatory library dependencies, or claim of Adobe/feature-film software superiority.

Performance observations are component-level microbenchmarks on the available Linux host, not full application/competitor benchmarks: draft RGBA packing at 4K→1080p 56.6 ms→9.1 ms on identical output, dense insertion of 16,000 chronological animation keys ~280 ms→1.24 ms in an isolated equivalent-output benchmark. VFR fixture preserved all 25 original presentation timestamps (old route shifted eight). Reproduce on named hardware before claiming release throughput.

See [editorial acceptance](EDITORIAL_ACCEPTANCE.md) and [feature-film VFX acceptance](VFX_ACCEPTANCE.md) for prioritized complete workflow tests and remaining tool coverage.

## Phase 3–4: studio engine and delivery integrity

The subsequent development waves deepen complete workflows rather than adding
unconnected tool names:

| Workflow | Implemented and tested scope | Remaining boundaries |
|---|---|---|
| Editorial | Nested picture and audio sequences retain source trims, rates, local clocks, paint order and alpha; canonical reusable sequence assets have independent trimmed instances, stable materialized IDs, cycle rejection and atomic updates. Dailies alignment uses bounded normalized FFT correlation and multiple regions; nondestructive timecode/audio sync and multicam segment recipes. | Broader linked edits, nonlinear retimes, media interchange and full VFR/proxy conform remain to qualify. |
| Sound | True recursive nested stereo mix; exact PCM sample clock including final partial mux packet; typed discrete 5.1 submix DAG, per-speaker trim/automation, FIR latency compensation and one linked master limiter. | Higher-channel/immersive layouts, standards-qualified loudness/true peak, commercial plug-in hosting and full audio-post interchange. |
| Effect host | Verified source, pre-effect and post-effect staging with real temporal media inputs, including bounded VFR/long-GOP/proxy alignment; managed low-alpha HDR. | More host-supplied parameters, audio-reactive and specialized temporal effects require independent qualification. |
| Compositing | Native deep scanline OpenEXR read/write, multipart selected deep parts with flat siblings, registered union windows, NONE/RLE/ZIPS, sample merge/flatten and holdouts; real opaque Scene3D depth, label IDs and coverage drive mattes. | Deep tile/mipmap variants, additional channels, transparent/deep scene buffers and broader production interchange. |
| CGI | Static OpenUSD export and strict optional SDK import with pixel-identical reference roundtrip; native weighted hierarchical linear and dual-quaternion skin geometry, joint poses and normals; static USD geometry bake. | Live animated skin interchange, constraints, simulation, 3D rendering scalability and full USD material/scene semantics. |

The detailed support contracts are in the corresponding feature documentation.
Reader schema 4 protects canonical shared sequences, authored surround graphs,
and native Scene3D object-label/auxiliary-channel semantics; unsupported
foreign live-rig descriptors are rejected at the older timeline geometry
boundary rather than silently converted to empty geometry.

Linux phase-3 integrated baseline: 27 targeted engine suites yielded 141
passing tests, two declared ignores and one golden-registry test containing
two known fingerprint differences. The nested-composition golden correction
is grounded in a direct grouped-versus-ungrouped exact float and RGBA8 proof:
the new group output equals the original ungrouped picture, and restoring the
old representation reproduces the original darker alpha. The independently
reproduced Linux Scene3D float hash noted above is now OS-qualified for the
three affected rows; the Windows canonical and exact RGBA8 references remain
unchanged. Five actual MCP stdio workflow proofs passed, including a nested
15-frame lossless A/V export with 30,000 exact stereo samples and final-sample
verification. The SDK OpenUSD and OpenEXR reference paths were exercised
independently, not merely checked against the engine itself.

Full GitHub CI of the preceding published checkpoint
[`eb5c1f4`](https://github.com/naman-sharma12345/kimo/actions/runs/52001103060)
failed the engine test gates on Linux and Windows, even though the app test
gates passed. Subsequent corrections include session-aware bounded allocations,
exact persisted floating-point clocks, actual Windows-native temp paths and
process-tree cancellation, portable fixtures, runtime AV1 encoder selection
with decoded-output proof, effective cached font face/variation handling,
audited project path resolution, and strict registry/source contract checks.
They are candidates for a fresh native Windows/Linux CI run; a local result
is not evidence that a Windows runner or GPU passes. No failing test is
excluded to declare success. File format support and professional superiority
are separate claims; continue to measure the latter with representative
licensed/synthetic projects, matched output settings and independent review.

The final pre-push phase-4 candidate compiled successfully in the default
Linux profile. Eleven focused integration suites had 144 passing cases and
three failures initially; the three failing cases were corrected and rerun
against the integrated engine successfully, with the original 144 passing
outcomes retained (147 distinct cases passed across those runs, one declared
ignore). The corrections test the actual nested precomp traversal, genuine
typed auxiliary checkout rather than invented bitmap depth, and per-glyph
projected contour coverage against the resolved font. The recipe and golden
frame suites both passed in full. The process-ownership and FFmpeg prerequisite
proofs also passed, including an actual AV1 decode. A separate development
MCP rebuild was interrupted by local memory pressure; the successful
integration tests are the pre-push gate here. A fresh native Windows/Linux
full CI run remains necessary.

## Phase 5: exact editorial, sound-post and studio interchange

This checkpoint advances six actual engine workflows:
- Opt-in persistent picture/sound links use an integer rational tick lattice,
  exact projected sample boundaries, coordinated trims, roll/slip/move and
  scoped ripple, with atomic lock and source-handle failure. Retained PCM
  remains sample-identical across fractional-frame edits and save/reload.
- Strict audio-post AAF interchange carries local PCM source descriptors,
  sample-grid J/L edits, overlapping lanes and gain, with explicit unsupported
  processing and linked-state checks. It is not a general AAF/DAW certification.
- Authored surround delivery measures the actual PCM24 output with weighted
  absolute/relative loudness gates and flushed true-peak reconstruction;
  uniform-gain normalization is verified before atomic master replacement.
- Genuine ONE_LEVEL tiled deep OpenEXR, mixed multipart and explicit named
  color/alpha routing, with shared registration and bounded raw chunk/strip
  processing. MIP/RIP and unexplained channel semantics remain refused.
- Signed camera-space surface normals from actual visible triangles plus a
  geometry-facing matte; bitmap-only or unsupported stage requests fail
  closed instead of fabricating a normal pass.
- Actual animated rigid-joint USD UsdSkel export, with named reusable rigs,
  LBS/DQ and key arcs, independent SDK deformation and continuous-time bounds.

Full integrated Linux targeted validation completed: 15 test suites, **74
passed, zero failed, zero ignored**, including actual FFV1/PCM linked edit and
AAF tests, deep EXR (18 cases), auxiliary surface channels (11 cases), native
UsdSkel SDK checks, legacy audio hashes, registry and all frame/project goldens.
Only the actual tool registry was updated (622 tools, no frame/project baseline
updates). The actual stdio engine built from this compiled core passed the
surround delivery proof: 156,000 six-channel frames, normalized -22.999997
LUFS vs independent FFmpeg -23.0 LUFS; -10.49296 dBTP vs independent -10.5
dBTP; failure preserves the old master.

A Windows-specific repository checkout blocker was corrected without changing
auxiliary renderer code: the platform reserves the AUX filename even with
a Rust extension. The file was moved byte-identically; the Windows runner
then completed checkout successfully. The fresh full cross-platform CI must
still finish; no native Windows/GPU efficiency or competitor parity claim.

Original Kimo-only synthetic visual proof is reproducible using
`tools/validation/studio_motion_evidence.py` (beauty, camera Z, object ID and
30 distinct decoded H.264 motion-preview frames). See
`tools/validation/native_normals_proof.py` for registered surface normals.

The integrated native normals proof additionally passed official OpenEXR SDK
readback of 191,555 covered vectors at 768×432, with maximum unit-length error
1.14e-7 and independent analytic camera-vector coordinate error 3.21e-8.
An FFmpeg PIZ decoder returned success despite reporting a partial block
failure; the proof now refuses such partial fallback decodes and prefers
the independent SDK. Original signed normal and coverage EXRs are preserved.

## Phase 6: durable editing and advanced studio operations

Implemented:
- Explicit crash-resilient autosave journals with immutable checksummed
  generations, bounded retention, original media bases and exact undo/redo.
  Real process termination, corrupt-newest fallback, storage failure/flush,
  tentative MCP expectation rollback, and fresh-session recovery are covered.
- Lossless intra-frame H.264/MOV source conform for explicitly supported
  original YUV media, using exact native presentation intervals, rational CFR
  ticks, independently decoded byte equality and retained supported color tags.
  Continuous aligned audio can be verified at 48 kHz PCM; discontinuities and
  unsupported source/color clocks refuse rather than silently shifting.
- True six-channel linked peak/RMS dynamics with hard/soft knee, attack,
  release, compensated lookahead, post-fader sidechain keys, and exact crop
  state. No invented key route or multichannel upmix.
- Verified actual native geometry motion vectors from the currently visible
  surface to the selected temporal target with continuous projected visibility,
  camera and object clocks, identity/holdout occlusion, separate validity,
  and a motion speed matte. Unsupported temporal or graph contexts fail closed.
- Simultaneous deep stacks through one bounded optical sweep, up to 16
  registered originals, including multiple deep holdouts and actual tiles.
  Source multiplicity matters and cannot be reconstructed from flattened
  or pairwise-merged intermediates.
- Native animated sparse blendshapes combined with LBS/DQ skin deformation,
  evaluated native geometry and standard editable OpenUSD BlendShape output.
  Actual SDK checks compare the original placed rigs at multiple times;
  no general DCC import, arbitrary topology changes, or drivers are implied.

The real MCP process verifies accepted/rejected expectation durability,
exact journal history recovery, and authored six-channel sidechain graph
against an independent sample-domain oracle (including exact crop/reload and
invalid dependency rejection). The integrated engine's lossless conform
proofs compare 8-bit and 10-bit native decoded pictures against the independent
presentation-interval reference; the SDK checks actual blendshape animation
points and normals and existing frame/project golden appearance stays exact.

The complete integrated Phase 6 Linux check yielded **95 passing tests, zero
failures, one intentionally ignored subprocess-helper entry** (the parent
actually invokes that helper in process-death tests). Both actual MCP stdio
proofs passed: accepted expectation transactions recover exact history and
reject tentative generations, and the linked RMS/sidechain graph matches
the scalar PCM24 oracle with exact crop/reload, muted key and invalid-route
refusal. The production motion proof verified 75,435 visible correspondences
and rejected/invalidated 2,083 current-visible target points, with exact
analytic signed displacement and occlusion validity. Official OpenEXR SDK
readback was performed on the original EXRs. Registry inventory is now 626;
the original frame/project goldens remain unchanged.

## Phases 7–8: usable editing and DCC handoff

Further native workflows now include exact coordinated linked razor/split,
duplicate and lift; strict same-rate picture CMX reel turnover with
verified source timecode/native presentation extent; time-referenced float
surround stem archives with bounded output admission; analytic two-bone
IK with explicit pole/reach/bend constraints; real rerasterized linear-light
shutter exposure with temporal holdouts; and registered deep crop/pad and
optical density depth slabs without flattening.

Phase 8 adds explicit canonical sequence lifecycle and verified cross-project
dependency closure, native-frame scene detection distinguishing hard cuts,
brief flash returns and supported gradual intervals, high-quality native
surround rate conformance with source-native timestamp gap handling, scene-linear
deep colorspace conversion preserving associated radiance, and sampled fixed-topology
OpenUSD point caches with exact native skeletal/morph geometry.

Integrated Linux phase-7 initial run: 101 passing targeted cases, three
failures. Two authoring/test-contract fixes and one production-sandbox
coordinate fixture correction were applied; all three originally failing
cases passed in the subsequent actual integrated suites. The actual
stem-archive stdio proof passed: exact float taps (including overs), exact
PCM24 reference, aligned crop, explicit key-only routing and preservation
of the prior master on a late strict-delivery failure.

The subsequent phase-8 integrated run passed **91 targeted tests, zero
failures, zero ignores**, including all three corrected phase-7 cases,
deep EXR 32, scene schema boundaries 7, physical shutter 9, scene motion
vectors 10, native scene detection 2, cross-project sequence 2, skin and
actual USD cache/rig/shape export, registry and frame/project goldens.
Actual stdio native sample-rate conversion also passed, including preserved
sample positions, verified full/crop hashes and real 192 kHz one-sample
timestamp-gap admission. Registry now has 642 tools. Only registry hashes
were updated; image/project golden baselines remain unchanged.

Real footage is addressed separately in
[stock footage provenance and observed clocks](reference/STOCK_FOOTAGE_SOURCES.md).
The native Windows/Linux complete gate remains distinct from these local
targeted tests. Media/FX features have intentionally explicit limits,
and user-facing superiority requires matched vendor workflows and output
quality comparisons, not simply more tools.

## Phase 9: raw maps, immutable assets and audio restoration

Static raw float EXR ST maps can now be explicitly registered to original
source and canvas coordinates, including separate validity, signed display/
data windows and bounded content-stamped reads. The warp uses
alpha-associated scene-linear samples, exact integer identity/translation
and explicit transparent border behavior; no color transform is applied to
the coordinate map.

Deep utility extraction preserves the exact native UINT/HALF/FLOAT channel
bits, including nonfinite utility payloads and signed zero, without
interpreting an arbitrary ID/position pass as color or opacity. Cross-project
sequence transfer can pin explicitly resolved font-face and cube inputs by
full content identity; missing or substituted originals refuse instead of
selecting fallback text or a stale LUT.

The authored six-channel noise-print restoration uses explicit selected noise
interval, shared spectral attenuation and phase-preserving weighted
overlap-add on the exact sample clock. Actual integrated stdio proof on a
deterministic stationary-noise fixture measured 23.206 dB noise reduction,
17.728 dB residual SNR improvement and -0.00203 dB test-tone gain, with
exact impulse placement, crop/reload and prior archive preservation. These
are that fixture's measured signal results, not a general speech-quality claim.

Real-footage validation exposed a slow-production encoder deadline: a single
short fixed encoder timer included expensive upstream frame generation.
The correction separates the finite session export deadline from bounded
per-pipe and drain operations; it does not make a dead or blocked encoder
wait indefinitely. Actual child-process tests verify timely failure/reaping
and a responsive encoder with a slow producer. Real direct export is
being independently re-exercised on the same saved stock project.

Initial integrated Phase 9 targeted suites yielded 69 passes and a
single tool-description first-sentence length failure, corrected without
dropping its raw-coordinate contract. The new STMap (7), pinned media
input (1), deep native channels (35), encode contract (5), external reference,
registry and full legacy frame/project golden checks all passed. Registry
has 644 tools; refresh the one description hash in the next actual build,
without rewriting image or project fingerprints.
