# Verified lossless OP1a to Avid editorial OP-Atom clip set (W43)

This detached editorial media interchange workflow rewraps the **actual
already-coded** VC-3 picture and PCM24 audio of one explicitly reviewed
standard foreign broadcast/post-house OP1a MXF into a genuine three-file
Avid-style editorial clip set. It is not the cinema AS-DCP OP-Atom profile
and does not encode the picture a second time.

## Use

Command: **rewrap_verified_op1a_to_avid_atom**. Use the existing strict
foreign OP1a admission profile for actual native 1920×1080 progressive
25/1 VC-3 CID1235 DNxHD185x 10-bit BT.709 limited-range co-sited picture
plus two native 48 kHz PCM24 mono tracks physically labelled FL and FR in
one stereo MCA soundfield. Supply:

    {
      "source_path": "/reviewed/post-house/master.mxf",
      "source_sha256": "<complete reviewed original SHA256>",
      "input_profile": "reviewed_rec709_100nit_ideal_black_bt1886",
      "audio_role": "stereo_FL_FR",
      "clip_name": "Reviewed editorial source",
      "dest_dir": "/delivery/new-avid-clip-set",
      "max_work_mib": 512
    }

The optional trusted external executables use the same absolute paths and
independently configured full SHA256 environment variables as the W39/W40
OP1a workflows (KIMO_OP1A_BMX_WRITER, KIMO_OP1A_BMX_READER,
KIMO_OP1A_FFMPEG and each corresponding _SHA256). BBC BMX 1.6.0 is the
admitted writer/reader profile; the actual generated Avid primer and static
metadata dictionary definition/reference topology must match the measured
specific SDK profile. Different generated variants refuse rather than
approximate. No arbitrary Avid MXF input import is added.

The output directory must not exist. It contains:

- **avid_v1.mxf:** actual clip-wrapped VC-3 source picture, every compressed
  physical coding unit copied exactly.
- **avid_a1.mxf and avid_a2.mxf:** actual clip-wrapped 48 kHz each mono
  PCM24. Explicit reviewed input FL and FR roles bind to actual
  MaterialPackage track IDs 2 and 3. The output files use the Avid physical
  mono A1/A2 convention, **not embedded stereo MCA speaker labels**;
  role is not inferred from filename alone.
- **manifest.json:** actual original full-file SHA256, physical and SDK
  source Material/FileSource identities, exact unchanged compressed picture
  and channel PCM hashes, per-record exact source timecode and decoded
  YUV10 hash, new common MaterialPackage and all three distinct actual
  FileSourcePackage UMIDs, actual KLV/index/partition/SDK evidence, and
  complete output hashes.

The non-drop material timecode is taken from the actual reviewed original
OP1a material and file-source timecode. It is a programme/source label,
not invented BWF recording time or a camera/tape acquisition origin. The
new Atom clip has fresh actual UUID-based MaterialPackage and three distinct
FileSourcePackage identities. The source physical graph is not falsely
presented as an unchanged Avid media identity. No source picture or audio
is edited, resampled, graded or clipped by this operation.

## Verification and scope

Before an external SDK reads the reviewed original, the existing strict
foreign OP1a physical scanner verifies complete bounded KLV/primer/metadata
graph, CBE index, actual frame/source/timecode labels and FL/FR roles. The
SDK report and extracted bytes must agree. Actual emitted Avid files are
independently physically re-read as one clip-wrapped picture and two
clip-wrapped mono sound files: header, body, footer, RIP, complete primer,
actual object directory offsets/unique identities, exact static definition
graph, complete dynamic MaterialPackage/SourcePackage references, source
terminal components, exact native descriptors, CBE index rate/duration and
actual compressed-picture/PCM payload bytes. An output copy with the verified
physical hash is supplied to the trusted SDK, not an unreviewed pathname.
Every actual complete source and output native decoded YUV10 raster also
matches the independently decoded original coding unit exactly. This proves
zero additional compression generation, not losslessness of the original
VC-3 encoding.

The source frame count is bounded to 1–128 for this first profile.
max_work_mib is a conservative staged-work allowance of 256–2048 (default
512 MiB), not unlimited media duration. Private tools and source snapshots
are hash-bound. After all live-original and private checks, the final
package is rehashed through real regular file handles. Native inode/128-bit
Windows file identities and native change clocks are retained across the
entire final hash sequence so an earlier checked same-stat rewrite is
refused. Exact final inventory and directory/parent identities are checked
immediately before atomic no-replace publication on supported Linux and
Windows filesystems. No original file or existing destination is modified.

This is a genuine standard/profile-level Avid editorial OP-Atom rewrap,
not a claim of arbitrary MXF, IMF/DCP, Avid Media Composer application
certification, proprietary media database construction, or full AAF
media auto-linking. The former broadcast MXF and the new Atom source set
retain their own distinct identities.

Independent actual proof source:
tools/validation/verified_avid_atom_rewrap_stock.py creates a genuine
foreign BBC MXF from licensed CC0 stock and technical non-musical PCM24,
compares all native code words, source and output SDK metadata and physical
package references, and adversarially mutates actual generated SDK outputs,
old source inputs and competing publication paths. Windows native identity
support additionally depends on actual platform execution in verification.
