# Verified original-media project package (v1)

A portable, self-contained package for the strict original-media editorial
profile. It closes the gap left by the old heuristic/partial-hash
`collect_project` for projects with full original pins. This is a media
package, not a generic VFX/font/plugin archive.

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

V1 is intentionally **not** a dependency-rewriting VFX archive. It refuses
fonts/text, pinned sequence fonts or .cube LUTs, non-media image/aux/LUT/OCIO
dependencies, source/code/scene/particle configs with unproven file closure,
external occlusion and 3D compositor/material/light scenes, nonlocal effect
strings or programmable transition graphs, dynamic hooks/expressions and
arbitrary future-import template recipes. The scope check inspects authored
canonical definitions, historical versions and stored multicam angles, not
just the present-day picture. An unused historical font is still a blocking
unsupported dependency, not silently omitted. A future pinned font/LUT
package profile needs verified file bytes, embedding permissions and scoped
path rebase across live and frozen canonical definitions. No claim of that
support is made in v1.

Publisher supports Windows and Linux same-volume no-replace directory
publication. Linux uses `renameat2(RENAME_NOREPLACE)` plus actual directory
`fsync`; Windows uses `MoveFileExW(MOVEFILE_WRITE_THROUGH)` without either
replace or cross-volume-copy flags. Windows reports `parent_directory_sync: false`:
a write-through rename is not an independently verified parent-directory
flush. A successful publication is not a claim of crash-proof behavior on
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

These are regression specifications for the supported profile, not a claim
that arbitrary project/plugin archives or all studio interchange scenarios
are supported.
