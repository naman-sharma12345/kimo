# Deep Glow rendering

The default CPU renderer processes contiguous RGB channels for each
Gaussian tap. Horizontal edges repeat the nearest pixel. Vertical taps
read whole rows. The order of floating-point additions for any one
channel stays the same. The RGBA Gaussian diagnostic uses this kernel too.

## GPU opt-in

For a local CLI build on Windows, use PowerShell from the checkout root.

```powershell
cargo build --locked --release -p kimo-cli --features kimo-core/gpu2d
$env:KIMO_GPU_GLOW = "1"
target/release/kimo.exe call gpu2d_status
```

The same feature flag works with `-p kimo-mcp`. Set the environment
variable before starting the process. Leave it unset to use reference
CPU rendering. GPU processing applies to `glow` in Deep mode (`mode: 1`)
at full and half resolution. No saved project setting changes.

The GPU receives one packed RGB bright pass. It runs both axes of each
Gaussian and accumulates the tinted components before a single readback.
The process reuses the adapter, device and compute pipeline. A single
frame occupies the GPU slot at a time. Thresholding, color conversions,
alpha compositing and half-resolution resampling remain on the CPU.

The renderer uses the CPU when no adapter opens, if a component sigma
exceeds 64 working pixels, if a frame exceeds supported sizes, or if
readback returns an error. GPU floating-point rounding can differ by
adapter. Use the CPU for exact reference renders.

In a running engine, `gpu2d_status.deep_glow.completed` counts actual
successful frame accumulations since process start. A separate CLI
invocation starts this counter at zero. `backend` appears on the first
eligible render. An available adapter alone does not establish usage.

## Verification

Run the following on a machine with a supported adapter. The required
adapter setting makes a missing device fail the test. The test checks
the GPU completion count, pixel error against CPU output for four
combinations of scale, falloff and color mode, and exact CPU fallback
for a large kernel.

```powershell
$env:KIMO_REQUIRE_GPU = "1"
cargo test --locked -p kimo-core --features gpu2d --test gpu_deep_glow -- --nocapture
```

The kernel benchmark runs a warmup and five interleaved trials per
implementation with a 27-tap RGB kernel. It reports median elapsed time
for two passes on a single worker. It excludes decoding, thread scheduling,
thresholding, compositing and encoding.

```sh
cargo test --locked --profile gate -p kimo-core --lib glow::convolve::tests -- --include-ignored --nocapture --test-threads=1
```

## Local measurements

On a Ryzen 7 8845HS running Windows, Rust 1.96 with `rustc -O` compiled
the kernel and its independent per-pixel reference in isolation.

| Frame | Reference median | Contiguous median | Speedup |
|---|---:|---:|---:|
| 1920 × 1080 | 225.98 ms | 62.90 ms | 3.59× |
| 3840 × 2160 | 1,104.12 ms | 268.03 ms | 4.12× |

The RGB and RGBA comparison covered one-pixel axes, odd dimensions,
kernels wider than the input, asymmetric weights and signed HDR values.
All compared CPU channels matched bit for bit.

On the same machine, DirectX 12 selected the integrated Radeon 780M.
The four GPU test cases used a synthetic 129 × 73 HDR image with varying
alpha. The largest measured absolute difference was 0.00000155. The
65-pixel sigma case took the CPU path and returned identical samples.
These checks establish local numerical behavior. Playback speed, export
throughput and comparisons with other editors require separate benchmarks.
