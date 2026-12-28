# Online replacement of one reviewed multicamera source

Use `plan_multicam_camera_replace` and `apply_multicam_camera_replace` to
substitute a pinned camera master (e.g. a graded version) in a reviewed native
multicamera edit, without flattening or rebuilding the switches.

```json
{
  "multicam_id": "multicam16",
  "camera_recipe_clip_id": "clip18",
  "replacement_asset_id": "asset24",
  "replacement_source_in_frame": 11
}
```

The camera recipe ID is the stable ID from the managed angle inventory, **not**
a generated timeline cut. The first replacement source frame is mapped to
that camera's original absolute availability-in. This is independent of the
current record range and first selected switch. Both originals must be
imported and full-content-pinned. Review returns the current/replacement
source hashes, full availability, native signal profile and every affected
live cut with old/new source frame ordinals. Apply requires the returned
`expected_plan_sha256`. There is one undo step for a changed result.

The complete retained camera range, not just the selected pieces, must fit
the replacement original. Every live use of that one camera keeps its
existing clip ID, record in/out, order, appearance and muting; only the
source identity and source in-point change. All other picture and sound
strips are carried unchanged. Other angles can deliberately use the same old
asset without being reassigned. A camera wholly outside a resized group is
still addressable; future explicit extensions/re-angles use the replacement
according to its reviewed anchor. The old asset and original pin stay in
the media pool for other references and ordinary undo.

Both source versions consume immutable private copies of their reviewed
bytes for the native progressive CFR extent/clock proof. This first online
profile requires matching native raster, pixel format, declared square or
consistently undeclared aspect, display/coded raster and uniform decoded
signal declarations (range, matrix, primaries, transfer and chroma
location). It refuses mismatched/variable declarations, alternate
apertures, orientation/cropping, repeated/interlaced frames and unsupported
stream/frame side data. Matching missing declarations do not prove calibrated
color or camera registration. This operation does not infer an IDT, color
conversion, sync or automatic alignment; explicitly conform incompatible
masters and review their frame offset first. Disable active proxies on the
addressed originals before reviewing. The command also refuses stale plans,
changed/missing pins, externally bound edited cuts and locks.

The saved recipe uses the existing reviewed multicam fields; no additional
project schema is needed. The verified editorial merge cannot silently
select between different fixed camera inventories/anchors. Native tests and
stock proof compare all retained picture/audio against independent ordinary
flat cuts and an independently computed PCM/FIR reference.
