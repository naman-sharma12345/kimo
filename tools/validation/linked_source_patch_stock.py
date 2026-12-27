#!/usr/bin/env python3
"""Verify one linked overwrite on two actual CC0 stock reels via Kimo's public MCP.

Usage: python linked_source_patch_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
STOCK-DIR must hold the original mthood.webm and speedboat.webm from
docs/reference/STOCK_FOOTAGE_SOURCES.md. No files from users are modified.
Requires ffmpeg, ffprobe, numpy, Pillow, and the official OpenEXR Python SDK.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import wave

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from mcp_client import Kimo, KimoError

W, H, FPS, SR = 320, 180, 25, 48000


def checked_original(root, name, sha1):
    p = root / name
    if hashlib.sha1(p.read_bytes()).hexdigest() != sha1:
        raise ValueError(f"not the documented CC0 original: {p}")
    return p


def fingerprint(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def prep_video(original, dest, first):
    # A new *explicitly conformed* silent reel: decode 32 native presentation
    # ordinals without duplicating VFR frames, then put those ordinals on a
    # 25/1 display lattice. We do not label the VFR original itself as CFR.
    vf = f"select=between(n\\,{first}\\,{first+31}),scale={W}:{H}:flags=area"
    rgb = subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", "-i", str(original),
                    "-map", "0:v:0", "-an", "-vf", vf, "-frames:v", "32", "-fps_mode", "passthrough",
                    "-pix_fmt", "rgb24", "-threads:v", "1", "-f", "rawvideo", "pipe:1"])
    assert len(rgb) == 32*W*H*3
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                    "-video_size", f"{W}x{H}", "-framerate", "25", "-i", "pipe:0",
                    "-an", "-c:v", "png", "-pix_fmt", "rgb24", "-threads:v", "1",
                    "-video_track_timescale", "25000", str(dest)], input=rgb, check=True)
    probe = json.loads(subprocess.check_output(["ffprobe", "-v", "error",
                    "-select_streams", "v:0", "-show_entries", "stream=time_base:frame=best_effort_timestamp",
                    "-of", "json", str(dest)]))
    assert probe["streams"][0]["time_base"] == "1/25000"
    assert [int(f["best_effort_timestamp"]) for f in probe["frames"]] == [1000*i for i in range(32)]


def microphones(path, seed):
    # Original nonmusical technical waveform with independent channels.
    i = np.arange(SR, dtype=np.int64)[:, None]
    ch = np.arange(2, dtype=np.int64)[None, :]
    samples = ((i*73+263*ch+61*seed) % 24569 - 12284).astype("<i2")
    with wave.open(str(path), "wb") as w:
        w.setparams((2, 2, SR, SR, "NONE", "not compressed"))
        w.writeframes(samples.tobytes())
    return samples


def image(c, out, label, f):
    path = out / f"{label}-{f:03}.exr"
    c("render_float_exr", time=f/FPS, path=str(path))
    with OpenEXR.File(str(path), separate_channels=True) as exr:
        img = np.stack([exr.channels()[key].pixels for key in "RGBA"], axis=-1)
    assert img.shape == (H, W, 4) and img.dtype == np.float32 and np.isfinite(img).all()
    return img


def panel(out, images):
    sheet = Image.new("RGB", (4*W + 30, 2*(H + 38) + 100), "#102138")
    pen = ImageDraw.Draw(sheet)
    pen.text((10, 12), "KIMO  |  Exact picture and sound overwrite", fill="white", font_size=24)
    pen.text((10, 50), "Actual CC0 camera footage    /    Replace record frames 3, 4, 5; leave both sides intact", fill="#bce2ea", font_size=15)
    for n, img in enumerate(images):
        rgb = np.clip(img[:, :, :3], 0, 1)
        srgb = np.where(rgb <= 0.0031308, 12.92*rgb, 1.055*np.power(rgb, 1/2.4)-0.055)
        x, y = 6 + n%4*(W+5), 83 + n//4*(H+38)
        sheet.paste(Image.fromarray(np.uint8(np.round(255*np.clip(srgb, 0, 1)))), (x, y))
        new = 2 <= n <= 4
        pen.text((x+2, y+H+5), f"Frame {n+1:02}   |   " + ("REPLACED" if new else "RETAINED"), fill=("#65e5cf" if new else "white"), font_size=15)
    sheet.save(out / "stock-linked-overwrite.png")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "stock", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    original = [
        checked_original(args.stock, "mthood.webm", "3835d09b8ed499b1f808c39789da5be9c7990381"),
        checked_original(args.stock, "speedboat.webm", "c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    reels = [out / "mountain.mov", out / "boat.mov"]
    for src, dst, start in zip(original, reels, [20, 60]):
        prep_video(src, dst, start)
    sounds = [out / "mic-a.wav", out / "mic-b.wav"]
    raw = [microphones(p, seed) for p, seed in zip(sounds, [1, 19])]
    source_hashes = {p.name:fingerprint(p) for p in [*original, *reels, *sounds]}
    os.environ.update(KIMO_INLINE_IMAGES="0", KIMO_OBSERVE="off")
    os.environ.setdefault("KIMO_MEM_MB", "640")
    binpath = str(args.binary.resolve())
    reference = []
    for idx, first, recordset in [(0, 1, range(1,9)), (1, 9, range(3,6))]:
        with Kimo(exe=binpath, timeout=180) as k:
            c = k.call
            c("new_project", width=W, height=H, fps=FPS)
            c("set_color_pipeline", settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
            tr=c("add_track")["track_id"]
            a=c("import_media",path=str(reels[idx]))["asset_id"]
            c("add_clip",track_id=tr,source_type="media",asset_id=a,start=0,duration=9/FPS,in_point=first/FPS)
            reference.append({f:image(c,out,f"independent-{idx}",f) for f in recordset})

    with Kimo(exe=binpath, timeout=180) as k:
        c=k.call
        c("new_project",width=W,height=H,fps=FPS)
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        v,a=[c("add_track")["track_id"] for _ in range(2)]
        v0,v1,m0,m1=[c("import_media",path=str(p))["asset_id"] for p in [*reels,*sounds]]
        c("pin_original_media",asset_ids=[v0,v1,m0,m1])
        pic=c("add_clip",track_id=v,source_type="media",asset_id=v0,start=1/FPS,duration=8/FPS,in_point=2/FPS)["clip_id"]
        c("set_audio",clip_id=pic,mute=True)
        mic=c("add_audio_clip",track_id=a,asset_id=m0,start=1/FPS,duration=8/FPS,in_point=117/SR)["clip_id"]
        group=c("link_av_clips",picture_clip_id=pic,audio_clip_ids=[mic])["group_id"]
        req=dict(group_id=group,record_in_frame=3,record_out_frame=6,picture=dict(asset_id=v1,source_in_frame=12),sound={mic:dict(asset_id=m1,source_in_sample=777)})
        before=image(c,out,"before",4)
        assert np.array_equal(before,reference[0][4])
        plan=c("plan_linked_source_patch",**req)
        try:
            c("apply_linked_source_patch",expected_plan_sha256=plan["plan_sha256"],**(req|dict(record_out_frame=7)))
        except KimoError as e:
            assert "stale" in str(e).lower()
        else:
            raise AssertionError("a different edit used the reviewed digest")
        res=c("apply_linked_source_patch",expected_plan_sha256=plan["plan_sha256"],**req)
        assert res["pieces"]==plan["pieces"] and len(res["pieces"])==3
        observed=[image(c,out,"edit",f) for f in range(1,9)]
        for f,img in enumerate(observed,1):
            assert np.array_equal(img,reference[int(3<=f<6)][f]), f
        assert not np.array_equal(observed[3],before)
        wav=out/"mixed.wav";c("export_audio",path=str(wav))
        with wave.open(str(wav),"rb") as w:
            assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
            got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
        # export_audio's published PCM16 writer truncates float * 32767; the
        # native source decoder scales these authored signed codes by 1/32768.
        exp=np.zeros_like(got)
        size=SR//FPS;exp[size:9*size]=raw[0][117:117+8*size]
        exp[3*size:6*size]=raw[1][777:777+3*size]
        exp=(exp.astype(np.float32)/32768*32767).astype("<i2")
        assert len(got)>=9*size and np.array_equal(exp,got)
        c("undo");assert np.array_equal(image(c,out,"undo",4),before)
        c("redo");c("save_project",path=str(out/"edit.kimo"))
    with Kimo(exe=binpath,timeout=180) as k:
        k.call("load_project",path=str(out/"edit.kimo"))
        assert np.array_equal(image(k.call,out,"reload",4),reference[1][4])
    assert all(fingerprint(p)==source_hashes[p.name] for p in [*original,*reels,*sounds])
    panel(out,observed)
    report=dict(passed=True,case="one aligned dual-system source window; not a general editor benchmark",
                original_sources=source_hashes,original_speedboat_is_vfr=True,
                source_reels="Explicit ordinal-preserving 32-frame 25fps excerpts; picture normalized to 320x180",
                old_original_frames=[22,23],new_original_frames=[72,73,74],retained_tail=[27,28,29],
                independent_picture_frames=8,exact_rgba_f32_words=8*W*H*4,
                exact_pcm16_codes=int(got.size),plan_sha256=plan["plan_sha256"],binary_sha256=fingerprint(args.binary))
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report))
if __name__=="__main__":
    main()
