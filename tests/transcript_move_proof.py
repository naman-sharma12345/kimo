"""End-to-end transcript move through separate CLI processes and an actual MP4.

Run with Python 3, FFmpeg and a freshly built KIMO_BIN. The fixture is local,
synthetic and temporary. Audio uses four isolated measurement frequencies.
"""
import array
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile


def run(*cmd, data=None):
    proc = subprocess.run(cmd, input=data, capture_output=True, timeout=120)
    if proc.returncode:
        raise RuntimeError(proc.stderr.decode(errors="replace"))
    return proc.stdout


def amplitude(samples, hz):
    angle = math.tau * hz / 48000
    components = [
        sum(x * func(i * angle) for i, x in enumerate(samples))
        for func in (math.cos, math.sin)
    ]
    return 2 * math.hypot(*components) / len(samples)


def check(directory):
    bin_path = os.environ.get("KIMO_BIN", "kimo")
    project = directory / "move.kimo"
    media = directory / "source.mkv"
    transcript = directory / "words.csv"
    movie = directory / "delivery.mp4"
    colors = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0)]
    tones = [400, 600, 800, 1000]
    samples = array.array("h")
    for hz in tones:
        samples.extend(round(5000 * math.sin(math.tau * i * hz / 48000)) for i in range(48000))
    if os.sys.byteorder == "big":
        samples.byteswap()
    pcm = directory / "signal.pcm"
    pcm.write_bytes(samples.tobytes())
    run("ffmpeg", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
        "-video_size", "160x90", "-framerate", "10", "-i", "pipe:0",
        "-f", "s16le", "-ar", "48000", "-ac", "1", "-i", pcm,
        "-c:v", "ffv1", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le", media,
        data=b"".join(bytes(color) * (160 * 90 * 10) for color in colors))
    transcript.write_text("word,start,end\nred,0,1\ngreen,1,2\nblue,2,3\nyellow,3,4\n",
                          encoding="utf-8")

    def call(tool, **args):
        return json.loads(run(bin_path, "--json", "call", tool, "--project", project,
                              "--args", "-", data=json.dumps(args).encode()))

    call("project_set", width=160, height=90, fps=10)
    track = call("add_track")["track_id"]
    asset = call("import_media", path=str(media))["asset_id"]
    clip = call("add_clip", track_id=track, source_type="media", asset_id=asset,
                start=0, duration=4)["clip_id"]
    call("transcript_import", path=str(transcript),
         take=dict(clip_id=clip, asset_id=asset, timeline_start=0))
    edits = [dict(op="move", from_index=1, before_index=4)]
    preview = call("transcript_edit_preview", edits=edits)
    result = call("transcript_edit_apply", edits=edits, expect_revision=preview["revision"])
    assert result["removed_words"] == 0
    run(bin_path, "export", project, movie, "--crf", "15")
    video = run("ffmpeg", "-v", "error", "-i", movie, "-an", "-vf", "scale=1:1",
                "-pix_fmt", "rgb24", "-fps_mode", "passthrough", "-f", "rawvideo", "-")
    audio = array.array("f", run("ffmpeg", "-v", "error", "-i", movie, "-vn",
                                 "-ac", "1", "-ar", "48000", "-f", "f32le", "-"))
    if os.sys.byteorder == "big":
        audio.byteswap()
    assert len(video) == 40 * 3, len(video)
    assert 192000 <= len(audio) < 192000 + 1024, len(audio)
    for second, source in enumerate([0, 2, 3, 1]):
        for frame in range(second * 10, second * 10 + 10):
            rgb = video[3 * frame:3 * frame + 3]
            assert max(abs(x-y) for x, y in zip(rgb, colors[source])) < 12, (frame, list(rgb))
        window = audio[second * 48000 + 12000:second * 48000 + 24000]
        levels = [amplitude(window, hz) for hz in tones]
        assert levels[source] > 0.08, levels
        assert max(v for i, v in enumerate(levels) if i != source) < 0.005, levels
        print(f"second {second} passed, RGB {list(rgb)}, {tones[source]} Hz")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="kimo-transcript-") as temp:
        check(Path(temp))
