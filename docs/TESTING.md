# Local iteration

Work in coherent batches. Pick one command from the repository root for
the feedback you need. Running all three after every edit wastes time.

| Goal | Command |
| --- | --- |
| Check the core library without linking executables | `cargo kcheck` |
| Check one behavior in a development build | `cargo ktest engine_fidelity shutter_does_not_lose_its_identity_sample` |
| Exercise one integration suite | `cargo ktest engine_fidelity` |
| Verify optimized output at a milestone | `cargo kproof engine_fidelity --test golden_frames` |

`ktest` and `kproof` require the test file name without `.rs`. A second
argument filters test names. Check that the runner reports at least one
test. Group related suites in one invocation with additional `--test NAME`
arguments. For a library unit test, use
`cargo test --locked -p kimo-core --lib NAME`.

`ktest` uses the development test profile with debug symbols disabled for
kimo-core only. Assertions, overflow checks and the default features stay
enabled. Its first run can still be expensive. Reuse the same profile and
feature set while iterating. If you already need a test, skip the separate
check. Save optimized renders, CLI/MCP rebuilds and cross-feature validation
for a complete change. Avoid concurrent Cargo builds sharing a target
directory because they queue on its lock.

The shortcuts are defined in [Cargo config](../.cargo/config.toml).
They leave release settings and the standard gates unchanged.

# Standard gate

`tests/gate_fast.sh` (every push) and `tests/gate_full.sh` (phase boundaries) wrap
`tests/gate_run.py`. The rust legs of both tiers are:

1. `cargo test --profile gate -p kimo-core` - ALL targets: lib, every integration
   test under `crates/kimo-core/tests/`, and doc tests. Never gate on `--lib` alone:
   a lib-only run lets integration and golden-hash regressions hide (on 2026-10-16 the
   hero_pipeline and sdf_contour_frames frame-hash tests drifted for weeks because
   those files were not listed in `tests/gate_manifest.txt`; the manifest's per-test
   rust steps are kept for per-suite timing, but the manifest is no longer what makes
   a test run - cargo discovers every target).
2. `cargo test --profile gate -p kimo-core --features mesh-import,flat-sah,material-textures`
   - every feature whose test binaries the machine can build and run, plus
   `cargo check -p kimo-core --features gpu3d` for compile coverage of the GPU path.
   Two exclusions, both deliberate: `native-ocio` requires OCIO 2 headers
   (`OCIO_INCLUDE_DIR`); `gpu3d` test binaries OOM small gate machines at link time
   (wgpu static link; measured SIGKILL at 1.5 GB free on a 2 GB box, 2026-10-16) - on a
   machine with the resources, add both to the test run. `--all-features` is NOT the
   command for these reasons.

Golden frame-hash tests (hero_pipeline, sdf_contour_frames, future render fixtures)
pin exact pixels. When a shading change legitimately alters output, re-pin only after
dumping the gated frames (the tests' `KIMO_*_FRAMES` env vars) and visually inspecting
them; the re-pin commit message must name the causing change and the old/new hashes.

Accepted approximation thresholds are documented at the assertion site, e.g. the
split-sum IBL vs Monte Carlo ceiling (5.49% relative at grazing dielectric, assert
band 7%) in `crates/kimo-core/src/threed/lighting_stage.rs`.

### Exact platform-qualified Scene3D frame hashes

The established `scene3d@0.1/0.5/0.9` fixture has two exact raw-float hashes: the historical Windows pin `22480d58c8fb8632` and confirmed Linux pin `1b80a7aa475a0fb1`. **Both** retain exact RGBA8 `e393a6b57485191d`. All other golden frame, project and registry values remain exact and unqualified. The comparator qualifies only these three identified raw-float rows on Linux; an arbitrary new hash is a regression. Linux golden updates preserve the canonical Windows values and refuse a changed qualified Scene3D value until reviewed.

Evidence: CI run 52001103060 passes `golden_frames_registry_and_projects` and cached golden equality on Windows, while Linux reports exactly these three raw-float mismatches against the Windows pin. Independent Linux tests before and after the engine changes produce the same Linux hash. Recompiling the original renderer source from commit 71df481 (which introduced the canonical pins), using the exact same current engine frame/camera types and golden fixture, produced bit-identical raw Scene3D source-layer buffers to the current renderer (FNV-1a64 `ac0c71ddad1af059`, zero changed components) in both debug and optimized builds. Independently recompositing that source layer over the golden backdrop reproduces the Linux full-frame hash exactly. Replacing just the original sRGB float power with a double-power implementation at the same exponent changes 31 float components by at most 5.96e-8 while leaving all RGBA8 bytes unchanged, demonstrating sensitivity to floating-point math implementations. The exact historical cross-platform float rounding sequence is not recovered; the observed Windows and Linux outputs are individually pinned rather than accepting a general numerical tolerance. The original Windows baseline file remains unchanged.
