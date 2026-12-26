"""Decode both streams of two actual lossless Kimo masters, not preview metadata."""
import array
import json
import os
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo

FF = ["ffmpeg", "-nostdin", "-v", "error", "-y"]
W, H, RATE = 32, 16, 48000


def decoded(path, opts):
    return subprocess.check_output(FF + ["-i", str(path)] + opts + ["pipe:1"])


def run(binary, out):
    out.mkdir(parents=True, exist_ok=True)
    snd, mov = out / "ordinals.wav", out / "ordinals.mov"
    # Same asset carries BOTH streams. Distinct frame colors are source IDs;
    # impulses at either side of both trim boundaries detect an off-by-one.
    raw = array.array("h", [0, 0]) * RATE
    for i in (3000, 12000, 18000, 30000, 35999, 36000, 42000):
        raw[2*i], raw[2*i+1] = 6400, -1700
    if sys.byteorder != "little":
        raw.byteswap()
    with wave.open(str(snd), "wb") as w:
        w.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
        w.writeframes(raw.tobytes())
    src = b"".join(bytes((20 + 8*i, 195-5*i, 8 + 3*i)) * (W*H) for i in range(24))
    subprocess.run(FF + ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}",
                         "-r", "24", "-i", "pipe:0", "-i", str(snd), "-c:v", "qtrle",
                         "-pix_fmt", "rgb24", "-c:a", "pcm_s16le", str(mov)], input=src, check=True)
    masters = []
    with Kimo(exe=str(binary.resolve())) as k:
        c = k.call
        for grouped in (False, True):
            c("new_project", width=W, height=H, fps=24)
            a = c("import_media", path=str(mov))["asset_id"]
            t = c("add_track")["track_id"]
            if grouped:
                leaf = c("add_clip", track_id=t, source_type="media", asset_id=a,
                         start=0, duration=1)["clip_id"]
                g = c("group_clips", clip_ids=[leaf])["clip_id"]
                c("move_clip", clip_id=g, start=.125)
                c("trim_clip", clip_id=g, in_point=.25, duration=.5)
            else:
                c("add_clip", track_id=t, source_type="media", asset_id=a,
                  start=.125, in_point=.25, duration=.5)
            master = out / ("nested.mkv" if grouped else "manual.mkv")
            c("export_high_bit", path=str(master), format="ffv1_16")
            masters.append((decoded(master, ["-map","0:v:0","-f","rawvideo","-pix_fmt","rgb48le"]),
                            decoded(master, ["-map","0:a:0","-f","s16le","-ac","2","-ar","48000"])))
    (pic, pcm), nested = masters
    assert nested[0] == pic, "decoded FFV1 frames differ"
    assert nested[1] == pcm, "decoded stereo PCM differs"
    size = W * H * 6
    assert len(pic) == 15 * size and len(pcm) == 30000 * 4
    frame_ids = []
    for f in range(15):
        o = size*f + (W*H//2 + W//2)*6
        red = int.from_bytes(pic[o:o+2], "little")/257
        if f < 3:
            assert red < 1.5, (f, red)
        else:
            ordinal = round((red-20)/8)
            assert abs(red - (20+8*ordinal)) < 2, (f, red)
            frame_ids.append(ordinal)
    assert frame_ids == list(range(6, 18)), frame_ids
    events = [i for i in range(30000) if int.from_bytes(pcm[4*i:4*i+2],"little",signed=True)>6300]
    assert events == [6000, 12000, 24000, 29999], events
    print(json.dumps({"master":"lossless FFV1/PCM","matched_frames":15,"source_frame_ids":frame_ids,
                      "matched_stereo_frames":30000,"pulse_indices":events}))


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    exe = Path(sys.argv[1] if len(sys.argv)>1 else os.environ.get("KIMO_BIN",root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))
    if len(sys.argv)>2:
        run(exe, Path(sys.argv[2]).resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="kimo-nested-av-") as tmp:
            run(exe, Path(tmp))
