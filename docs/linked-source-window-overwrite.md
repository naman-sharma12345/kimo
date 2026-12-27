# Replace the middle of a dual-system shot

Use `plan_linked_source_patch` and `apply_linked_source_patch` when an exact span of an existing linked shot needs a different take. These are source edits, not a flattened render: remaining sections have editable source windows and can be undone together.

1. Import your picture and production-sound files, including the incumbent take. Pin their reviewed originals using `pin_original_media`.
2. On separate tracks, link the muted picture with one to sixteen audio-only microphones using `link_av_clips`. Picture must be forward, progressive, constant frame rate at the project rate. Each microphone must be mono or stereo, continuous native uncompressed 48 kHz PCM. The observed source bytes and native clocks are checked again for each operation.
3. Preview the edit. All record coordinates below are **timeline frames**, the end is exclusive, and each microphone has its **own source-in sample**, not a rounded picture-frame offset.

```json
{
  "group_id": "avlink18",
  "record_in_frame": 103,
  "record_out_frame": 106,
  "picture": {"asset_id": "asset5", "source_in_frame": 55},
  "sound": {
    "clip16": {"asset_id": "asset6", "source_in_sample": 105613},
    "clip17": {"asset_id": "asset7", "source_in_sample": 105599}
  }
}
```

4. Review the returned left/replacement/right pieces, including group IDs, member IDs and integer source/record ticks. Submit the **same request** to `apply_linked_source_patch` with its `expected_plan_sha256`. A changed request or changed project requires another preview. The earliest surviving piece keeps the old IDs and handles; subsequent pieces receive new IDs. No file is rewritten, no track moves and no downstream clip ripples.

**Boundaries.** This profile overwrites within **one** incumbent linked group. It does not insert time, cross shots, infer mappings, conform variable-rate cameras or change microphone channel counts. All linked members must have matching projected record edges. It refuses locked or overlapping material, affected external bindings, retimes and time-dependent clip processing rather than slicing these by guesswork. Exactness describes source pictures and source PCM placement; any downstream track/master processing still runs normally. Each PCM prefix is bounded to one hour and each movie to 100,000 decoded native frames. Full-file identity checks are intentional; this is a reviewed finishing edit, not a per-frame playback command.

**Reproducible checks.** Run `cargo test -p kimo-core --test linked_source_patch` for a 30000/1001 edit with independent sample arithmetic. `tools/validation/linked_source_patch_stock.py` additionally exercises actual CC0 Mount Hood and speedboat footage through the native MCP process, reads every output picture using the OpenEXR SDK, checks PCM against its authored codes, saves the editable project and renders again after reload. See `docs/reference/STOCK_FOOTAGE_SOURCES.md` for attribution and the original-file identifiers.
