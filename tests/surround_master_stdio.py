"""Discrete delivery through the production MCP process, checked by independent PCM decode.
KIMO_BIN=target/debug/kimo-mcp python3 tests/surround_master_stdio.py
"""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
from mcp_client import Kimo, KimoError

NAMES = ["FL", "FR", "FC", "LFE", "SL", "SR"]
TICK = lambda f: f * 48000 * 1001 // 30000  # independent rational clock


def pcm(frames, channels, markers):
    data = bytearray(frames * channels * 3)
    for sample, channel, amplitude in markers:
        i = 3 * (sample * channels + channel)
        data[i:i + 3] = amplitude.to_bytes(3, "little", signed=True)
    return bytes(data)


def source(path, channels, markers):
    data = pcm(48000, channels, markers)
    mask = 0x60f if channels == 6 else 3
    guid = bytes.fromhex("0100000000001000800000aa00389b71")
    fmt = struct.pack("<HHIIHHHHI16s", 0xfffe, channels, 48000, 48000*channels*3,
                      channels*3, 24, 22, 24, mask, guid)
    path.write_bytes(b"RIFF" + struct.pack("<I", 60+len(data)) + b"WAVEfmt " +
                     struct.pack("<I", len(fmt)) + fmt + b"data" + struct.pack("<I", len(data)) + data)


def check_media(path, reference, count):
    info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-show_streams",
                                              "-of", "json", str(path)]))["streams"]
    assert len(info) == 1
    s = info[0]
    assert (s["codec_name"], s["channels"], s["channel_layout"], s["sample_rate"], s["duration_ts"]) == (
        "pcm_s24le", 6, "5.1(side)", "48000", count), s
    data = subprocess.check_output(["ffmpeg", "-v", "error", "-i", str(path), "-map", "0:a:0",
                                   "-c:a", "pcm_s24le", "-f", "s24le", "-"])
    assert data == reference, "decoded 24-bit PCM differs from authored speaker/sample markers"


def refused(fn, phrase):
    try:
        fn()
    except KimoError as e:
        assert phrase in str(e), str(e)
    else:
        raise AssertionError("expected failure containing: " + phrase)


def clock_and_tail(k, d):
    # A raw sample count is not a container presentation timestamp. Check a
    # delayed MOV bed and a FLAC stream with a real internal timestamp hole.
    src = d / "source-clock.wav"
    marks = [(0,3,700001),(11700,1,-302468),(12000,2,-600001),(24000,4,345678)]
    source(src, 6, marks)
    delayed, gap = d/"delayed.mov", d/"gap.nut"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","color=black:s=32x32:r=25:d=2",
                    "-itsoffset","0.5","-i",str(src),"-map","0:v","-map","1:a",
                    "-c:v","mpeg4","-c:a","pcm_s24le",str(delayed)],check=True)
    subprocess.run(["ffmpeg","-v","error","-i",str(src),"-af",
                    "asetnsamples=n=1200,asetpts=PTS+gte(T\\,0.25)*12000+gte(T\\,0.5)","-c:a","flac",
                    "-frame_size","1200",str(gap)],check=True)
    for file, wanted in [(delayed,[(s+24000,c,a) for s,c,a in marks if s+24000<48000]),
                         (gap,[(s+(12000 if s>=12000 else 0)+(1 if s>=24000 else 0),c,a) for s,c,a in marks])]:
        k.call("new_project",width=64,height=64,fps=25)
        aid=k.call("import_media",path=str(file))["asset_id"]
        track=k.call("add_audio_clip",asset_id=aid,start=0,duration=1)["track_id"]
        master=d/(file.stem+"-print.wav")
        k.call("export_surround_master",path=str(master),routes=[{"source":"native_5_1","track_id":track}])
        check_media(master,pcm(48000,6,wanted),48000)

    # Final picture on one stem ends at .2 s. Another track extends the global
    # timeline. An L-cut to .3 s still owns its marker at sample 12,000.
    k.call("new_project",width=64,height=64,fps=25)
    tail=d/"tail.wav"
    source(tail,2,[(12000,1,167772)])
    aid=k.call("import_media",path=str(tail))["asset_id"]
    outgoing=k.call("add_audio_clip",asset_id=aid,start=0,duration=.2)
    t=outgoing["track_id"]
    incoming=k.call("add_audio_clip",asset_id=aid,track_id=t,start=.2,duration=.3)["clip_id"]
    k.call("set_split_edit",clip_id=incoming,kind="l",seconds=.1)
    k.call("delete_clip",clip_id=incoming)
    pic=k.call("add_track")["track_id"]
    k.call("add_clip",track_id=pic,source_type="solid",start=0,duration=1,color=[1,0,0,1])
    k.call("set_track_mix",track_id=t,gain_db=-6.020599913279624)
    master=d/"tail-print.wav"
    k.call("export_surround_master",path=str(master),start_frame=5,end_frame=8,
           routes=[{"source":"stereo_mix","track_id":t,"map":["FL","SR"]}])
    check_media(master,pcm(5760,6,[(2400,5,83886)]),5760)
    # Grouping an already shared strip would change its processor topology.
    refused(lambda:k.call("group_clips",clip_ids=[outgoing["clip_id"]],track_id=t),"mix")
    k.call("set_track_mix",track_id=t,gain_db=0)
    k.call("group_clips",clip_ids=[outgoing["clip_id"]],track_id=t)
    # The 0.1 s L tail must remain in the group's source extent, rather
    # than truncating its marker at the .2 s picture edge.
    k.call("set_track_mix",track_id=t,gain_db=-6.020599913279624)
    k.call("export_surround_master",path=str(master),overwrite=True,start_frame=5,end_frame=8,
           routes=[{"source":"stereo_mix","track_id":t,"map":["FL","SR"]}])
    check_media(master,pcm(5760,6,[(2400,5,83886)]),5760)
    before=master.read_bytes()
    refused(lambda: k.call("export_surround_master",path=str(master),overwrite=True,
                           routes=[{"source":"native_5_1","track_id":t}]), "nested audio")
    assert master.read_bytes()==before


