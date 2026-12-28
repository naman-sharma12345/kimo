# Razor a reviewed managed multicamera reel

Use `plan_multicam_split` then `apply_multicam_split` to create two
independent managed reels without changing any decoded source picture, cut
timing, sound position or downstream track.

```json
{"multicam_id": "multicam16", "split_record_frame": 7}
```

The requested split frame is absolute and must be strictly inside the
existing half-open managed group. The right reel begins on that frame. Preview
returns the original left group/track IDs, prospective new right group/track
IDs, exact record-frame/sample seam and both complete live clip projections.
Apply requires `expected_plan_sha256` and is one undo step.

A split inserts the right track directly adjacent to the old one, with
unchanged visibility flags. Other tracks keep their exact ordering relative
to both. Every original camera's *entire* absolute availability range and
source anchor survives independently on both sides, even when its take has
no overlap with one reel. The left hidden camera/recorder recipe IDs remain
stable; the right inventory receives distinct recipe IDs. Existing complete
live picture objects keep their IDs and clip data on either side, even when
relocated to the new right owner track. A picture crossed by the cut retains
its ID on the left and gets one new right ID. New right sound strips also
get distinct IDs; the original continuous strip IDs remain on the left.

All fixed recorders must use certified native WAVE (48 or 96 kHz). Let
`R(f)` be the nearest 48k record sample at the absolute project frame `f`.
The two sound spans meet at exactly `R(split)`; each right native source
in advances by `(R(split)-R(old_in))*native_rate/48000`. Both projected
source windows retain their existing byte-bound certificates and real
96k FIR handles. This preserves odd native 96k phase and continuous
filter support on either side of the seam. Legacy uncertified PCM decoders
are not admitted to this exact split profile.

The original media pool and pins do not change. The same full original
availability/source proof is required for both resulting groups. The
existing retained-availability profile marks both reels as requiring saved
schema 27; no new reader shape is introduced. Verified editorial merge does
not silently choose the newly created track/group inventory. Subsequent
picture re-angle, camera replacement and explicit resize review operate on
each group independently.

Locks, stale plans, changed media, unsafe clip and track-level bindings,
live hooks, managed mixer or master/surround processing refuse before
publication. Nothing is shifted or retimed. With static picture and no
managed mixer processor, the adjacent disjoint tracks preserve draw and
sample-addition ordering. Tests explicitly compare all pixels and all PCM
with simultaneous unrelated PCM tracks above/below and a real translucent
overlay, then exercise independent re-angle, undo/redo and project reload.

To translate either whole reel and its retained camera inventory instead, see
[Move a managed multicamera reel](multicam-relocate.md).
