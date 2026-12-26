# Verified original-media project package (v1/v2)

A portable, self-contained package for the strict original-media editorial
profile. It closes the gap left by the old heuristic/partial-hash
`collect_project` for projects with full original pins. This is a verified media package with a narrow v2 content-pinned font and
LUT profile, not a generic VFX/plugin archive.

## Collect, inspect, open

Pin every original media-pool asset with `pin_original_media` first, including
unplaced media and media used only by a named canonical sequence revision.
Every original must be available and match its whole-file SHA-256, not just
its name, length, nominal frame rate or partial digest.

1. `collect_verified_original_media {dest_dir:<new absolute local directory>}`
   streams original bytes into a unpublished sibling staging directory, computes
   the full digest as it copies, compares it with the recorded original pin,
   then independently rereads the staged file. Exactly identical original
   bytes with the same decoding extension share one blob. Every duplicate
   asset's current original is verified independently; a missing duplicate
   is not filled by guessing from another path. No proxy or transcode is
   substituted. A fully portable copy of the project and a canonical
   manifest are also verified from disk before a no-replace directory
   publication. No project mutation, no destination overwrite and no source
   deletion. A failed operation does not publish a partial package; abrupt
   process death may leave only the unpublished sibling staging directory.
2. The resulting directory contains:
   - `project.kimo`: ordinary schema-11-or-newer portable project, exact
     unchanged stable media IDs, current canonical source definitions and
     named saved source DAG revisions. Original asset paths are
     `media/<full SHA-256>.<decoding suffix>` in the *copy*.
   - `media/`: verified originals, copied as regular files (never hardlinks,
     symlinks, rewritten frames or new encodes).
   - `verified_manifest.json`: canonical JSON with exact project file hash
     and byte count, full original-to-blob mapping, independent original
     basename provenance (not a path lookup), and blob byte counts/digests.
     Legacy host-specific dependency path hints are not used in the portable
     copy. Registered proxy metadata is detached from the copy; no proxy file
     is copied or deleted.
3. The export returns `manifest_sha256`. Review with
   `inspect_verified_project_package {directory,manifest_sha256?}`.
   This bounded read checks the canonical manifest, exact project bytes,
   reader schema, original pin and dependency records, complete asset/blob
   closure including historical revisions, and full fresh SHA of every
   unique original blob. Escaping paths, symlinks, ambiguous/noncanonical
   manifest encoding, absent blobs, modified bytes and unsupported project
   dependencies are refused. Additional files outside the manifest are not
   consumed. The returned digest confirms the exact inspected manifest; it
   is not a publisher's digital signature.
4. `open_verified_project_package {directory,manifest_sha256}` confirms that
   exact reviewed digest and verifies the package again. It replaces the
   live project as **one undoable operation**, rebasing original asset paths
   to the actual verified local package blobs in the opened session (so
   later Save As still resolves those original files). The portable
   `project.kimo` and package files remain unchanged. The package can also
   be directly opened as an ordinary relative-path .kimo by a compatible
   engine; use the verified opener for full manifest validation first.
   Directly loaded relative pinned originals require same-directory Save As,
   including saved undo/checkpoint entries. Saving elsewhere without their
   verified original paths is refused before writing; open the reviewed
   package to use verified absolute paths for that workflow.

The package survives moving the entire directory to another location or
machine and losing every original path, provided its complete verified
contents remain available. The current editor state and named canonical
source revisions are included. Session-local transient undo/redo stacks,
autosave journals and unrelated filesystem files are not packaged.

## Explicit v1 profile and limits

Every project asset is pinned; all media must be local self-contained files
within the original pin profile. Active picture/sound clips, stable
canonical and nested instances and their saved revision DAGs, multicam
angles, simple procedural picture sources (solid, gradient, shape,
adjustment, numeric particles/speed lines/confetti), numeric/keyframed
built-in effects, local mattes and path-free grade graphs are preserved.
Native source picture/sample clocks and existing clip IDs/metadata are
unchanged: a byte-identical file cannot silently become a different
camera original.

V1 remains the byte-compatible original-media-only manifest profile. It
continues to reject unpinned fonts/text and external effects. V2 adds exactly
**already pinned** `.ttf` / `.otf` font files and `.cube` LUTs in clip effects
or per-clip grade graphs. Every pin, including an unplaced or historical-only
resource, is exported, fully verified against its original byte identity,
parsed with the engine's real font/colour loader, and deduplicated by the
full digest and decoding suffix. Authored current definitions, materialized
instances, frozen revision DAGs, embedded groups and detached multicam
angles are walked directly in their own scope; no ambiguous global clip ID
or string search/replace is used. All other file inputs remain blocking:
family fonts, TTC/WOFF, unpinned LUTs, project-scoped/display finish LUTs,
external EXR/auxiliary/OCIO, opaque graph/scene/code sources, occluders,
dynamic hooks/expressions and future-import template recipes.

### V2 authorized font and LUT resources

`collect_verified_original_media` accepts **optional** `font_licenses`, an
array of rows `{font_sha256,redistribution_authorized:true,license_path}`.
Every distinct pinned font SHA must have its own explicit approval and
absolute path to a complete UTF-8 license/copyright notice file. There must
be no extra or ambiguous approvals. The caller is responsible for the actual
redistribution permission and the completeness of these notices; the tool
does **not** infer a file's license, obtain rights, decide which fonts are
commercial, circumvent embedding restrictions, or warrant legal sufficiency.
The engine refuses fonts with non-installable/outline embedding flags even
when the caller affirms redistribution. Files with unknown or restricted
permissions must remain external. Redistribution authorization is for the
exact font SHA, not a family, filename or any future file. Only the user's
own supplied authorized files and notices are copied. The engine preserves
font and notice bytes unchanged and does not subset or edit font data.

