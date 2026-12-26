# Strict CMX3600 picture reel turnover

Use export_reel_edl for a clean single picture track and import_reel_edl to
reconform the cut to explicit online source reels. The legacy general EDL and
OTIO routes remain available, but do not make this strict evidence claim.

Example export arguments:

    {"track_id":"track1","path":"picture-turnover.edl","drop_frame":true,
     "record_start_timecode":"01:00:00;00",
     "reels":{"CAM_A":{"asset_id":"asset1"},"CAM_B":{"asset_id":"asset2"}}}

Example online import preview:

    {"path":"picture-turnover.edl","dry_run":true,
     "reels":{"CAM_A":{"path":"Online/cameraA.mov"},
              "CAM_B":{"path":"Online/cameraB.mov"}}}

Map each reel explicitly to one media asset or (import) a local original path.
Relative paths are based on the EDL's folder. Reel IDs are unique 1–8 uppercase
ASCII letters, digits, underscore or hyphen, excluding reserved black reel BL.
No filename or ambiguous reel guessing. If an original contains no source
timecode, supply source_start_timecode in its reel mapping; this is reported as
caller-provided, not recorded. If embedded timecode exists, a conflicting
override is an error.

The exporter calculates exact integer DF/NDF SMPTE frame counts at the
project's actual rational rate, including fractional non-drop clocks. Each
original is preflighted using its actual decoded presentation timestamps,
verified native CFR rate, raster and exclusive frame count. A continuous
QuickTime tmcd track is additionally checked using its actual 4-byte starting
frame-count sample and full reel coverage; a container label without that
track is distinguished in the evidence report. A single FCM controls the
source and record labels. Embedded source counting conventions must agree.
The output contains standard cut events and an informational Kimo record-origin
comment; when importing an external EDL without this comment, explicitly
supply record_start_timecode.

Only cuts at matching native rate and unity speed are admitted. Gaps remain
record holes. Every source and record interval is half-open, positive, equal
length and nonoverlapping in record order; invalid or skipped labels,
midnight wrap, unrepresentable source handles, VFR or nonzero source media
clock origins, transitions/retimes, procedural layers, explicit transforms,
grading/effects and unsupported event or semantic annotation types are
refused. Use the source-clock conform first to prepare incompatible media.
Current limits are 999 CMX cut events, 128 explicit reels, 216,000 decoded
pictures per reel, and 2,000,000 total decoded pictures. Supported sequence
rate arithmetic: 23.976 (24000/1001), 24, 25, 29.97 (30000/1001), 30, 50,
59.94 (60000/1001), 60. Not a certification of every external EDL reader.

Audio-only strips on the selected track are excluded and counted, as are
other tracks; imported clips have muted audio. A dry run does not allocate
IDs or record undo history. Apply adds a new picture track as one undoable
project edit without rewriting the existing edit. Optional start_frame
moves the complete conformed record interval by exactly that many timeline
frames. All source mappings and the EDL document are checked for changes
during import. Output replacement requires explicit overwrite.

A picture EDL is a set of editorial cut decisions, not rendered pixels,
sound-post AAF, or a whole graded project. Mapping a new online original
with matching reel and verified timecode means the frame coordinates are
checked; it does not prove that the newly mapped file contains the same
photographic content as the offline original. The result returns a complete
source/record exact-frame edit map and explicit evidence for each reel.
