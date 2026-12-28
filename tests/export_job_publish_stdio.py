"""Regression: a fast background export must not replace a master until its media verifies.

Uses the production MCP stdio entry point with a real tagged silent AVC
source, then injects incomplete/failed full-packet evidence only for the
staged candidate on POSIX. The publication success case runs on all platforms. No downloads.
Run: KIMO_BIN=target/debug/kimo-mcp python3 tests/export_job_publish_stdio.py
"""
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
from mcp_client import Kimo

def main():
    exe = pathlib.Path(os.environ.get("KIMO_BIN", ROOT / "target/release/kimo-mcp")).resolve()
    ff, fp = shutil.which("ffmpeg"), shutil.which("ffprobe")
    if not ff or not fp:
        raise SystemExit("install ffmpeg and ffprobe first")
    cwd = os.getcwd()
    with tempfile.TemporaryDirectory(prefix="kimo-job-publish-") as td:
        os.chdir(td)
        try:
            exercise(exe, ff, fp)
        finally:
            os.chdir(cwd)

def exercise(exe, ff, fp):
    src = pathlib.Path("media with spaces/clip's source.mp4")
    src.parent.mkdir()
    subprocess.run([ff, "-v", "error", "-f", "lavfi", "-i", "color=red:s=160x90:r=25:d=1",
                    "-vf", "setsar=1", "-filter_threads", "1", "-an", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-threads:v", "1", "-bf", "2",
                    "-x264-params", "colorprim=bt709:transfer=bt709:colormatrix=bt709:open-gop=0", "-color_range", "tv", "-colorspace", "bt709",
                    "-color_primaries", "bt709", "-color_trc", "bt709", "-chroma_sample_location", "left", "-video_track_timescale", "1000", str(src)], check=True)
    output = pathlib.Path("renders/master.mp4")
    output.parent.mkdir()
    earlier = b"previous master"
    output.write_bytes(earlier)
    # Scratch for one job must never truncate unrelated neighboring files.
    sentinels = [pathlib.Path(str(output) + suffix) for suffix in (".partial.mp4", ".concat.txt")]
    for sibling in sentinels:
        sibling.write_bytes(b"keep me")

    env = {}
    if os.name == "posix":
        shims = pathlib.Path("shim").resolve()
        shims.mkdir()
        shim = shims / "ffprobe"
        shim.write_text("""#!/bin/sh
# Admission must consume genuine complete source evidence. Fault only after
# the real stream-copy child has completed and candidate verification reads.
if [ -f "$KIMO_TEST_COPIED" ]; then
  for arg do
    case "$arg" in packet=pts,dts,duration*)
      case "$(cat "$KIMO_TEST_FAULT")" in
        empty) exit 0 ;;
        partial) printf '{"packets":[]}\\n'; exit 0 ;;
        badexit) "$KIMO_TEST_FFPROBE" "$@"; exit 1 ;;
        stderrzero) "$KIMO_TEST_FFPROBE" "$@"; printf 'injected decoder error\\n' >&2; exit 0 ;;
      esac
    esac
  done
fi
exec "$KIMO_TEST_FFPROBE" "$@"
""")
        shim.chmod(0o755)
        fault = pathlib.Path("fault").resolve()
        fault.write_text("ok")
        copied = pathlib.Path("copied").resolve()
        encoder = shims / "ffmpeg"
        encoder.write_text("""#!/bin/sh
is_copy=0
for arg do
  if [ "$arg" = copy ]; then is_copy=1; fi
done
"$KIMO_TEST_FFMPEG" "$@"
s=$?
if [ "$is_copy" = 1 ] && [ "$s" = 0 ]; then : > "$KIMO_TEST_COPIED"; fi
exit "$s"
""")
        encoder.chmod(0o755)
        env = {"PATH": f"{shims}{os.pathsep}{os.environ['PATH']}",
           "KIMO_TEST_FFPROBE": fp, "KIMO_TEST_FFMPEG": ff,
           "KIMO_TEST_FAULT": str(fault), "KIMO_TEST_COPIED": str(copied)}
    from unittest.mock import patch
    with patch.dict(os.environ, env), Kimo(str(exe), timeout=90) as k:
        k.call("new_project", width=160, height=90, fps=25, render_quality="legacy")
        track = k.call("add_track")["track_id"]
        asset = k.call("import_media", path=str(src))["asset_id"]
        k.call("add_clip", track_id=track, source_type="media", asset_id=asset, start=0, duration=1)

        def run(dst, want):
            if os.name == "posix":
                copied.unlink(missing_ok=True)
            r = k.call("export_job_start", path=str(dst), wait=True)
            assert r["path_used"]["mode"] == "stream_copy", r
            s = r["status"]
            assert s["state"] == want, s
            assert k.call("job_status", job_id=r["job_id"])["state"] == want
            return s

        if os.name == "posix":
            for mode in ("empty", "partial", "badexit", "stderrzero"):
                fault.write_text(mode)
                s = run(output, "failed")
                assert "export_unverified" in s["error"] and s["result"] is None, s
                assert output.read_bytes() == earlier
            fresh = output.with_name("new master.mp4")
            run(fresh, "failed")
            assert not fresh.exists()
            fault.write_text("ok")
        s = run(output, "done")
        v = s["result"]["verify"]
        assert s["result"]["verified"] and v["verified"] and v["counted_by"] == "decoded_frames", s
        assert v["decoded_frames"] == 25 and v["pts_monotonic"] and v["all_packet_payload_sha256_equal"] and v["complete_native_yuv420p_frame_sha256_equal"], s
        # Independent *decode*, not the production fast path's packet count.
        dec = subprocess.check_output([fp, "-v", "error", "-count_frames", "-select_streams", "v:0",
                                       "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0", str(output)])
        assert dec.strip() == b"25", dec
        assert all(f.read_bytes() == b"keep me" for f in sentinels)
        assert not list(output.parent.glob(".kimo-render-*"))
    print("PASS: verified 25-frame whole-source copy replaced master; siblings untouched. " +
          ("Five failed verifications left destinations intact." if os.name == "posix" else "POSIX fault injection not run."))

if __name__ == "__main__":
    main()
