# Verified native chromatic physical depth-band shot turnover

`partition_verified_chromatic_deep_depth_sequence` produces two to eight exhaustive disjoint native deep shot packages from a reviewed registered original component-associated EXR sequence. This enables physically separating an existing foreground, atmospheric volume and rear elements for depth-space finishing, rather than slicing the *visible* flat image, guessing depth from footage, or applying a scalar-alpha mask.

Provide the same explicit native identity route, color space/reference white, rational shot clock, absolute pinned original EXR paths and homogeneous component-associated optical model as [native deep delivery](native-deep-delivery.md), **without** a selection or RGB gain. For example:

```json
"cuts": [2.5, 4.5],
"recorded_light_groups": ["key", "fill", "rim"],
"additive_group_contract": "reviewed_disjoint_component_associated_contributions_in_beauty",
"compression": "zips"
```

The cuts are converted once to binary32 and must remain finite, positive and strictly increasing. Bands are `[0,2.5)`, `[2.5,4.5)`, `[4.5,+∞)`. Original point samples exactly at a cut enter the farther interval. An original homogeneous nonzero-length interval is intersected with every band; each nonempty fragment keeps its original material ID and original relative sample order. Complete uncut records stay bit-exact in their one band. Native FLOAT A/AR/AG/AB and beauty RGB are required; optional named native FLOAT recorded light groups must all explicitly share the base component-associated optical contract. No arbitrary extra AOVs or per-group opacity are inferred. Native HALF/FLOAT original depths are retained, and a clipped depth boundary that cannot be represented exactly in the original native depth type is refused.

For an original retained homogeneous interval length fraction f, component opacity a' = 1−(1−a)^f; associated beauty and original recorded group color values scale by a'/a in each of R/G/B. Zero-component opacity preserves its native opacity and scales associated zero-extinction emission by f. An exactly opaque original is the explicitly declared infinite homogeneous limit; a positive nonempty subinterval remains opaque and keeps the same associated color. General A is transformed separately. The processor uses stable binary64 logarithm/exponential arithmetic and rounds each new native FLOAT word once; finite positive original optical depth that would collapse to exact clear or infinite opacity in a fragment is refused. Native original color/identity/clock/registration and exact compressed standard IDManifest survive, even in a completely empty band; a stale original deep image tidy-state assertion is omitted after physical clipping.

Each `band_00`, `band_01`, etc. directory contains ordinary native deep scanline EXR frames (NO or ZIPS compression), a verified deep sequence manifest and a band provenance pointer to the root's full original-word and exact fragment proof. Mixed scanline/single-level tiled input is supported. The root seals all bands together only after every native output word is reopened and content hashes and original source pins are reverified. Source, aggregate duplicated fragments, raster visits, writer memory and maximum encoded members are bounded. A competing destination never gets overwritten.

**Recombination:** use the exact native optical projection of light-group-bearing files (described in [chromatic recorded-light delivery](chromatic-recorded-light-groups.md)) and review the resulting per-band files in one joint chromatic deep stack. Every actual fragment participates in the optical sweep. Dropping a middle band removes physical original volume segments and any points assigned to that interval; it is not isolation of a flat foreground or a newly inferred scene. Native FLOAT storage rounds each fragment independently, so recombining all bands does not promise universally bit-identical original radiance, especially for signed cancellation or extreme optical dynamic range. Keep the sealed original for exact original precision and reuse.

Independent SDK proof:

```
python tools/validation/chromatic_depth_bands_reference.py --mcp PATH --out NEW_SDK_DIR
python tools/validation/chromatic_depth_bands_stock.py --mcp PATH --stock ORIGINAL_CC0_MT_HOOD_WEBM --out NEW_STOCK_DIR
```

The first proof independently reads original ASWF OpenEXR samples, intersects every sample with every physical band, computes retained homogeneous extinction and associated source with 200 decimal digits, directly rounds to native binary32, checks exact uncut and native ID/depth words and every clipped value, checks whole original/fragment accounting including an empty last band, and independently reconstructs the actual native joint original and all-band optical finishes. The real stock proof uses three actual *Mt Hood Aerial View* frames (Pastelitodepapa, CC0 1.0; original SHA-256 `594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6`) with separately authored color-emitting fog, native original material IDs, recorded group RGB and absorbing intervals. It compares original, full recombined and middle-band-removed actual Kimo frames against a separate 200-digit optical cell integration, measures encoded recomposition discrepancy rather than inflating parity, tests late original/destination races, and verifies saved native replay of the art-directed result. The stock supplies only a picture backing, not actual geometry/depth.

## Measured native turnover

![Actual three CC0 mountain frames, native original and fully reassembled optical pictures, and the art-directed results of removing the physical middle band only.](assets/native-depth-band-turnover-w35.png)

The all-six integrated executable `9bdbfabf7802` (SHA-256 `413ddc09382f7596c28726dadddbc5477f75d557854696d05552af6d0e9b1217`) passed full independent OpenEXR SDK 3.5.5 and 200-decimal-digit tests across three actual licensed moving backings. The 17,709 original optical records became 44,598 true physical interval fragments. All **891,960** native output sample words matched the independent original-word/retained interval reference exactly, including 178,392 depth and full native identity words. The actual original, full recombined and middle-band-removed finished RGBAs and RGB/general residual transmission each matched the separate 200-digit encoded-transport oracle bit-for-bit: **1,492,992 checked FLOAT values**.

Comparing the actual full recombination to the untouched optical shot measures the independent native fragment storage rounding honestly: 246,516 of 248,832 RGBA values were bit-identical, maximum absolute color difference 1.1920929 × 10⁻⁷, maximum normalized color difference 1.19018 × 10⁻⁷ (relative to the component magnitude or unity), and maximum remaining spectral/general transmission difference 5.960465 × 10⁻⁸. The art-directed omission changed 3,653–3,658 active pixels per frame while all 51,244 outside-region pixels were bit-identical. Exact timeline import/export after project save/reload preserved 497,664 RGBA words. Both live same-size/same-timestamp source replacement and racing destination takeover tests correctly refused without clobbering. Twelve independent invalid synthetic requests were refused; analytic native word checks were exact on all 5,100 fragment words, including a fully empty final band.

[Machine-readable measured proof and exact final native band/output frame hashes.](assets/chromatic-depth-bands-w35-evidence.json) The scoped proof demonstrates the admitted native CPU scene/optical profile, not arbitrary recovered depth or competitor parity.
