# Shot-scoped edits on long projects

A timeline with hundreds or thousands of shots should not be dumped into the editing agent's context to change one scene. Use bounded reads, stable revision checks, and one atomic edit. No creative judgment or automatic rating is involved.

## Find and paginate

For clips on the named picture track, overlapping an exact scene window in seconds:

```json
{"track":"@Picture","time_range":[40,60],"range_mode":"half_open","tag":"picture","limit":25}
```

Call `find` with these arguments. The response contains `matches`, `count` (returned on this page), `total` (all matching rows), `offset`, `next_offset`, `truncated` (more rows after this page), and `revision`. Rows are in the existing bottom-to-top track and clip storage order. Use the same filters, the returned `next_offset` as `offset`, and `revision` as `expect_revision` for the next page; stop when `next_offset` is null. A nonzero offset without a revision is rejected. If the project changes, restart the query at offset 0.

The limit is 100 by default and capped at 500. `find` can filter by exact name, glob, role, tag, track, source type, text, effect kind, colour and time. Track searches (`kind:"track"`) accept the name filters, not clip-only filters. Unknown keys and incompatible filters are rejected instead of widening a selection.

Use `range_mode:"half_open"` for editorial windows; clips ending precisely at the start or starting precisely at the end are excluded, and an empty range matches nothing. Arithmetic dust below 1 ns is not treated as a real overlap. For compatibility, a `find` with no range mode keeps its original inclusive/touching behavior. At fractional frame rates, pass exact seconds (frame / project FPS).

## Inspect only a scene

```json
{"track":"@Picture","time_range":[40,60],"limit":10}
```

Call `timeline_summary` with these arguments. It returns the same page/revision metadata, grouped by track. Unlike unscoped legacy summaries, this window defaults to half-open overlap and returns exact seconds rather than millisecond-rounded timestamps, plus friendly clip/track names where available. `duration` remains the whole project's duration. Empty track rows are omitted in scoped results. The limit is a count of clips across all matching tracks. A no-argument `timeline_summary` retains its original full response for compatibility; prefer scoped calls on a film.

## Apply an exhaustive change

For example, label every picture clip in that window without sending each clip's details to the model:

```json
{
  "expect_revision":"<revision returned by find or scoped timeline_summary>",
  "label":"mark the sequence for the new look",
  "return":"minimal",
  "ops":[{
    "foreach":{"var":"c","in":{"find":{"track":"@Picture","tag":"picture","time_range":[40,60],"range_mode":"half_open"}}},
    "ops":[{"tool":"set_meta","args":{"id":"{{c}}","add_tags":["look:b"]}}]
  }]
}
```

Call `batch`. Every matching ID is selected or the call fails before mutation. A foreach-find does **not** inherit the read page's default limit of 100: it enumerates all matches up to the smaller of the selector's max and the engine cap (500 ops). The number of expanded operations, not just IDs, counts toward the cap. An explicitly too-small limit also fails, even with non-atomic execution. A nonzero selector offset is not permitted.

To change only a reviewed page or a specific subset, pass its explicit ID array as `foreach.in` instead of a find object, with the query's revision. To operate on a longer film, split the work by non-overlapping scene windows or explicit reviewed ID lists; refresh revision guards between intentional edits. Be careful with clips spanning scene boundaries: query overlap deliberately includes them and does not split them automatically.

`expand_only:true` returns the exact flat operations and revision without applying them or adding an undo entry. `dry_run:true` actually rehearses an atomic group and discards project changes. Pass either revision back as `expect_revision`; the real run checks the project before expanding anything. A successful atomic group creates a single undo entry; a rejected selection leaves project bytes and undo history untouched.

Run the native JSON-RPC proof with:

```sh
python tools/director_eval/check_shot_selection.py /path/to/kimo-mcp --out selection.json
```

The proof generates synthetic tagged 25-, 150- and 620-shot timelines, checks paginated/sliced replies, detects stale revisions and proves complete application or no application. It measures protocol bytes and selection correctness, not visual or export performance.
