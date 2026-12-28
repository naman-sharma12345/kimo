#!/usr/bin/env python3
"""Actual native common-lattice reel relocation. See docs/editorial/multicam-relocate.md."""
import argparse
import json
import os
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

from native_multicam_camera_replace_stock import display
from native_multicam_record_resize_stock import pictures, segments
from native_multicam_recorder_slip_stock import (
    AVAIL, FPS, H, INITIAL, W, Kimo, bwf, checked_original, hashfile, new,
    nt_reel, oracle, prep_video, refuse, samp, snap, sound, t,
)
from native_multicam_split_stock import A, B, external_audio, overlay

END = 21
N = (END*1001*48000+29999)//30000
# (angle, absolute record in, exclusive record out, source ordinal at record in).
# Deliberately written out; the reference must not reuse the relocation result.
BASE = [(0, 1, 5, 3), (1, 5, 9, 6), (2, 9, 13, 8)]
MOVED = [(0, 1, 5, 3), (1, 5, 7, 6), (1, 12, 14, 8), (2, 14, 18, 8)]
REANGLED = [*MOVED[:2], (1, 12, 13, 8), (2, 13, 18, 7)]
VIEW = [("original", "Before / adjoining reels"), ("relocated", "Move the right reel +5 frames"),
        ("reangled", "Re-angle the moved reel")]
CAPTURE = {8, 13}
PLAN, APPLY = "plan_multicam_relocate", "apply_multicam_relocate"


def exterior(c):
    tr = c("add_track", name="Protected exterior")["track_id"]
    for lo, rgb in [(0, [.2, .1, .3]), (20, [.4, .3, .1])]:
        c("add_clip", track_id=tr, source_type="solid", start=t(lo), duration=t(1), color=rgb)
    c("set_track", track_id=tr, locked=True)
    return tr


def flat(c, reels, cuts):
    new(c)
    exterior(c)
    tr = c("add_track", name="Original-only flat edit")["track_id"]
    ids = [c("import_media", path=str(p))["asset_id"] for p in reels]
    for angle, lo, hi, src in cuts:
        clip = c("add_clip", track_id=tr, asset_id=ids[angle], source_type="media",
                 start=t(lo), duration=t(hi-lo), in_point=t(src))["clip_id"]
        c("set_audio", clip_id=clip, mute=True)
    overlay(c, c("add_track", name="Unchanged foreground")["track_id"], end_frame=END)


def expected_sound(raw, moved):
    # Original 48/96-kHz phase from PCM24 words and independent 257-tap f64 FIR.
    # Nothing in this oracle reads a Kimo render, mix, relocation result or plan.
    _, boom, radio = oracle(*raw[:2], A, B)
    result = np.zeros((2, N), dtype="<f4")
    n = samp(END)
    lower = (raw[2][117:117+n]*np.sqrt(.5)).astype("<f4") * np.float32(.5)
    upper = (raw[3][319:319+n]*np.sqrt(.5)).astype("<f4") * np.float32(.5)
    result[:, :n] += lower
    cut = samp(7)-samp(1)
    for start, stop, src in [(1, 7, 0), (12, 18, cut) if moved else (7, 13, cut)]:
        lo, hi = samp(start), samp(stop)
        for channels in (boom, radio):
            result[:, lo:hi] += channels[:, src:src+hi-lo]
    result[:, :n] += upper
    assert np.max(np.abs(result)) < .5
    return result


def compare_structure(old, new, gid, tid):
    assert old.keys() == new.keys()
    assert {k: v for k, v in old.items() if k not in ("tracks", "editorial")} == {
        k: v for k, v in new.items() if k not in ("tracks", "editorial")}
    assert old["editorial"].keys() == new["editorial"].keys()
    for key, value in old["editorial"].items():
        if key != "multicams":
            assert value == new["editorial"][key]
    groups, changed = old["editorial"]["multicams"], new["editorial"]["multicams"]
    assert groups.keys() == changed.keys()
    for group in groups:
        if group != gid:
            assert groups[group] == changed[group]
    def shifted(before, after):
        assert before.keys() == after.keys()
        assert all(v == after[k] for k, v in before.items() if k != "start")
        assert abs(after["start"]-before["start"]-t(5)) < 1e-12
    o, q = groups[gid], changed[gid]
    assert o.keys() == q.keys()
    assert all(v == q[k] for k, v in o.items() if k not in ("start", "angles", "generated_digest"))
    assert abs(q["start"]-o["start"]-t(5)) < 1e-12
    assert len(o["angles"]) == len(q["angles"])
    for a, b in zip(o["angles"], q["angles"]):
        shifted(a, b)
    assert [tr["id"] for tr in old["tracks"]] == [tr["id"] for tr in new["tracks"]]
    for a, b in zip(old["tracks"], new["tracks"]):
        if a["id"] != tid:
            assert a == b
            continue
        assert a.keys() == b.keys() and all(v == b[k] for k, v in a.items() if k != "clips")
        assert len(a["clips"]) == len(b["clips"])
        for x, y in zip(a["clips"], b["clips"]):
            shifted(x, y)


