# Edit evidence (MCP and desktop)

Kimo returns evidence about edits, not a verdict on creative intent. A two-frame flash, cut to black, or sudden change in motion can be deliberate. The editor does not make a second, unsolicited pass to change these decisions.

| Use case | Interface |
| --- | --- |
| Changed clip IDs and affected time spans, without renders | Set `observe: "numbers"` on a mutating call |
| Sampled before/after images, changed pixel boxes, luma, saturation, clipped and crushed pixel fractions | `observe: "fast"` (default) or `"full"`; respect partial samples and reported render errors |
| Inspect a chosen moment, time range, or moving element | `render_frame`, `contact_sheet`, `watch` (paths, speeds, accelerations and direction reversals) |
| Explicit per-edit constraints | `expect`: `visible`, `hidden`, `inside`, `luma`, `no_black_frames` |
| Validate project structure or inspect the encoded file | `validate_timeline`, `list_dependencies`, `review_export` |

For example, pass `"expect":[{"visible":"@caption","at":1.2},{"inside":"title_safe","clip":"@caption"}]` on an edit. Expectations apply only to edits that record undo history. A failed assertion rolls back the edit unless the caller explicitly sets `"on_fail":"keep"`. Unsupported predicates fail rather than reporting success. Frame samples do not certify every frame or prove that occluded text is legible.

## Existing clients

The `review`, `self_review`, and `apply_review_fixes` commands are removed. `observe.findings`, severity counts, the `watch` verdict, and `auto_edit`'s review stage / `lint_clean` / `remaining_problems` no longer exist. Remove `readable`, `max_findings` and `no_findings` expectations; replace them with explicit constraints that matter for your brief. No project document migration is required. Explicitly requested technical analysis, including loudness/scopes, motion tracking confidence, signal similarity and structural validation, is unchanged. Optional `lint_edit` still exposes legacy presentation rules by request; it neither runs on every edit nor applies repairs.
