"""Real MCP + FFmpeg proof: straight-alpha movie and sample-aligned sound in one deliverable.
Run: KIMO_BIN=target/debug/kimo-mcp python3 tests/alpha_movie_audio_stdio.py
Requires FFmpeg with prores_ks, libvpx-vp9 and libopus.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
from mcp_client import Kimo, KimoError

def run(*args):
    return subprocess.check_output(args)

def streams(path):
    return json.loads(run("ffprobe", "-v", "error", "-show_streams", "-of", "json", path))["streams"]

def rgb(path, vp9=False):
    decoder = ("-c:v", "libvpx-vp9") if vp9 else ()
    return run("ffmpeg", "-v", "error", *decoder, "-i", path, "-map", "0:v:0", "-f", "rawvideo",
               "-pix_fmt", "rgba64le", "-")

def pcm(path):
    return run("ffmpeg", "-v", "error", "-i", path, "-map", "0:a:0", "-c:a", "pcm_s24le", "-f", "s24le", "-")

def main():
    exe = Path(os.environ.get("KIMO_BIN", ROOT / "target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-alpha-audio-") as td, Kimo(str(exe), timeout=90) as k:
        d = Path(td)
        fps = 30000.0 / 1001
        # Use an integer sample-clock oracle, independent of the Rust calculation.
        tick = lambda frame: frame * 48000 * 1001 // 30000
        first, end = 1, 6
        n = tick(end) - tick(first)
        q = dict(start=first / fps, end=end / fps)
        k.call("new_project", width=64, height=64, fps=fps)
        t = k.call("add_track")["track_id"]
        k.call("add_clip", track_id=t, source_type="solid", start=0, duration=1, color=[0.5, 0.4, 0.2, 0.25])
        bare = d / "picture.mov"
        k.call("export_alpha", format="prores4444", path=str(bare), **q)
        assert [s["codec_type"] for s in streams(bare)] == ["video"]
        reference = rgb(bare)
        assert len(reference) == (end-first)*64*64*8 and abs(int.from_bytes(reference[6:8], "little")/65535 - .25) < .01

        web = d / "silent.webm"
        k.call("export_alpha", format="webm", path=str(web), audio=True, **q)
        video, audio = streams(web)
        assert (video["codec_name"], audio["codec_name"], audio["channels"]) == ("vp9", "opus", 2)
        decoded = rgb(web, vp9=True)
        assert len(decoded) == len(reference) and abs(int.from_bytes(decoded[6:8], "little")/65535 - .25) < .02
        quiet = pcm(web)
        # Opus is lossy; only duration and a near-zero decoded signal are contractual.
        assert len(quiet) == n*6 and all(abs(int.from_bytes(quiet[i:i+3], "little", signed=True)) <= 16 for i in range(0,len(quiet),3))

        src = d / "markers.wav"
        raw = bytearray(48000 * 6)
        for off, ch, value in [(17, 0, 17001), (99, 1, -31011)]:
            i = (tick(first)+off)*6+ch*3
            raw[i:i+3] = value.to_bytes(3,"little",signed=True)
        with wave.open(str(src),"wb") as f:
            f.setparams((2,3,48000,0,"NONE","not compressed"))
            f.writeframes(raw)
        asset = k.call("import_media", path=str(src))["asset_id"]
        k.call("add_audio_clip", asset_id=asset, start=0, duration=1)
        master = d / "delivery.mov"
        k.call("export_alpha", format="prores4444", path=str(master), audio=True, **q)
        v, a = streams(master)
        assert v["codec_name"] == "prores" and (a["codec_name"],a["channels"],a["sample_rate"]) == ("pcm_s24le",2,"48000")
        assert rgb(master) == reference, "embedded audio changed delivered RGBA picture"
        out = pcm(master)
        assert len(out) == 6*n, (len(out), n)
        values = [int.from_bytes(out[i:i+3],"little",signed=True) for i in range(0,len(out),3)]
        assert [i for i,x in enumerate(values) if x] == [17*2,99*2+1], "channel or sample alignment changed"
        assert any(x & 255 for x in values), "studio PCM was reduced to 16-bit before muxing"
        try:
            k.call("export_alpha", format="png16", path=str(d/"frame_%03d.png"), audio=True, **q)
        except KimoError as e:
            assert "cannot carry audio" in str(e), e
        else:
            raise AssertionError("PNG sequence silently dropped requested audio")
        assert not list(d.glob("frame_*.png")) and not list(d.glob(".kimo-render-*"))
        print(f"PASS: 5 matching straight-alpha ProRes frames, {n} stereo PCM24 sample frames, two sample-exact markers; silent WebM/Opus and default no-audio verified.")
if __name__ == "__main__":
    main()
