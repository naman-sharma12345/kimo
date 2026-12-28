# Reviewed whole-project editorial revision merge

An editor can revise a dialogue cut while another editor re-angles a
different multicamera scene or overwrites another shot. The legacy
`project_merge` clip-only profile cannot transfer the authoritative linked
A/V clocks or managed multicam recipe, and does not preserve every authored
track stacking position.

Use the existing command with an explicit `verified_editorial` profile:

```json
{
  "base": "file:/local/reel-common-base.kimo",
  "theirs": "file:/local/reel-incoming.kimo",
  "merge_profile": "verified_editorial",
  "on_conflict": "fail",
  "dry_run": true
}
```

Preview compares the **explicit common ancestor**, current live project and
incoming snapshot. Review its coherent unit choices, ordered track changes and
the exact returned `plan_sha256`. To publish, pass the identical request
without dry_run (or false) and with `expected_plan_sha256` equal to the
reviewed digest. A changed live project, checkpoint or file snapshot fails
that stale review. File revisions are bounded regular local project files;
the full original snapshot bytes are hashed and duplicate/unsupported
project JSON metadata refused. Named checkpoints and existing undo revisions
are also available.

## Merge contract

- Existing track IDs, order and track headers must match; the same asset pool,
  original pins and dependency records, canonical source definitions/versions
  and all other noncovered project settings must agree. This is deliberately
  a strict editorial merge, not a guess at differing color pipelines, nested
  source histories, resource identities, channel routing or project metadata.
- A connected set of linked group IDs and clip IDs across all three versions
  is a single coherent edit unit. Its complete authoritative integer A/V
  group records and clip states come from the same selected branch, including
  clips added, removed, split, linked or unlinked. Conflicting changes to any
  member of that unit are explicit conflicts, never a partially merged mic.
- Existing modern multicam owners can change picture switches and their
  generated clip identities. The complete verified managed track and recipe
  form an indivisible unit; the angle inventory and native fixed audio strip
  must remain unchanged. The same native committed-recipe verification used
  by reviewed multicam re-angle checks actual picture/source clocks.
- Independent ordinary clip additions, removals and edits on the existing
  tracks, and markers with stable identities, merge by the same three-way
  rule. Track clip and marker lists retain their authored order: use the
  incoming list only when the current list equals the base, or both agree;
  otherwise keep the current list if incoming equals base, or refuse a
  divergent structural change. No implicit sort by record time occurs.
- For each edit unit, choose incoming only when current equals base, keep
  current only when incoming equals base, and accept equal states. If both
  independently differ, refuse the whole merge. This preserves independent
  changes on the same picture/mic lanes without guessing how to combine
  correlated sample edits or divergent ordered-list changes.
- Changed material requires source-local static unity-rate native CFR
  picture (muted), separate native 48 kHz PCM sound, or simple static graphics.
  Exact picture/sample source extents are verified against full reviewed
  media original pins. Each affected original is copied from a bounded
  regular file handle into one private read-only SHA-256-verified snapshot;
  native picture and PCM proofs consume those exact bytes, not mutable
  original pathnames. Native decoder/demux error diagnostics are refused
  even if the process exits successfully (e.g. concealed CRC-corrupted
  pictures). A picture probe is bounded to 16 MiB of JSON clock evidence.
  The snapshot is rehashed after probing; all referenced
  authored originals are freshly rechecked again before publication.
  Source links/reparse points and changed original identities are refused. Nonlocal/procedural source edits, temporal effects,
  transitions, project-local dependencies and unsupported live/bound
  metadata are refused. Existing unchanged canonical source placements
  remain possible; changing their source revisions is a separate reviewed
  canonical source workflow.
- The candidate cannot create a new same-track record/audible sample overlap
  absent from either branch. It cannot overwrite an unrelated live,
  canonical, multicam or historical clip identity with an imported ID.
  Locked affected track edits, missing source pins, changed original files,
  discarded external bindings and ambiguous track/clip IDs are refused.

A verified conflict preview never edits the project. Successful publication
uses one ordinary project undo entry; existing source files, input revision
files, noncovered project settings and original authored paint order are
unchanged. The scoped profile is bounded to 64 used originals, 4 GiB
total pinned original bytes (one affected source's private copy at a time),
32768 unit identities, 16 MiB per project revision file and a bounded overlap
comparison budget. Divide larger projects into reels for this workflow.
It does not automatically rekey divergent branch additions, merge unrelated
project configuration, or make a collaborative editing conflict disappear.