def main():
    exe = Path(os.environ.get("KIMO_BIN", ROOT / "target/release/kimo-mcp")).resolve()
    start, end = 1, 6
    first, n = TICK(start), TICK(end) - TICK(start)
    with tempfile.TemporaryDirectory(prefix="kimo-discrete-51-") as tmp, Kimo(str(exe), timeout=90) as k:
        d = Path(tmp)
        k.call("new_project", width=64, height=64, fps=30000.0 / 1001)
        marks = [(27 + 11*c, c, (-1)**c * (c+1) * 32768) for c in range(6)]
        # Source-in 96 samples and timeline start 48 samples: source and program
        # clocks differ. A lead-in sentinel must never enter the selected range.
        native = d / "native.wav"
        source(native, 6, [(first+o+48, c, a) for o,c,a in marks]+[(100, 2, 70000)])
        aid = k.call("import_media", path=str(native))["asset_id"]
        nt = k.call("add_audio_clip", asset_id=aid, start=.001, in_point=.002, duration=.8)["track_id"]
        master = d / "discrete.wav"
        nr = {"track_id": nt, "source": "native_5_1"}

        def deliver(routes, **opts):
            return k.call("export_surround_master", path=str(master), start_frame=start,
                          end_frame=end, routes=routes, **opts)

        meta = deliver([nr])
        assert meta["start_sample"] == first and meta["sample_frames"] == n
        assert meta["channel_order"] == NAMES and meta["container"] == "WAVE"
        check_media(master, pcm(n,6,marks), n)
        refused(lambda: deliver([nr]), "exists")

        perm = [5,4,2,3,1,0]
        deliver([{**nr, "map": [NAMES[i] for i in perm]}], overwrite=True)
        check_media(master, pcm(n,6,[(s,perm[c],a) for s,c,a in marks]), n)

        # Existing stem mixer/strip performs the -6.0206 dB attenuation before
        # explicit FC/LFE assignment; no implicit surround upmix/normalization.
        st = d / "stereo.wav"
        stereo_marks = [(1001,0,65536),(1002,1,-131072)]
        source(st, 2, [(first+s,c,a) for s,c,a in stereo_marks])
        sa = k.call("import_media", path=str(st))["asset_id"]
        tid = k.call("add_audio_clip", asset_id=sa, start=0, duration=1)["track_id"]
        k.call("set_track_mix", track_id=tid, gain_db=-6.020599913279624)
        sr = {"track_id":tid, "source":"stereo_mix", "map":["FC","LFE"]}
        before = master.read_bytes()
        refused(lambda: deliver([nr], overwrite=True), "unrouted media tracks")
        refused(lambda: deliver([nr,{**sr,"source":"native_5_1","map":NAMES}], overwrite=True),
                "native route needs declared")
        assert master.read_bytes() == before

        deliver([{**nr,"pan":{"x":0,"y":1,"center":1,"lfe":1}}, sr], overwrite=True)
        combined = marks + [(s,c+2,a//2) for s,c,a in stereo_marks]
        check_media(master, pcm(n,6,combined), n)
        deliver([nr,{"track_id":tid, "source":"stereo_mix","pan":{"x":0,"y":-1,"lfe":0}}],
                overwrite=True)
        check_media(master, pcm(n,6,marks+[(s,c+4,a//2) for s,c,a in stereo_marks]), n)

        # Gain staging explicit: a native track at +24 dB with coincident
        # routes can exceed full scale. Do not publish that result.
        k.call("set_track_mix", track_id=nt, gain_db=24)
        # Existing peaks are small, so add one loud native clip to same track.
        hot = d / "hot.wav"
        source(hot,6,[(first+33,3,4194304)])
        ha = k.call("import_media",path=str(hot))["asset_id"]
        k.call("add_audio_clip",asset_id=ha,track_id=nt,start=0,duration=.5)
        before = master.read_bytes()
        refused(lambda: deliver([nr,sr], overwrite=True), "exceeds full scale")
        assert master.read_bytes() == before
        trimmed = deliver([nr,sr], output_gain_db=-24, overwrite=True)
        assert 0.49 <= trimmed["sample_peak_per_channel"][3] <= .51
        legacy = d / "legacy.wav"
        k.call("export_audio_as", path=str(legacy))
        legacy_info = json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(legacy)]))
        assert legacy_info["streams"][0]["channels"] == 2
        clock_and_tail(k, d)
    print(f"PASS: all {n} x 6 PCM24 samples correct for native/rerouted 5.1, two authored stereo routes, delayed/gapped stream timing, terminal L-cut, clipping protection and legacy stereo.")

if __name__ == "__main__":
    main()
