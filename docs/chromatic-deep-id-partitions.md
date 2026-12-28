# Joint chromatic original object/material contribution partitions

`render_verified_chromatic_deep_group_sequence` uses the same shared optical sweep as [joint plate contributions](chromatic-deep-contributions.md), but attributes each existing original sample to its artist-requested object/material group rather than its entire originating image. For example, a hero's cyan material in the Core render and amber material in a separate Flare render may contribute to one named Hero group even though their native ID words differ. Conversely, the same numeric ID in two independently rendered plates is **not** assumed to designate the same object.

Use the joint plate contribution arguments with explicit native ID channel route on **every** original plate, and add:

```json
"groups": [
  {"name":"Hero","matches":[
    {"plate":"Core","components":{"asset":"hero","material":"cyan"}},
    {"plate":"Flare","components":{"asset":"hero","material":"amber"}}
  ]},
  {"name":"Filter","matches":[
    {"plate":"Veil","components":{"asset":"pane","material":"red_filter"}}
  ]}
]
```

Each match gives the complete exact standard IDManifest component tuple from its named plate, with native UINT/id2 route declared there. The selection supports 1–7 bounded groups and up to 64 matches per group and per original source namespace, with total review JSON capped at 65,536 bytes. Each tuple must uniquely resolve to a native ID in that original stable/shot-lifetime dictionary. Missing or incomplete tuples, ambiguous mappings, duplicate membership across groups, unknown original per-sample IDs, and dictionary changes across the shot are refused. No string matching, 32-bit truncation, guessed material semantics, or matching based solely on numeric IDs across separate files. Unmatched known original IDs all belong to the reserved exhaustive `other` bin.

**Channel interpretation:** `rad.<group>.R/G/B` is additive originally emitted radiance visible after all optical events, `abs.<group>.R/G/B/A` is each group’s share of absorbed incoming ray fractions. The fractions plus `ray.TR/TG/TB/TA` separately conserve each component; `joint.R/G/B` is accumulated directly from the original weighted samples, not from rounded group AOVs. A holdout emits nothing even when grouped with beauty. Group attribution does not alter geometry, sampling, per-component opacity, associated radiance, or any other original data; a selected but fully blocked object has no visible radiance contribution. These are neither output Cryptomatte IDs nor independent OVER layers nor reconstructed light groups. For editorial playback, supply a reviewed matching opaque backdrop for every frame; only the standalone `beauty/` verified ordinary sequence is a picture. The package is committed together with raw per-source hashes, original dictionary digests, each resolved native identity/group, exhaustive sample membership counts, exact encoded output hashes and source-reverification evidence.

Independent ASWF OpenEXR proof:

```
python tools/validation/chromatic_id_partitions_reference.py --mcp PATH --out NEW_SDK_DIR
python tools/validation/chromatic_id_partitions_stock.py --mcp PATH --stock ORIGINAL_CC0_SPEEDBOAT_WEBM --out NEW_STOCK_DIR
```

The synthetic fixture includes co-located opaque points, intersecting homogeneous media, distinct complete IDs sharing low words, identical IDs with different per-plate meanings, hidden selected samples, and signed HDR cancellation. It verifies all original SDK-decoded words, per-group visible emission and absorption by independent depth-cell reconstruction, all optical conservation ledgers, bit-equivalence of every joint/transmission channel and ordinary beauty to the established whole-plate renderer, canonical input-order invariance, and transactional refusals.

The stock proof decodes three original frames of Wikimedia Commons *Aerial Shot Of Sea With Speedboat* (bellergy, CC0 1.0, SHA-256 `54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb`), explicitly prepares scene-linear backing RGB via inverse display transfer, and creates six authored material objects across three original plates. The footage supplies background only, not geometry or depth. All named original material emission/absorption words are compared to the independent oracle, joint picture and residuals to the native whole-plate baseline, and opaque output to saved-project native sequence replay.

## Measured native render

![Actual public-domain CC0 ocean backing, native joint picture, isolated visible Hero material, and remaining emissive material groups.](assets/native-joint-material-partitions-w33.png)

On the all-six integrated native build `cbad4f82fdc4` (executable SHA-256 `d870f1c27604a1d7a1655cfdb060e8ba98ff6de0ea80d3abc696e6f5f58e87bf`), ASWF OpenEXR SDK 3.5.5 independently verified all 20,472 original sample records. Of 2,363,904 scene-linear FLOAT values checked across three real moving backings, 2,363,881 matched exactly and the remaining 23 differed by one adjacent binary32 code; maximum component absorption-plus-residual closure error was 4.657 × 10⁻⁸. The native whole-plate renderer and the new partitioned renderer delivered 435,456 bit-identical direct joint/transmission values and three byte-identical opaque EXR pictures. 50,625 pixels outside the authored region were unchanged. The ordinary beauty survived native timeline import, undo/redo and saved-project reload with 497,664 exact RGBA replay values. Attempts to treat utility contributions as ordinary pictures, change a reviewed same-size same-timestamp backing after reading it, or overwrite a racing committed destination were refused. The analytic fixtures matched all 2,336 checked FLOAT values bit-for-bit and refused eleven invalid input variants.

[Exact machine-readable measurements and actual delivered EXR frame hashes.](assets/chromatic-id-partitions-w33-evidence.json) These are scoped native CPU fixture measurements, not a full studio or competitor benchmark.
