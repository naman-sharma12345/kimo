# Verified original chromatic deep recorded-light group shot delivery

The original renderer can supply recorded additive lighting contributions in individual deep sample records. `reweight_verified_chromatic_deep_light_group_sequence` edits those actual native FLOAT RGB AOV sample words for a reviewed original object/material selection over an entire registered shot, before any depth flatten or optical compositing. Existing scalar light-group reweighting is not appropriate for this explicitly component-associated profile: red, green, blue and general alpha may all represent different extinction.

Use the existing [native deep delivery](native-deep-delivery.md) source rows, exact full original IDManifest tuple selection, rational shot rate and reviewed color/registration. Replace `gain_rgb` with this explicit contract and every native stored additive group:

```json
"additive_group_contract": "reviewed_disjoint_component_associated_contributions_in_beauty",
"groups": [
  {"name":"key", "gain_rgb":[0.3,1.75,0.2]},
  {"name":"fill", "gain_rgb":[1.15,0.5,2]},
  {"name":"rim", "gain_rgb":[1,1,1]}
]
```

The artist/renderer contract is that all group RGB sample radiances were included exactly once, additively, in the same base original beauty RGB, with the same per-component association, depth and linear color/exposure units. The tool requires native base FLOAT RGB, native HALF/FLOAT A/AR/AG/AB and Z/ZBack, exactly the bound native UINT or id2 pair, and 1–8 *complete* explicitly reviewed native FLOAT color group triples `NAME.R/G/B` with finite independent binary64 gains in [0,64]. No unreviewed group, local group alpha, ambiguous additional AOV or implicit conversion is admitted. A group not being changed must still be declared with unity gains. The tool cannot infer renderer semantics merely from channel names or sample sums.

For each selected original sample, each component separately, let B be the original beauty and G_i the recorded group contribution. Native edited group G_i' is rounded once from gain_i·G_i; native beauty B' is separately rounded once from the exact expression B + Σ(gain_i·G_i − G_i), retaining original unassigned residual. The common bounded error-free expansion preserves all original binary32 × binary64 product terms through subnormal and signed HDR cancellation and resolves exact nearest-even binary32 midpoint ties. It does not reconstruct B from already-rounded group outputs. Gain one preserves original signed-zero words exactly; zero gain writes canonical group +0. Hidden selected samples are edited and validated too, never omitted just because they are invisible after current compositing.

All original geometry, sample counts/order, per-component and general opacities, complete standard IDManifest compressed attribute and native identity words are unchanged. Unselected original material RGB and *every* recorded group word are independently hashed and compared. Unity group channels are compared in full. All output channel types and original words are checked against expected native words on reopen before one atomic fresh shot directory publication; input changes, mismatched shot metadata, unknown IDs, unrepresentable radiance and unsupported channels refuse without partial output.

This is a reusable multilayer deep EXR delivery, **not** an ordinary picture, not inferred relighting, not a density change or new BRDF/spectral transport. To send the revised original beauty plus optical/identity channels into the existing strict chromatic renderer, use `extract_deep_channels` explicitly on each sealed file: retain `R,G,B,A,AR,AG,AB,Z,ZBack` and the exact native ID route(s), set `preserve_color_metadata:true`, `id_manifest_policy:"preserve"`, and retain the original `kimoDeepChromatic,kimoAlphaMode,kimoPlateFrame,kimoPlateRateNum,kimoPlateRateDen,framesPerSecond` metadata if present. This produces a native exact extraction, not numerically flattened output. Re-review the extracted file hashes and use the joint original chromatic contribution or group contribution workflow with other reviewed originals and optional opaque picture backing. Retain the full original multilayer delivery for subsequent edits.

Independent SDK proof:

```
python tools/validation/chromatic_light_group_shot_reference.py --mcp PATH --out NEW_SDK_DIR
python tools/validation/chromatic_light_group_shot_stock.py --mcp PATH --stock ORIGINAL_CC0_SPEEDBOAT_WEBM --out NEW_STOCK_DIR
```

The SDK synthetic proof independently verifies every original native word against an exact rational nearest-even binary32 arithmetic oracle, including signed HDR cancellation, subnormals, nonselected same-low/different-high identities, hidden selected overflow refusal, and true unity. It extracts the actual native optical subset, and compares both original and edited visible pictures against independent 200-decimal-digit per-component depth-cell optics with overlapping independently authored absorption-only samples.

The stock proof uses three original CC0 *Aerial Shot Of Sea With Speedboat* frames (bellergy, SHA-256 `54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb`). Recorded key, fill, rim, residual, original material and depth records are separately authored; footage supplies only the background. It checks every edited and untouched native word, native optical projection, complete independent original and edited optical renders, invariant RGB/general transmission, untouched pixels outside the selected material, late publication races, and saved-project native replay.

## Measured native result

![Three real ocean backing frames and actual Kimo original-light vs revised selected-material finishes. The cyan region indicates exactly changed pixels.](assets/native-chromatic-recorded-light-w34.png)

The all-six integrated native build `ac0082ee8ff4`, executable SHA-256 `b6882643df0be2c7f1a9b1e34d3bcaf1ba5788311cce45bd36c9b81761096aea`, passed both the synthetic and real-stock proofs. The independent ASWF OpenEXR SDK 3.5.5 and exact rational IEEE arithmetic oracle matched every one of **133,740** native stock sample words, including 53,496 unchanged opacity/depth/identity words and 21,825 unchanged unselected light-group words. The 4,262 selected original material records account for all edits; 2,425 unselected records remained unchanged. Both actual before/after full picture renders matched the independent 200-digit optical operator on all **497,664** combined RGBA values; full RGB/general residual transmission was bit-identical between the edits. All 57,946 pixels outside the selected hero remained bit-identical, while 1,414–1,426 selected pixels changed per frame. Saved native timeline re-export before/after project reload preserved 497,664 exact RGBA values. Both controlled late same-size/same-timestamp original substitution and competing destination claimant were rejected. The additional independent synthetic tests verified 1,620 exact original/edited/unity/midpoint native values, 256 exact original/edited rendered RGBA values, and 14 fail-closed refusals.

[Machine-readable independent measurements and actual sealed EXR file SHA-256 values.](assets/chromatic-recorded-light-w34-evidence.json) These results apply to this reviewed CPU optical workflow, not arbitrary renderer AOVs or a full competitor benchmark.
