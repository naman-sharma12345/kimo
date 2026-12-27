# Opt-in exact parallel native joint compositing

The default native joint compositor, ray traversal, material/sampling math,
and typed errors remain serial and unchanged. To evaluate the optional bounded
pixel-band path, start the engine with `KIMO_NATIVE_RAY_PARALLEL=1` and use
`KIMO_THREADS` to cap workers. This applies to prepared native joint
CG/plate/shadow renders and sequential native facility/held-plate taps, not
other renderers, geometry compilation, any-hit ordering or parallel taps.

Each pixel's fixed grid, camera/receiver depth tie, beam/shadow operations,
texture lookup and f64 accumulation order remain unchanged. Workers borrow
nonoverlapping portions of the one output plate, and the same immutable
prepared geometry, lighting and texture set. Only dynamic integer counters
reduce across workers. A successful frame must preserve exact F32 pixels and
all original visibility, ray and actual traversal-work counters.

The existing per-frame (or held-exposure remainder) traversal allowance is
never replaced by a per-worker limit. A query can charge at most every BVH
node and every triangle once; each spatial subpixel has at most one closest
query and one exclusive beauty or receiver light path. The sum of conservative
worst-case local credits must fit the remaining global allowance before a
parallel wave starts. On join, only actual work spent is subtracted. If
there is insufficient conservative credit for another meaningful wave, the
untouched suffix runs on the original serial path with the full remaining
allowance. No partial frame publication, retry, lower sampling or hidden
quality reduction. All scoped workers join on failure/cancellation; a
worker-start failure refuses the unpublished frame.

Explicit 2 MiB worker stacks plus a conservative 64 KiB/worker overhead
estimate and 16 B/pixel native decoder-queue growth margin must fit effective
session/process and available host headroom. These are conservative admission
estimates, not additional full-frame allocations, held allocator credits or
measured RSS. Inadequate optional headroom falls back to the untouched serial
suffix. Existing actual heap accounting, hard memory backstop and call
cancellation remain. Workers inherit the caller's cancellation and session
scope, never launch nested parallel pools.

Only when explicitly opted in, `parallel_execution` adds objective scheduler
telemetry (requested and actually used workers, wave/parallel/serial pixel
counts, maximal admitted traversal credit, stack/overhead and estimated
queue-margin bytes). Default result fields do not change. Native full-quality
same-binary validation compares the actual strict-ingested working RGBA F32
payload, exact lossless encoded EXR reference and all original counters;
thread/timing observations are not a claim of general GPU, release-build,
movie-length or universal performance.
