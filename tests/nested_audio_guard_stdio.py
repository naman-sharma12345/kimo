"""Fail-closed nested audio delivery, using real source video and PCM.

Run: python tests/nested_audio_guard_stdio.py KIMO_MCP_BINARY OUTPUT_DIR
No downloaded media or copyrighted audio.
"""
import argparse
import array
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo, KimoError

SR = 48000
FF = ["ffmpeg", "-nostdin", "-v", "error", "-y"]


def decode_pcm(path: Path) -> bytes:
    return subprocess.check_output(
        FF + ["-i", str(path), "-map", "0:a:0", "-f", "s24le",
              "-ac", "2", "-ar", str(SR), "pipe:1"]
    )


def stream_types(path: Path) -> list[str]:
    probe = subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_entries", "stream=codec_type",
         "-of", "json", str(path)]
    )
    return [s["codec_type"] for s in json.loads(probe)["streams"]]


def proof(binary: Path, out: Path) -> None:
    out.mkdir(exist_ok=True, parents=True)
    os.environ["KIMO_INLINE_IMAGES"] = "0"
    os.environ["KIMO_OBSERVE"] = "off"

    video = out / "silent-video.mp4"
    speech = out / "dialogue-fixture.wav"
    subprocess.run(
        FF + ["-f", "lavfi", "-i", "testsrc2=s=64x64:r=24:d=1",
              "-an", "-c:v", "libx264", "-pix_fmt", "yuv420p",
              "-threads", "1", str(video)], check=True
    )
    assert stream_types(video) == ["video"]
    # Distinct deterministic, quiet pulse patterns in the two channels.
    # No music; this is a PCM test signal.
    raw = array.array("h")
    for i in range(SR):
        envelope = 1 if (12000 <= i < 16000 or 30000 <= i < 35000) else 0
        raw.extend((envelope * (i % 1024 - 512),
                    envelope * (i % 768 - 384)))
    if sys.byteorder != "little":
        raw.byteswap()
    with wave.open(str(speech), "wb") as dest:
        dest.setparams((2, 2, SR, SR, "NONE", "not compressed"))
        dest.writeframes(raw.tobytes())

    with Kimo(exe=str(binary.resolve()), timeout=120) as k:
        c = k.call

        def scene(mute_child: bool | None) -> tuple[str, str | None]:
            c("new_project", width=64, height=64, fps=24)
            video_track = c("add_track")["track_id"]
            a = c("import_media", path=str(video))["asset_id"]
            pic = c("add_clip", track_id=video_track, source_type="media",
                    asset_id=a, start=0, duration=1)["clip_id"]
            if mute_child is None:
                return pic, None
            audio_track = c("add_track")["track_id"]
            b = c("import_media", path=str(speech))["asset_id"]
            snd = c("add_audio_clip", track_id=audio_track, asset_id=b,
                    start=0, duration=1)["clip_id"]
            if mute_child:
                c("set_audio", clip_id=snd, mute=True)
            return pic, snd

        # The guard must not reject a real video stream simply because it
        # sits inside a precomp. Also verify that pure picture delivery works.
        pic, _ = scene(None)
        c("group_clips", clip_ids=[pic])
        silent_video = out / "nested-video-only.mp4"
        c("export", path=str(silent_video), audio=True)
        assert stream_types(silent_video) == ["video"]

        # Nested PCM explicitly muted before grouping is a legitimate
        # silent branch. The actual mixer must accept it and produce silence.
        pic, snd = scene(True)
        assert snd
        c("group_clips", clip_ids=[pic, snd])
        mute_wav = out / "nested-muted.wav"
        c("export_audio_as", path=str(mute_wav), overwrite=True)
        pcm = decode_pcm(mute_wav)
        assert len(pcm) == SR * 6 and not any(pcm), "muted nested audio leaked"

        pic, snd = scene(False)
        assert snd
        reference = out / "reference.wav"
        c("export_audio_as", path=str(reference), overwrite=True)
        original = decode_pcm(reference)
        assert len(original) == SR * 6 and any(original), "fixture must be audible"
        nest = c("group_clips", clip_ids=[pic, snd])["clip_id"]

        # Audible nested PCM cannot be silently discarded. Fail before
        # completed-output publication and retain the user's prior master.
        sentinel = b"prior completed master -- must remain byte identical"
        cases = [
            ("export_audio_as", ".wav", {"overwrite": True}),
            ("export", ".mp4", {"audio": True}),
            ("preview_range", ".mp4", {"audio": True}),
        ]
        for tool, suffix, opts in cases:
            path = out / ("refused-" + tool + suffix)
            path.write_bytes(sentinel)
            try:
                c(tool, path=str(path), **opts)
            except KimoError as err:
                message = str(err).lower()
                assert ("nest" in message or "precomp" in message) and "audio" in message, (
                    tool, str(err)
                )
            else:
                raise AssertionError(f"{tool} silently accepted audible nested media")
            assert path.read_bytes() == sentinel, (tool, "prior master changed")

        # Explicitly picture-only processing stays available as recovery.
        picture_only = out / "nested-picture-only.mp4"
        c("export", path=str(picture_only), audio=False)
        assert stream_types(picture_only) == ["video"]

        # Ungroup preserves the original dialogue samples; this proves the
        # rejection was a real missing nested-render path, not absent audio.
        c("ungroup_clip", clip_id=nest)
        recovery = out / "ungrouped.wav"
        c("export_audio_as", path=str(recovery), overwrite=True)
        assert decode_pcm(recovery) == original, "ungroup changed reference PCM"

    result = {
        "video_only_nested_export": "pass",
        "muted_media_nested_pcm": "pass",
        "audible_nested_refusal_preserves_existing_masters": [c[0] for c in cases],
        "picture_only_recovery": "pass",
        "ungroup_pcm_restored": True,
    }
    print(json.dumps(result, indent=2))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    default_binary = Path(__file__).resolve().parents[1] / "target" / "release" / (
        "kimo-mcp.exe" if os.name == "nt" else "kimo-mcp"
    )
    parser.add_argument(
        "binary", nargs="?", type=Path,
        default=Path(os.environ.get("KIMO_BIN", str(default_binary))),
    )
    parser.add_argument("output", nargs="?", type=Path)
    args = parser.parse_args()
    if args.output is not None:
        proof(args.binary, args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="kimo-nested-audio-guard-") as temp:
            proof(args.binary, Path(temp))


if __name__ == "__main__":
    main()
