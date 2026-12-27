"""Headroom proof for authored final 5.1 float32 mastering; no music or third-party audio."""
import hashlib
import math
import os
from pathlib import Path
import struct
import subprocess
import tempfile

from surround_master_stdio import Kimo, ROOT, refused
from surround_delivery_stdio import ffmpeg_meter, source

FPS, SR = 25, 48000
N = 25 * (SR // FPS)
DOUBLE = 20 * math.log10(2)
REFERENCE = 2250000017


def signal(i):
    # Smooth, original diagnostic waveform, rounded deliberately to exact PCM24.
    return [round((.25 + ch * .105) * math.sin(math.tau*(277+11*ch)*i/SR) * (1 << 23)) / (1 << 23)
            for ch in range(6)]


def expected(first, count, gain):
    return b"".join(struct.pack("<6f", *(v*gain for v in signal(i))) for i in range(first, first+count))


def read(path):
    raw = path.read_bytes()
    assert raw[:4] == b"RIFF" and struct.unpack_from("<I", raw, 4)[0] == len(raw)-8
    chunks = {}
    i = 12
    while i < len(raw):
        ident = raw[i:i+4]
        size, = struct.unpack_from("<I", raw, i+4)
        assert ident not in chunks
        chunks[ident] = raw[i+8:i+8+size]
        i += 8 + size + size % 2
    assert i == len(raw)
    fmt = struct.unpack("<HHIIHHHHI16s", chunks[b"fmt "])
    assert fmt == (0xfffe, 6, SR, SR*24, 24, 32, 22, 32, 0x60f,
                   bytes.fromhex("0300000000001000800000aa00389b71"))
    data = chunks[b"data"]
    assert struct.unpack("<I", chunks[b"fact"])[0] == len(data)//24
    assert chunks[b"bext"].startswith(b"Kimo 5.1 float programme master")
    # An independent decoder must see the same unquantized signal, not a
    # clipped integer interpretation of the WAVEFORMATEXTENSIBLE payload.
    decoded = subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", "-i", str(path),
                                       "-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "f32le", "-"])
    assert decoded == data
    return data, struct.unpack_from("<Q", chunks[b"bext"], 338)[0]


def proof(k, d):
    c = k.call
    c("new_project", width=64, height=64, fps=FPS)
    src = d / "six discrete inputs.wav"
    source(src, N+16, signal)
    original = src.read_bytes()
    aid = c("import_media", path=str(src))["asset_id"]
    c("pin_original_media", asset_ids=[aid])
    tr = c("add_audio_clip", asset_id=aid, start=0, duration=N/SR)["track_id"]
    graph = {"routes": [{"track_id": tr, "source": "native_5_1"}],
             "master": {"gain": {"db": DOUBLE}}}
    c("set_surround_mix", graph=graph)
    state = c("get_project")
    def render(name, **opts):
        p = d / f"{name}.wav"
        r = c("export_surround_float_master", path=str(p), timeline_origin_samples=str(REFERENCE), **opts)
        data, ref = read(p)
        assert r["encoding"] == "float32" and r["bits"] == 32
        assert r["pcm_f32le_sha256"] == hashlib.sha256(data).hexdigest()
        assert ref == r["time_reference_samples"] == REFERENCE + r["start_sample"]
        overs = [sum(abs(row[ch]) > 1 for row in struct.iter_unpack("<6f", data)) for ch in range(6)]
        assert r["over_unity_samples_per_channel"] == overs
        assert r["sample_frames"] * 24 == len(data)
        return p, r, data
    full, r, data = render("unclipped")
    assert data == expected(0, N, 2)
    overs = sum(r["over_unity_samples_per_channel"])
    assert overs > 1000
    m = r["delivery"]["measurements"]
    assert m["sample_peak_dbfs"] > 3 and m["true_peak_dbtp"] >= m["sample_peak_dbfs"]
    lufs, true_peak = ffmpeg_meter(full)
    assert abs(m["integrated_lufs"]-lufs) < .11 and abs(m["true_peak_dbtp"]-true_peak) < .20
    lo, hi = 7, 19
    _, cr, crop = render("crop", start_frame=lo, end_frame=hi)
    assert cr["start_sample"] == lo*SR//FPS
    assert crop == data[lo*SR//FPS*24:hi*SR//FPS*24]
    _, atten, back = render("attenuated", output_gain_db=-DOUBLE)
    assert back == expected(0, N, 1) and sum(atten["over_unity_samples_per_channel"]) == 0
    q = d / "must not publish.wav"
    refused(lambda:c("export_surround_master", path=str(q)), "full scale")
    refused(lambda:c("export_surround_float_master", path=str(q), delivery={"mode":"verify","max_true_peak_dbtp":-1}), "target not met")
    refused(lambda:c("export_surround_float_master", path=str(q), delivery={"mode":"normalize_gain","target_lufs":-23}), "normalization")
    refused(lambda:c("export_surround_float_master", path=str(q), timeline_origin_samples="4147199999",start_frame=1), "one time-reference day")
    assert not q.exists() and c("get_project") == state
    # Explicit authoring of a limiter changes both PCM and float; the float
    # command must not bypass master processing or restart lookahead at a crop.
    c("set_surround_mix", graph={**graph, "limiter_ceiling_db":-3})
    _, _, limited = render("limited")
    _, _, lcut = render("limited crop", start_frame=lo, end_frame=hi)
    assert limited != data and lcut == limited[lo*SR//FPS*24:hi*SR//FPS*24]
    assert max(abs(v) for (v,) in struct.iter_unpack("<f", limited)) <= 10**(-3/20)+4e-8
    assert src.read_bytes() == original
    print(f"authored FLOAT32 master: {N} exact 5.1 frames, {overs} over-unity words preserved; "
          f"true peak {m['true_peak_dbtp']:.5f} dBTP; exact attenuation recovery, "
          "limiter crop and output preservation")


if __name__ == "__main__":
    exe = Path(os.environ.get("KIMO_BIN", ROOT / "target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-float-master-") as tmp, Kimo(str(exe), timeout=180) as k:
        proof(k, Path(tmp))
