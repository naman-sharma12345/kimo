# Verified OpenTimelineIO picture turnover

Use this profile when a wrong relink or a rounded cut is worse than refusing the document. It carries **one clean, silent picture track**. It is not a full Kimo project export or an audio, effect, transition, or mixed-track translator. Existing broader interchange tools remain available.

1. Import each self-contained, single-stream CFR movie into the media pool and use `pin_original_media` to record its complete original-file digest.
2. Supply a reviewed `bindings` object. Its keys are the exact `ExternalReference.target_url` strings to use in the document; each value is `{"asset_id":"…","sha256":"…"}`. URLs are opaque labels to Kimo. It opens only the local pool assets you bound, never a path from the document.
3. `export_verified_otio({track_id,bindings})` returns standard OTIO JSON as `content`. Save that string as UTF-8 `.otio`. For other editors to resolve media without relinking, choose locators they can resolve.
4. `import_verified_otio({content,bindings,dry_run:true})` reports the exact edit map without changing the project. Apply without `dry_run` to create a new picture-only track; undo removes the operation as a unit.

A byte-identical local original can be moved or renamed: repeat the binding to its full-hash-pinned local asset at the new location. If the exported media reference includes a Kimo original pin, both pins must agree. Foreign standard Clip.2 documents need no Kimo metadata, but still require reviewed bindings. Only one media reference per clip, one enabled Video track and a zero-origin, nonnested stack are accepted.

Start offsets use native frame numbers; durations and record starts use exact sequence frames. Differing frame rates do not mean playback speed changes. Unsupported rates, unrepresentable durations, incomplete final frame extents, VFR, nonzero media origins, audio-bearing sources, effects, trims on the parent stack/track, trailing gaps, ambiguous keys and stale media fail rather than approximating. Original media is never modified.

OTIO clip and track names are **display labels**, not Kimo's unique `@name` handles. The import/preview result returns `otio_track_label` with the new `track_id` and `edit_map[].otio_label` with each new `clip_id`. Imported objects start unnamed; duplicate and free-form source labels do not replace or shadow existing selectors. Save the edit map if you need to reattach those labels on another turnover.
