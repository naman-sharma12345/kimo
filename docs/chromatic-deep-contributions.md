# Joint chromatic deep-plate contributions

`render_verified_chromatic_deep_contribution_sequence` answers “which original plate supplied the light and which one absorbed it?” for a registered shot. It accepts 2–8 original deep EXR plates, at least one beauty, named and individually reviewed in each frame. It integrates the original point/volume samples of **all plates together**, before assigning a contribution to any plate. A holdout absorbs RGB/general visibility but emits no light; it can omit RGB or store exactly zero. Nonzero emission on a holdout is rejected, not silently erased.

Each plate needs explicit native `Z`, `ZBack`, `AR`, `AG`, `AB`, `A`, and a beauty plate also needs `R`, `G`, `B`. RGB are associated separately with the corresponding component opacities and are scene-linear. Input IDs, if present, require an explicit native low-word/optional high-word route and a stable reviewed IDManifest; the output does not fabricate ID mattes or recover geometry from flat footage. The bounded optical profile is homogeneous optical depth with simultaneous coincident samples. No heterogeneous medium, refraction, interreflection, or scattering between plates is implied.

For each input frame, supply its index and all named original rows with an absolute source path, exact byte count and SHA-256. A flat opaque, separately reviewed, identically registered scene-linear background is optional, but must be present for every frame or none. The new output directory must not exist. Inputs are snapshotted and pinned; a complete named FLOAT EXR, checksums and provenance are atomically published together. With a backing, the same transaction includes a separate `beauty/` ordinary opaque verified sequence.

**Using the delivered channels**

* `rad.<plate>.R/G/B` is directly visible emitted radiance after all original competing depth events. The holdout's radiance is identically zero.
* `abs.<plate>.R/G/B/A` is the fraction of the incoming ray absorbed by that plate. For each component, its absorbed fractions summed across all plates plus `ray.T{R,G,B,A}` equal one within storage precision. These ledgers are **not per-layer OVER alpha**. General A cannot stand in for spectral transmission.
* `joint.R/G/B` is accumulated directly from the original weighted contributions. If signed HDR sources cancel across plates, even a high-precision sum of the separately rounded plate FLOATs cannot always recover the joint result. Prefer the joint output. For a supplied opaque backing, the native finish adds original weighted radiance and the appropriate residual times each original background component before the final FLOAT rounding.

Independent SDK proof, incl. analytic ties, overlapping media, tiny cancellation residual, utility-only/opaque finish, refusal invariance, and an authored prismatic aperture on actual CC0 moving footage:

```
python tools/validation/chromatic_contributions_reference.py --mcp PATH --out NEW_SDK_DIR
python tools/validation/chromatic_contributions_stock.py --mcp PATH --stock ORIGINAL_CC0_MT_HOOD_WEBM --out NEW_STOCK_DIR
```

The stock proof uses **Mt Hood Aerial View**, Pastelitodepapa, CC0 1.0 (original SHA-256 `594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6`). It decodes three original frames separately from the engine, authors two crossing luminous ribbons and one absorption-only glass plate, and compares every output component to an independently integrated source/absorption model. The footage supplies the background only. PNG previews are display-encoded; comparisons use scene-linear FLOAT EXRs.


## Measured example

![Three real Mount Hood source frames, their Kimo finishes, and absorbed RGB ray fractions of the authored glass plate.](assets/native-prismatic-aperture-w32.png)

On the all-six integrated native build (`511d07821c5f`; executable SHA-256 `a83d31ee23dcf78d7230f3426ccc86ada762769f0e857b272a0a2ce599328a98`), the independent OpenEXR 3.5.5 oracle matched **1,928,448 named utility and finish RGB FLOAT values exactly** across the three pictured frames. It checked 10,580 original sample records and all four absorption-plus-transmission ledgers (worst stored closure error: 4.48 × 10⁻⁸ or less). The 54,770 pixels outside the authored regions remained bit-identical to the decoded backings. Same-size, same-timestamp substitution of an already-read backing and a racing destination claimant both prevented publication without modifying the competing destination. Importing the ordinary beauty subpackage into a new native timeline, undoing/redoing the edit and exporting before and after project reload preserved all 497,664 replayed RGBA words. Trying to import the parent utility package as a picture was refused without changing the timeline. These are bounded CPU fixture measurements, not a full studio benchmark.
