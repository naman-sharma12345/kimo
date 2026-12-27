# Verified dual-system picture and sound OpenTimelineIO turnover

The ordinary verified OTIO profile transfers a clean silent picture track.
The strict linked profile transfers a complete dual-system cut scope:
one native CFR picture track and one to sixteen separate native 48 kHz PCM
mono/stereo WAV/BWF microphone tracks. It preserves each actual microphone
source window, gaps, sample cut and persistent relationship to its picture
shot (including J/L edits).

## Why two representations?

The document is standard OpenTimelineIO: Timeline, Stack, Video/Audio
Tracks, and untrimmed straight Clip and Gap items. Picture RationalTime
values use the exact project frame rate. Microphone RationalTime values
use exactly 48,000 units per second, so a subframe cut is never rounded
to a picture frame. ExternalReference target URLs are ordinary caller
provided locators.

Standard OTIO tracks alone do not identify Kimo's dual-system link groups
or retain the *unprojected* rational tick residues of previous NTSC edits.
Each Clip therefore also carries the small namespaced
`kimo_linked_av_v1` metadata record: group ordinal and exact record/source
ticks as decimal strings. Timeline metadata supplies the group count,
project frame rate, tick lattice and raster. The standard OTIO ranges
remain the real edit; linkage metadata **must agree exactly** with the
standard per-track cursor, duration and source-in. Import refuses absent,
ambiguous or contradictory metadata instead of inferring a link. A
third-party application can read the ordinary picture/audio cut structure,
but preserving or reimporting the Kimo links requires retaining the
additional metadata.

## Export

Import and completely pin the original silent matching-rate CFR movies and
standalone native PCM WAV/BWF recorder files. Select 1–64 linked groups in
their actual chronological order, on one common picture and corresponding
microphone track set. Every clip on the selected tracks must belong to
these groups. The clean profile permits straight cuts/gaps, neutral static
clip controls and no track/master effects, transitions, links to unrelated
layers, groups with missing members, muted/solo routing, ambiguous original
locators, unsupported metadata, or omitted project markers.

Call `export_verified_linked_otio` with explicit `group_ids` and
`bindings`. The mapping is a literal caller-chosen OTIO target URL to its
reviewed native asset and full SHA. For example:

```json
{
  "group_ids": ["avlink21", "avlink29"],
  "bindings": {
    "studio://camera/a": {"asset_id":"asset1", "sha256":"<full SHA-256>"},
    "studio://recorder/a": {"asset_id":"asset2", "sha256":"<full SHA-256>"}
  }
}
```

Use one binding per original referenced in the document. The standard
ExternalReference metadata additionally carries the full original SHA and
byte count. Picture/PCM **used source windows** are independently checked
against actual native clocks; a whole-media available range is not claimed.
Save the returned `content` as an ordinary UTF-8 .otio file.

## Review and import

Start an empty matching-raster, matching-exact-rate editorial destination
(existing empty tracks and imported media pool are permitted). Import and
pin the actual reviewed originals, which may have entirely different
filenames or local paths. Supply each exact document locator with its new
local asset ID and the identical full original SHA.

Call `plan_verified_linked_otio` with the document's `content` and explicit
`bindings`. It reports new track, group and clip IDs and their complete
authoritative ticks without editing. Apply the same request using
`import_verified_linked_otio` and the reviewed `expected_plan_sha256`.
Every original and actual native source range is verified again; a
changed document, stale original, different destination or invalid clock is
refused. One operation creates all normal editable linked A/V groups.
Undo removes the complete import.

Native IDs and unique @handles are not reused across projects. Standard
display labels are returned in the import report keyed by new IDs, rather
than installed as potentially ambiguous native selectors. The source media
bytes (including any original BWF metadata) are not rewritten. This is
a cut/source-window interchange contract, not a full Kimo project
serialization, color-delivery transfer, audio effects translation, or
guarantee of third-party proprietary application behavior.

The `verified_linked_otio` focused test authors separate native movie and
PCM sources, performs fractional NTSC frame and exact sample sound rolls,
exports and relocates the complete linked edit, asserts every returned
authoritative tick and full picture/PCM sample, and tests modified standard
ranges, stripped metadata, duplicate keys, stale media, and atomic
undo/redo/reload.
