# Tracking and rotoscoping from reference shapes

Use `roto_solve` on a closed Bézier path attached to a media clip. It can start on a clear frame in the middle of a shot, work in either direction, and use multiple corrections. The resulting path keys are editable. Existing `track_mask`, `roto_propagate` and subject segmentation remain available.

## Run a shot

Build the CLI from the repository root. The [shot script](../examples/roto-shot.mjs) needs Node.js and FFmpeg. Set `KIMO_BIN` to select another freshly built executable.

```sh
cargo build --locked -p kimo-cli --profile gate
node examples/roto-shot.mjs shot.mov anchors.json target/shot
```

Start with an unused directory. A minimal `anchors.json` for a sign seen at frame 24 could look like this. Substitute the actual corners of the sign in the source. The script uses source dimensions and defaults to its frame rate.

```json
{
  "anchors": [
    {"frame":24,"points":[[0.21,0.34],[0.65,0.29],[0.68,0.58],[0.23,0.63]]}
  ],
  "solve":{"motion":"perspective","flex":0,"search":64,"detail":2},
  "threshold":0.45
}
```

Frame numbers are zero based. Use the same vertex count, order and winding on every anchor. Coordinates are normalized across the image. A point can also be an object with x, y, incoming and outgoing tangent offsets ix, iy, ox, oy and feather values f, fi, fo. Supply more anchors on either side of a difficult turn or obstruction. A hold key freezes the path until the next key.

The script creates an editable project, a JSON review report, and red overlays and transparent cutout PNGs for up to five suggested correction frames. If there are no flagged frames, it renders the first supplied anchor. Inspect the actual edges even when the reported confidence is high.

## Resolve a difficult interval

1. Use `add_mask` with `kind: "path"` on a media clip. Choose `interp: "linear"` for predictable subframe interpolation. Draw shapes at clear moments with `set_mask_path_key`. Time is in clip-local seconds.
2. Call `roto_solve` with the clip and mask IDs. If you have just a static outline, set `reference` to the time it was drawn. This creates an anchor. On subsequent solves use the stored keys and omit `reference`.
3. Call `roto_review` with `details: true`. Each review range includes a suggested correction time. A prediction is always flagged. In a fully hidden interval it is often better to add keys on the visible frames immediately before and after the obstruction. Use a subtract mask to hide a passing foreground object.
4. Set a corrected path with `set_mask_path_key` at the exact indicated time. This promotes the frame to an authored anchor. Solve again with `start` and `end` spanning the surrounding good anchors. Both endpoints are inclusive and round to project frames. Keys outside the range stay in place.
5. To discard just the automatic work, pass `clear: true` to `roto_solve`, optionally with a range. This keeps authored keys and does not decode footage. To turn off boundary refinement set `detail: 0`.

```json
{"clip_id":"clip3","mask_id":"mask4","start":0.5,"end":3,"motion":"similarity","features":96,"search":48,"flex":0.5,"detail":3}
```

| Control | Use |
| --- | --- |
| motion | Translation for a slide, similarity for rotation and uniform zoom, affine for shear, perspective for a planar surface changing viewpoint. |
| features | Target count of interior reference patches, 8–512. Actual counts depend on texture, spacing and available area. |
| search | Recovery search budget, 5–256 pixels. The solver uses up to four image scales, with at most 32 search steps at each scale. Small subjects use fewer scales. |
| flex | Local residual deformation from 0 to 1. Use zero for a rigid surface. With flexible subjects, residuals adjust both vertices and handle endpoints. |
| detail | Boundary search band at render resolution, 0–64 pixels. Start at 2–4 for a tight outline. Large values may select unrelated colors. |
| threshold | Review sensitivity from 0 to 1, default 0.45. A higher value requests more review. It never changes the solve. |

## What the solver measures

The tracker compares normalized patches to the original reference, estimates a robust surface motion, and checks support and fit error. Weak matches trigger a larger search. When the interior has few features, a second fit measures motion perpendicular to high-contrast contour edges of matching polarity. A single straight edge cannot determine full motion.

Between anchors the solver combines estimates from both directions using distance in time and measured confidence. Strong disagreement lowers confidence. During temporary losses it interpolates between supported results when available. At an unsupported end it extrapolates for up to four frames, then holds. Predictions are saved so the path stays usable and the review identifies where evidence ran out.

Confidence is a heuristic, not a probability. The review includes support, inlier counts, RMS error in pixels, inter-anchor disagreement when available, and prediction and recovery flags. A repeated pattern can still give a confident false match. The algorithm reads decoded grayscale for tracking. It cannot infer invisible anatomy or reconstruct an unseen silhouette. Split at shot changes and use separate masks for independently moving parts.

The solver retains the reference and current image pyramids and per-frame path data. It does not buffer a whole segment of images. Existing media decode caches and project resource budgets still apply. Use short correction spans to save work on long shots.

## Matte and motion output

The optional boundary pass estimates local foreground and background RGB from regions of known coverage and projects uncertain pixels onto their color mixture in linear light. Weak separation or a poor color fit reduces the adjustment. It preserves sure regions and changes only coverage. Use the mask parameters `edge_detail` and `detail_strength` to animate the radius and blend strength. Existing expand, feather, opacity, inversion and stack operations still run after this stage.

To use an outline as motion data, pass the result of `get_project` to the [motion helper](../examples/roto-motion.mjs). It returns four `set_keyframes` operations suitable for a single `batch`. They replace x, y, rotation and scale keys inside the overlap. Use an unparented target and an untransformed source in the same canvas space.

```js
import { attachMotion } from './examples/roto-motion.mjs'

const ops = attachMotion(project, {
  clip_id: 'clip3', mask_id: 'mask4', target: 'clip8',
  reference: 1, pin: [840, 410], indices: [0, 1, 2, 3]
})
```

The reference is a stored path time in seconds. The pin is the desired target position in canvas pixels at that time. Select vertices from a stable part of a deforming outline. The helper fits a 2D similarity transform with robust reweighting and unwraps rotations. Use `inverse: true` for inverse motion. For perspective corner replacement use Kimo's planar pinning tools.
