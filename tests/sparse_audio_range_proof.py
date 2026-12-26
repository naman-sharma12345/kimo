#!/usr/bin/env python3
"""MCP proof: final 1/2 s of a 2-hour edit with real audio under 360 MiB.

Regresses feature-length PCM allocations, without claiming to render two hours
of footage. The short control and tail selection must decode to identical stereo
AAC PCM, not just two files with nonempty audio tracks. Requires ffmpeg/ffprobe.
"""
import argparse
import array
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import threading
import time
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo, KimoError


def hash_pcm(movie):
    raw = subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", "-i", str(movie),
        "-map", "0:a:0", "-f", "s16le", "-ac", "2", "-ar", "48000", "-"])
    if len(raw) < 48000 * 4 // 2 or max(abs(v) for v in array.array("h", raw)) < 500:
        raise AssertionError("missing audible stereo output")
    return hashlib.sha256(raw).hexdigest(), len(raw) // 4


def rss_tree(pid):
    """Linux, includes FFmpeg and its parent's other worker threads."""
    pending, seen, rss = [pid], set(), 0
    while pending:
        pid = pending.pop()
        if pid in seen:
            continue
        seen.add(pid)
        root = Path("/proc") / str(pid)
        try:
            status = (root / "status").read_text()
            rss += next((int(line.split()[1]) for line in status.splitlines()
                         if line.startswith("VmRSS:")), 0)
            for children in (root / "task").glob("*/children"):
                try:
                    pending += [int(v) for v in children.read_text().split()]
                except FileNotFoundError:
                    pass
        except (ProcessLookupError, FileNotFoundError):
            pass
    return rss


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("binary", type=Path); ap.add_argument("output", nargs="?", type=Path)
    args = ap.parse_args()
    out = (args.output or Path(tempfile.mkdtemp())).resolve(); out.mkdir(exist_ok=True, parents=True)
    os.environ["KIMO_MEM_MB"] = "360"
    cue = out / "stereo-click-fixture.wav"
    with wave.open(str(cue), "wb") as w:
        w.setparams((2, 2, 44100, 0, "NONE", ""))
        w.writeframes(b"".join(struct.pack("<hh", 20000 if i % 627 < 57 else 0,
                             -15000 if i % 412 < 41 else 0) for i in range(44100)))
    # Use a real held media asset rather than a generated timeline solid. It has
    # no sound stream but is unmuted and spans every one of the 172,800 frames.
    plate = out / "silent-plate.png"
    subprocess.run(["ffmpeg","-nostdin","-v","error","-y","-f","lavfi","-i",
                    "color=c=0x19283c:size=160x90","-frames:v","1",str(plate)],check=True)
    results = {}
    for name, end in [("control", 2), ("film", 7200)]:
        with Kimo(str(args.binary.resolve()), timeout=120) as k:
            c=k.call
            c("new_project",width=160,height=90,fps=24)
            tr=c("add_track")["track_id"]
            pic=c("import_media",path=str(plate))["asset_id"]
            c("add_clip",track_id=tr,source_type="media",asset_id=pic,start=0,duration=end)
            a=c("import_media",path=str(cue))["asset_id"]
            c("add_audio_clip",asset_id=a,start=end-0.75,duration=0.75)
            project=out / (name+".kimo"); movie=out / (name+".mp4")
            c("save_project",path=str(project)); c("load_project",path=str(project))
            stop=threading.Event(); peak=[0]
            def sample():
                while not stop.is_set():
                    peak[0]=max(peak[0],rss_tree(k.p.pid)); stop.wait(0.015)
            sampler=threading.Thread(target=sample,daemon=True); sampler.start()
            before=time.monotonic()
            try:
                c("export",path=str(movie),start=end-0.5,end=end,audio=True,low_memory=True)
            finally:
                stop.set();sampler.join()
            elapsed=time.monotonic()-before
            if name == "film":
                # Master analysis is non-local: too large for this cap, and must
                # fail without replacing the deliverable this user already has.
                scoped = json.loads(project.read_text())
                scoped["master_speech_level"] = 1.5
                fallback = out / "global-master.kimo"
                fallback.write_text(json.dumps(scoped))
                c("load_project",path=str(fallback))
                master = out / "existing-master.mp4"
                master.write_bytes(b"preserve last successful export")
                fresh = out / "failed-fresh.mp4"
                if fresh.exists(): raise AssertionError("test directory has conflicting previous failed-fresh master")
                for target in [master, fresh]:
                    try:
                        c("export",path=str(target),start=end-0.5,end=end,audio=True,low_memory=True)
                    except KimoError as e:
                        if "reference mix" not in str(e): raise
                    else:
                        raise AssertionError("expected explicit over-budget global mix error")
                if master.read_bytes() != b"preserve last successful export" or fresh.exists():
                    raise AssertionError("failed export published or replaced a master")
        streams=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames",
            "-show_entries","stream=codec_name,nb_read_frames,sample_rate,duration,channels","-of","json",str(movie)]))["streams"]
        if not any(s["codec_name"] == "h264" and s["nb_read_frames"] == "12" for s in streams):
            raise AssertionError(streams)
        if not any(s["codec_name"] == "aac" and s["sample_rate"] == "48000" and s["channels"] == 2 for s in streams):
            raise AssertionError(streams)
        digest,frames=hash_pcm(movie)
        results[name]={"timeline_seconds":end,"selected_seconds":0.5,"pcm_sha256":digest,
                       "decoded_stereo_frames_including_aac_padding":frames,"streams":streams,
                       "export_seconds":round(elapsed,3),"sampled_process_tree_peak_KiB":peak[0] or None}
    assert results["control"]["pcm_sha256"] == results["film"]["pcm_sha256"],results
    receipt={"memory_limit_MiB":360,"results":results}; print(json.dumps(receipt))
    (out/"evidence.json").write_text(json.dumps(receipt,indent=2)+"\n")

if __name__ == "__main__":
    main()