def visuals(out, proof, make_preview):
    width = 1032
    def row(canvas, draw, frame, y):
        for j, (label, title) in enumerate(VIEW):
            x = 15 + j*336
            draw.text((x, y), title, font_size=17, fill="white")
            canvas.paste(display(out/f"{label}-{frame:02d}.exr"), (x, y+26))
            draw.text((x, y+212), f"Record frame {frame:02d}", font_size=15, fill="#a6c6d4")
            for angle, lo, hi, _ in (BASE, MOVED, REANGLED)[j]:
                draw.rectangle((x+lo*15, y+239, x+hi*15-1, y+253),
                               fill=("#458780", "#b37f50", "#7571af")[angle])
            draw.line((x+frame*15+7, y+234, x+frame*15+7, y+259), fill="white", width=2)
    panel = Image.new("RGB", (width, 698), "#101d2b")
    d = ImageDraw.Draw(panel)
    d.text((15, 12), "KIMO  /  Move a managed multicamera reel", font_size=26, fill="white")
    d.text((15, 49), "CC0 stock behind an unchanged overlay. Each color on the timeline is a camera angle.",
           font_size=17, fill="#a6c6d4")
    for i, frame in enumerate(sorted(CAPTURE)):
        row(panel, d, frame, 88+278*i)
    d.text((15, 654), f"+5 frames  =  +8,008 record samples  |  {proof['complete_f32_frames']} native frames  |  {proof['exact_pcm16_codes']:,} exact PCM16 codes",
           font_size=18, fill="#99e2c9")
    panel.save(out/"native-multicam-relocate-stock.png")
    if make_preview:
        dest = out/"native-multicam-relocate-preview.mp4"
        raw = bytearray()
        for frame in range(END):
            v = Image.new("RGB", (width, 350), "#101d2b")
            d = ImageDraw.Draw(v)
            d.text((15, 12), "KIMO  /  Frame-exact reel relocation", font_size=23, fill="white")
            row(v, d, frame, 54)
            d.text((15, 322), "Native 29.97 fps frames, shown at 4 fps for inspection. Silent display-only preview.",
                   font_size=15, fill="#a6c6d4")
            raw.extend(v.tobytes())
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
                        "-s", f"{width}x350", "-r", "4", "-i", "pipe:0", "-an", "-c:v", "libx264",
                        "-threads:v", "1", "-crf", "17", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
                        str(dest)], input=raw, check=True)
        stats = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-count_frames",
                           "-show_entries", "stream=codec_type,nb_read_frames:format=duration", "-of", "json", str(dest)]))
        assert len(stats["streams"]) == 1 and stats["streams"][0]["codec_type"] == "video"
        assert int(stats["streams"][0]["nb_read_frames"]) == END and abs(float(stats["format"]["duration"])-END/4) < .001
        proof["preview"] = dict(filename=dest.name, sha256=hashfile(dest), duration_seconds=END/4, audio=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("binary", "stock", "output"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--preview", action="store_true")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    stock = args.stock.resolve()
    orig = [checked_original(stock, "mthood.webm", "3835d09b8ed499b1f808c39789da5be9c7990381"),
            checked_original(stock, "speedboat.webm", "c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels = []
    for i, (src, first) in enumerate([(orig[0], 20), (orig[1], 60), (orig[0], 120)]):
        tmp, reel = out/f"cam{i}-25.mov", out/f"cam{i}-ntsc.mov"
        prep_video(src, tmp, first)
        nt_reel(tmp, reel)
        reels.append(reel)
    wavs = [out/name for name in ("boom48.wav", "radio96.wav", "lower48.wav", "upper48.wav")]
    raws = [bwf(p, hz, seed, role) for p, (hz, seed, role) in zip(wavs, [
        (48000, 7, "BOOM"), (96000, 19, "RADIO"), (48000, 37, "LOWER"), (48000, 43, "UPPER")])]
    wanted = [expected_sound(raws, False), expected_sound(raws, True)]
    sources = {str(p): hashfile(p) for p in [*orig, *reels, *wavs]}
    exe = str(args.binary.resolve())
    os.environ.update(KIMO_INLINE_IMAGES="0", KIMO_OBSERVE="off")
    os.environ.setdefault("KIMO_MEM_MB", "512")
    states, mixes = {}, {}
    def check(c, label, ref):
        visible = label in dict(VIEW)
        keep = range(END) if visible and args.preview else CAPTURE if visible else ()
        states[label] = pictures(c, out, label, ref, keep, end_frame=END)
        mixes[label] = sound(c, out, label, wanted[ref != "flat-original"], sample_count=N)
    for ref, cuts in [("flat-original", BASE), ("flat-moved", MOVED), ("flat-reangled", REANGLED)]:
        with Kimo(exe=exe, timeout=240) as k:
            flat(k.call, reels, cuts)
            pictures(k.call, out, ref, end_frame=END)

    with Kimo(exe=exe, timeout=240) as k:
        c = k.call
        new(c)
        outside = exterior(c)
        ids = [c("import_media", path=str(p))["asset_id"] for p in [*reels, *wavs]]
        c("pin_original_media", asset_ids=ids)
        low = c("add_track", name="Unrelated lower native PCM")["track_id"]
        external_audio(c, ids[5], low, 117, end_frame=END)
        c("set_track", track_id=low, locked=True)
        assembly = dict(record_in_frame=1, record_out_frame=13, cameras=[
            dict(role=r, asset_id=ids[i], record_in_frame=lo, record_out_frame=hi, source_in_frame=src)
            for i, (r, (lo, hi, src)) in enumerate(zip(("wide", "side", "reverse"), AVAIL))],
            sound=[dict(role=r, asset_id=ids[3+i], source_in_sample=start, source_clock="native_wave",
                        source_rate_hz=rate) for i, (r, start, rate) in enumerate([("boom", A, 48000), ("radio", B, 96000)])],
            picture_segments=segments(INITIAL))
        def pair(plan, apply, request):
            q = c(plan, **request)
            return c(apply, **request, expected_plan_sha256=q["plan_sha256"])
        a = pair("plan_native_multicam_assembly", "apply_native_multicam_assembly", assembly)
        high = c("add_track", name="Unrelated upper native PCM and translucent overlay")["track_id"]
        overlay(c, high, end_frame=END)
        external_audio(c, ids[6], high, 319, end_frame=END)
        c("set_track", track_id=high, locked=True)
        split = pair("plan_multicam_split", "apply_multicam_split",
                     dict(multicam_id=a["multicam_id"], split_record_frame=7))
        right = split["right"]
        gid, tid = right["multicam_id"], right["track_id"]
        def dest(f):
            return dict(multicam_id=gid, destination_record_in_frame=f, allowed_overlap_track_ids=[low, high])
        original = snap(c, out, "original")
        check(c, "original", "flat-original")
        assert pair(PLAN, APPLY, dest(7))["no_history"]
        assert samp(9)-samp(7) == samp(15)-samp(13)  # Endpoint rounding alone is not sufficient.
        for f in (8, 9):
            refuse(c, PLAN, "common picture/48 kHz sample lattice", **dest(f))
        refuse(c, PLAN, "collides with another managed reel", **dest(2))
        for listed in ([high], [low, high, outside]):
            refuse(c, PLAN, "ordinary overlap authorization", **(dest(12) | {"allowed_overlap_track_ids": listed}))
        c("set_track", track_id=tid, locked=True)
        refuse(c, PLAN, "locked", **dest(12))
        c("set_track", track_id=tid, locked=False)
        c("set_track_mix", track_id=tid, gain_db=-2)
        refuse(c, PLAN, "managed mixer", **dest(12))
        c("set_track_mix", track_id=tid, gain_db=0)
        before_move = snap(c, out, "before-move")
        p = c(PLAN, **dest(12))
        assert p["delta_frames"] == 5 and p["delta_record_samples"] == 8008
        assert (p["old_record_in_sample"], p["old_record_out_sample"]) == (samp(7), samp(13))
        assert (p["record_in_sample"], p["record_out_sample"]) == (samp(12), samp(18))
        assert {r["track_id"] for r in p["reviewed_ordinary_overlaps"]} == {low, high}
        assert [(r["record_in_frame"], r["record_out_frame"], r["source_in_frame"])
                for r in p["camera_availability"]] == [(lo+5, hi+5, src) for lo, hi, src in AVAIL]
        assert [(r["angle"], r["record_in_frame"], r["record_out_frame"], r["source_in_frame"])
                for r in p["picture_segments"]] == MOVED[2:]
        origins = [A+samp(7)-samp(1), B+2*(samp(7)-samp(1))]
        assert origins[1] % 2 == 1
        for i, r in enumerate(p["fixed_audio_clips"]):
            assert r["native_source_in_sample"] == origins[i]
            assert r["native_source_out_sample"] == origins[i]+(i+1)*(samp(13)-samp(7))
        refuse(c, APPLY, "stale", **dest(17), expected_plan_sha256=p["plan_sha256"])
        # Private output copies, never the CC0 originals. Warm-cache full-byte
        # identity must include the unselected camera as well as the recorder.
        for path in (reels[0], wavs[1]):
            stamp, data = path.stat(), path.read_bytes()
            try:
                path.write_bytes(data[:-1]+bytes([data[-1]^1]))
                os.utime(path, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
                refuse(c, APPLY, "identity", **dest(12), expected_plan_sha256=p["plan_sha256"])
            finally:
                path.write_bytes(data)
                os.utime(path, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
        assert snap(c, out, "after-negative-controls") == before_move
        result = c(APPLY, **dest(12), expected_plan_sha256=p["plan_sha256"])
        assert result["applied"] and result["plan_sha256"] == p["plan_sha256"]
        relocated = snap(c, out, "relocated")
        compare_structure(before_move, relocated, gid, tid)
        check(c, "relocated", "flat-moved")
        c("undo")
        assert snap(c, out, "undone") == before_move
        check(c, "undone", "flat-original")
        c("redo")
        assert snap(c, out, "redone") == relocated
        check(c, "redone", "flat-moved")

    with Kimo(exe=exe, timeout=240) as k:
        c = k.call
        c("load_project", path=str(out/"relocated.kimo"))
        check(c, "reopened", "flat-moved")
        reangle = dict(multicam_id=gid, record_in_frame=13, record_out_frame=14, angle=2)
        pair("plan_multicam_picture_range", "apply_multicam_picture_range", reangle)
        check(c, "reangled", "flat-reangled")
        c("undo")
        pair(PLAN, APPLY, dest(7))
        check(c, "returned", "flat-original")
        c("load_project", path=str(out/"original.kimo"))
        merge = c("project_merge", base="file:"+str(out/"original.kimo"), theirs="file:"+str(out/"relocated.kimo"),
                  merge_profile="verified_editorial", on_conflict="fail", dry_run=True)
        assert not merge["admissible"] and "fixed audio recipe" in merge["blocker"]

    assert all(hashfile(Path(f)) == h for f, h in sources.items())
    for a, b in [("original", "undone"), ("original", "returned"), ("relocated", "redone"), ("relocated", "reopened")]:
        assert states[a] == states[b] and hashfile(out/f"{a}-mix.f32") == hashfile(out/f"{b}-mix.f32")
    assert [i for i, (x, y) in enumerate(zip(states["relocated"], states["reangled"])) if x != y] == [13]
    assert states["original"][7:13] == states["relocated"][12:18]
    assert all(v["float32_bit_mismatches"] == 0 for v in mixes.values())
    proof = dict(passed=True, binary_sha256=hashfile(Path(exe)), fps=FPS, source_sha256=sources,
                 complete_f32_frames=len(states)*END, f32_picture_bytes=len(states)*END*W*H*16,
                 complete_f32_rgba_hashes=states, exact_pcm16_codes=sum(v["pcm16_codes"] for v in mixes.values()),
                 float32_bit_mismatches=sum(v["float32_bit_mismatches"] for v in mixes.values()),
                 old_frame_span=[7, 13], new_frame_span=[12, 18], record_sample_delta=8008,
                 fixed_native_48_96_origins=origins, camera_availability=p["camera_availability"],
                 ordinary_overlaps=p["reviewed_ordinary_overlaps"], reangle_changed_frames=[13],
                 same_stat_inactive_camera_and_recorder_declined=True, input_hashes_unchanged=True,
                 credit="Mount Hood by Pastelitodepapa and speedboat by bellergy (CC0); synthetic nonmusical PCM.")
    visuals(out, proof, args.preview)
    (out/"proof.json").write_text(json.dumps(proof, indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k != "complete_f32_rgba_hashes"}))


if __name__ == "__main__":
    main()