V2 adds `resources/<full SHA-256>.<font/LUT suffix>` and, for fonts,
`licenses/<notice SHA-256>.txt`, both verified against the manifest and
canonical paths. It uses manifest format `.2` and project reader schema 13;
older readers refuse relative resource pins. The portable project itself
uses exact relative resource keys in both its full dependency table and
pinned registry. A relocated ordinary `.kimo` resolves those keys against
its project directory and rendering uses verified immutable resource bytes
rather than host font lookup or stat-only LUT cache lookup. The verified
opener instead rebases all resource paths in the live snapshot to their
actual absolute local package paths, keeping the original package unchanged.
Same-directory edits and saved undo/checkpoints retain their pinned input base.
Save As to another directory is rejected before publication if the live project
or any included history snapshot still has relative pinned inputs. Use the
verified opener to convert package-local references to verified absolute paths
first. Ordinary
relative-path projects intentionally stay relative to the containing folder.
The font license notice remains part of the verified package, not a font
installed on the host. Any subsequent re-collection of an opened project
requires fresh explicit font authorization and supplied notice again.

Historical-only external font dependencies are never silently discarded. A
same-length LUT or font decoy cannot substitute for the pinned bytes, and
changed/missing notice bytes prevent a verified package open. A project
with no pinned font/LUT keeps v1 manifest structure and ordinary minimum
reader schema rather than acquiring schema 13 simply by packaging.

Publisher supports Windows and Linux same-volume no-replace directory
publication. Linux uses `renameat2(RENAME_NOREPLACE)` plus actual directory
`fsync`; Windows uses `MoveFileExW(MOVEFILE_WRITE_THROUGH)` without either
replace or cross-volume-copy flags. Windows reports `parent_directory_sync: false`;
a write-through rename is not an independently verified parent-directory
flush. Successful publication is not a claim of crash-proof behavior on
every filesystem. Other platforms may inspect/open a valid package, but directory publication
fails loudly rather than risking an overwrite. Verification is streaming
for original media. Snapshot JSON and manifest sizes are explicitly bounded
(128 MiB project, 8 MiB manifest) with resource admission; oversized projects
fail before publication. Exact full-file SHA and copying can be expensive
for long camera files; no fake speed benchmark is claimed.

## Test evidence

The integration regression creates actual H.264 MOV originals (two
different, equal-size valid movies plus one exact copied duplicate) and a
native 48 kHz PCM WAV tone. It places a linked canonical instance, saves a
historical red source revision and edits the live canonical source to blue.
All four asset IDs, including historical-only and unplaced identical media,
are pinned. It checks exact three-blob dedup, deterministic package bytes,
absence of source-project/file mutations, relocation of the entire package
after source originals disappear, standard .kimo and verified opener,
all 40 actual current rendered images and 40 restored historical images
against their pre-package engine render buffers, exact source PCM samples,
stable canonical/revision JSON, undo/redo and source filenames. A valid
equal-size and same-mtime decoy blob, path-escaping manifest and symlink
(on Unix) are rejected; changed originals and external font inputs only
reachable from historical versions cannot leave a published package.

The v2 regression additionally imports a real H.264 plate, the repository's
open-licensed Montserrat variable TTF and a generated .cube lattice into a
pinned canonical source. It saves the title revision, removes the title from
the live source, exports explicit font license proof, moves the entire source
library offline, relocates the package, restores the historical title and
compares actual render buffers both after direct relative-path load and after
verified absolute-path open. License omission, valid same-byte-count altered
LUT and changed notice are rejected, and an actual SFNT fsType restriction
cannot be overridden by caller approval. These are regression specifications
for the supported profile, not a claim that arbitrary project/plugin archives
or all studio interchange scenarios are supported.

### Pin existing ordinary project inputs without a sequence import

`pin_project_font_lut_inputs {dry_run?:true}` walks the current timeline,
embedded and materialized groups, all reusable source definitions, all saved
historical revision DAGs and detached multicam angles. It recognises explicit
`.ttf` / `.otf` `Source::Text.font` and `.cube` paths on direct clip effects or
clip grade-graph LUT nodes. Inline cube text is not a file input. Font family
names, ambiguous LUT path+inline settings, unsupported suffixes and unresolved
relative paths without a project base fail closed; no font fallback or basename
search is attempted.

The tool verifies each exact canonical native file with the same full-hash and
engine parsers used by sequence import and compares every existing full pin
and stored/resolved/canonical full dependency record. It never refreshes an
old pin to accept a changed original. A dry run reports all exact hashes,
paths, byte lengths, reference counts and whether a project change is needed,
without touching project or undo history. A successful apply rebinds only
these resource fields in each actual scope, adds full pin/dependency records,
keeps unrelated and historical prior records/pins, and records one ordinary
undoable transaction; a repeat with already-exact bindings is a no-op. Track
locks still protect edits. No external file is copied or altered by pinning.

Direct local resource pinning is not font redistribution authorization. It is
permissible to pin an installed, licensed-to-use font for exact local rendering
without permission to redistribute the file; verified package collection
still independently requires the explicit license/embedding profile above.
This tool does not certify that the complete project is packageable, pin
media (use `pin_original_media`), rewrite unrelated project-wide/display LUTs,
or understand opaque external graphs. The acceptance regression checks a fresh
project with real footage, explicit relative font and authored LUT paths,
including a title reachable only through saved canonical history; dry-run,
one-step undo/redo, unchanged repeat, existing full identity conflict and
same-size replacement refusal, exact current and restored historical rendered
images, and unresolvable-family refusal are covered.
