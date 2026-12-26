# Gaussian PSF restoration (CPU)

`psf_deconvolve` estimates a sharper frame from an observation blurred by a **known, spatially uniform Gaussian point-spread function**. It is an inverse filter, not an unsharp mask, generative detail, blind PSF estimator, or substitute for source footage. Use a **scene-linear working space** for optical restoration. The operation does not silently change the project's color transfer.

Add the effect to a clip with the existing `add_effect` command:

```json
{"clip_id":"YOUR_CLIP","kind":"psf_deconvolve","params":{"sigma_x":1.2,"sigma_y":1.2,"iterations":5,"regularization":0.03,"amount":1.0}}
```

- `sigma_x` and `sigma_y`: standard deviations in **working-buffer pixels**, 0–8 (defaults 1.2). Set one to zero for a one-axis PSF. Match the blur in the source at the render resolution. A straight shutter streak or spatially varying lens blur is not a Gaussian.
- `iterations`: 1–24, rounded to nearest integer (default 5). More iterations may recover more contrast, but can amplify noise and ringing.
- `regularization`: 0–1 (default 0.03). Higher values pull the estimate back toward the observed image. `amount` (0–1, default 1) mixes restored and original values; zero is an exact bypass.
- Signed and out-of-display-range RGB are retained. Alpha is unchanged. Invisible pixels contribute no colors; partially covered edges are normalized by their predicted coverage. There is no new support outside the matte.
- Non-blind Landweber iterations use a separable Gaussian truncated at 3 sigma and reflecting boundaries. The base RGB observation and denoising regularizer stay fixed throughout each solve. No temporal model or GPU backend is implied.
- Working storage is four finite f64 planes regardless of channel count or iteration count (32 bytes/pixel, about 253 MiB at 3840×2160, excluding source, output and allocator/thread overhead). Memory limits are checked before allocation. This is a finishing effect: small sigma/iteration counts cost less; no real-time guarantee.

## Reproduce

`cargo test --locked -p kimo-core --test psf_deconvolve` exercises the registered effect and real effect dispatcher. The deterministic fixture synthesizes blur from the analytic response of the Gaussian to a cosine, including negative and HDR channels, and compares restored pixels to the known sharp input. Additional cases check matte isolation, exact bypass, invalid parameters, memory refusal and the Fast Box Blur dispatch path.

`cargo test --locked -p kimo-ec --test hdr_blur` checks the supporting box/Gaussian blur kernels against independent direct convolution under different boundary conditions. These are mathematical fixtures, not a comparison with After Effects or a real-footage evaluation.

For layered/node workflows use the VFX graph's generic `type: "effect"` node with
`params.effect_kind: "psf_deconvolve"` and the same numeric parameters. Its input must
be in the intended working domain. The grade DAG's curated color subset does not
include this restoration operator, and LUT baking cannot represent its spatial behavior.
Explicit per-effect color wrappers are honored; avoid a nonlinear wrapper when matching
an optical PSF.
