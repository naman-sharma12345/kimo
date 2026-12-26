"""End-to-end MCP proof for picture-only film chunks and audible range exports.

Run: python3 tests/picture_only_export_proof.py /path/to/kimo-mcp
Requires ffmpeg/ffprobe. On POSIX a transparent exec wrapper additionally counts
audio decodes so an unchanged video cannot hide a redundant soundtrack mix.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo


def probe(path):
    data = subprocess.check_output(["ffprobe", "-v", "error", "-count_frames",
                                    "-show_entries", "stream=codec_type,nb_read_frames",
                                    "-of", "json", str(path)])
    streams = json.loads(data)["streams"]
    return ([s["codec_type"] for s in streams],
            int(next(s["nb_read_frames"] for s in streams if s["codec_type"] == "video")))


def proof(exe, work):
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("ffmpeg must be on PATH")
    sample = work / "dialogue.wav"
    subprocess.run([ffmpeg, "-v", "error", "-f", "lavfi", "-i",
                    "sine=frequency=440:duration=0.5", "-ar", "48000", str(sample)], check=True)
    trace = work / "audio-decodes"
    trace.touch()
    env = {"KIMO_SPECTATOR": "off", "KIMO_AUTO_PROXY": "off"}
    if os.name == "posix":
        wrapper = work / "ffmpeg"
        wrapper.write_text("#!" + sys.executable + "\n"
                           "import os, sys\n"
                           "if '-vn' in sys.argv and os.environ['KIMO_PROOF_SOURCE'] in sys.argv:\n"
                           "    with open(os.environ['KIMO_PROOF_TRACE'], 'a') as f: f.write('decode\\n')\n"
                           "os.execv(os.environ['KIMO_PROOF_FFMPEG'], [os.environ['KIMO_PROOF_FFMPEG'], *sys.argv[1:]])\n")
        wrapper.chmod(0o755)
        env.update(PATH=str(work) + os.pathsep + os.environ["PATH"],
                   KIMO_PROOF_SOURCE=str(sample), KIMO_PROOF_TRACE=str(trace),
                   KIMO_PROOF_FFMPEG=ffmpeg)
    evidence, failures = {}, []
    with patch.dict(os.environ, env), Kimo(str(exe)) as k:
        evidence["engine"] = k.server_info
        k.call("project_set", width=80, height=48, fps=24)
        t = k.call("add_track")["track_id"]
        k.call("add_clip", track_id=t, source_type="solid", color=[0.15, 0.3, 0.62],
               start=0.0, duration=0.5)
        a = k.call("import_media", path=str(sample))["asset_id"]
        t2 = k.call("add_track")["track_id"]
        k.call("add_clip", track_id=t2, source_type="media", asset_id=a,
               start=0.0, duration=0.5)

        def check_case(label, audio, expected_frames, **opts):
            out = work / (label + ".mp4")
            args = {"path": str(out)}
            if audio is not None:
                args["audio"] = audio
            before = len(trace.read_text().splitlines())
            result = k.call("export", **args, **opts)
            assert result.get("ok", True), result
            ndec = len(trace.read_text().splitlines()) - before
            streams, count = probe(out)
            rec = {"streams": streams, "frames": count}
            if os.name == "posix":
                rec["source_audio_decodes"] = ndec
            evidence[label] = rec
            expected = ["video"] if audio is False else ["video", "audio"]
            if streams != expected or count != expected_frames:
                failures.append(f"{label}: expected {expected}, {expected_frames} frames; got {rec}")
            # Positive controls here cover the audible overlap only.
            if os.name == "posix" and ((audio is False and ndec != 0) or
                                       (audio is not False and ndec < 1)):
                failures.append(f"{label}: unexpected source audio decodes: {ndec}")

        check_case("full_default", None, 12)
        check_case("full_silent", False, 12)
        check_case("range_silent", False, 6, start=0.125, end=0.375)
        check_case("range_audio", True, 6, start=0.125, end=0.375)
        # Only two frames from the end of a longer sequence. The dialogue is
        # minutes away; a video-only chunk must not decode its soundtrack.
        k.call("add_clip", track_id=t, source_type="solid", color=[0.07, 0.42, 0.36],
               start=59.5, duration=0.5)
        check_case("silent_chunk", False, 2, start=59.75, end=59.75 + 2/24)
    print(json.dumps(evidence, indent=2))
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mcp_binary", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kimo-picture-proof-") as tmp:
        proof(args.mcp_binary.resolve(), Path(tmp).resolve())
