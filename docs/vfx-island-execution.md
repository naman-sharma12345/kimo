# Mixed VFX graph execution

The selected immutable DAG order is shared by graph evaluation and frame
admission. Previously, a single spatial node (for example, bloom) prevented
all of the pointwise branches in the same graph from being evaluated in
row stripes. The mixed backend keeps the existing topological order and
uses bounded stripes in contiguous eligible pointwise runs. It never
changes the declared operation or samples a spatial effect on an
unintentionally smaller canvas.

- Existing solid, blend, Porter-Duff alpha composite, explicit-channel
  matte, borrowed named input and mask-clip kernels are the stripe-compatible subset.
- Canvas-coordinate generators, different sampling footprints, global
  reductions such as current-quality auto mattes, and other full-canvas
  operations are materialization boundaries. Their existing full-frame
  implementation is used unchanged.
- A value consumed outside its local run is materialized in one full
  picture. A repeated input port and a branch reused later each count as
  distinct edges. The stripe evaluator borrows already materialized
  pictures without mutating them, holds every outgoing tile through its
  final local consumer, and copies only the completed stripe into each
  outgoing picture.
- The per-run memory bound is incoming live full pictures, plus all full
  outputs allocated before the stripe loop, plus the conservative tile
  frontier rounded up to full-frame units. Incoming frames are not
  released early in the estimate. The same global use counts determine
  lifetimes after the run. Retained recycle buffers, named external
  pictures and ordinary compositor/kernel scratch remain separately
  accounted by existing admission. Full-domain solver boundaries retain
  their shared whole-frame scratch charges (closed-form matte, projective
  roto and Poisson patch), never tile-scaled.
- A run is tiled only if its estimated peak is strictly better than the
  corresponding full run. A mixed plan uses the old executor if its
  overall conservative frontier is not lower. A failed admitted tiled
  run returns its error, rather than retrying with unadmitted memory.
- Stateful/temporal operations and graph exposure continue to use the
  previous whole-frame execution contract. Exact diagnostic reference:
  `KIMO_VFX_TILES=off`.

## Spatial dependency contract

Pixel-local, absolute-canvas, bounded-neighborhood, spatially mapped,
global and temporal dependencies are distinguished explicitly. In this
milestone only the existing pixel-local class executes in stripes.
A future bounded-neighborhood operation must declare its halo per input
and use absolute canvas coordinates and true image boundary handling.
For example, the qualifier's fixed grow/blur footprint is the sum of
the morphological radius ceil(abs(grow)) and Gaussian radius ceil(3*blur)
when blur exceeds 0.05. The backward composition of two such operations
must add the support, not merely take its maximum. Animated or expression
parameters need a proven support bound across the admitted render span.
Signed HDR vector maps and UV displacement are not safe to bound by
a nominal normalized displacement magnitude. No unchecked halo
truncation is implemented here.

This is CPU RGBA32F execution infrastructure, not a new artistic effect,
GPU rendering claim or general film-export speed guarantee. Tests compare
complete float bits across mixed graph outputs and existing full evaluation,
including multiple exits, named aliases, odd-sized edges, bloom and
global auto masks. Integration tests sample actual allocation peaks and
verify strict UHD admission constraints without rendering an unbounded job.
