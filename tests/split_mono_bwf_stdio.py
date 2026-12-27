"""Six pinned split-mono BWF files -> bit-exact multichannel PCM24, through Kimo MCP.
The source and reference are independently authored deterministic full-range PCM
test words, not recordings or music. The BWF writer exercises both RIFF and RF64,
odd-length chunks, data before/after fmt, and explicit real speaker labels.
"""
import hashlib
import os
import struct
import tempfile
from pathlib import Path

from surround_master_stdio import Kimo, NAMES, ROOT, check_media, refused

FRAMES = 49649
REFERENCE = 2250000017  # above signed 32-bit
SPEAKER_MASK = [1, 2, 4, 8, 512, 1024]
PCM_GUID = bytes.fromhex("0100000000001000800000aa00389b71")
U32 = lambda n: struct.pack("<I", n)
sha = lambda b: hashlib.sha256(b).hexdigest()


def word(channel, frame):
    code = ((frame * (channel * 2107 + 3013) + channel * 100009) % (1 << 24)) - (1 << 23)
    if frame == channel:
        code = (1 << 23) - 1
    return code.to_bytes(3, "little", signed=True)


def chunk(tag, data, header_size=None):
    return tag + U32(len(data) if header_size is None else header_size) + data + bytes(len(data) % 2)


def mono(channel, samples, *, reference=REFERENCE, bits=24, mask=None, double_bext=False,
         bad_ds64=False, bad_plst=False):
    rf64 = channel % 2 == 1
    mask = SPEAKER_MASK[channel] if mask is None else mask
    fmt = struct.pack("<HHIIHH", 1, 1, 48000, 144000, 3, bits)
    if channel >= 2:
        fmt = struct.pack("<HHIIHHHHI16s", 0xfffe, 1, 48000, 144000, 3, bits, 22, 24, mask, PCM_GUID)
    bext = bytearray(602)
    struct.pack_into("<QH", bext, 338, reference, 2)
    header = chunk(b"bext", bext) + chunk(b"fmt ", fmt) + chunk(b"JUNK", b"odd")
    if double_bext:
        header += chunk(b"bext", bext)
    if bad_plst:
        header += chunk(b"plst", bytes(4))
    data = chunk(b"data", samples, 0xffffffff if rf64 else None)
    # Legitimate RIFF chunks are not universally emitted in a fixed order.
    parts = header + data if not channel % 3 else data + header
    if rf64:
        ds = struct.pack("<QQQI", 4 + 36 + len(parts), len(samples), len(samples) // 3 + bad_ds64, 0)
        return b"RF64" + U32(0xffffffff) + b"WAVE" + chunk(b"ds64", ds) + parts
    return b"RIFF" + U32(4 + len(parts)) + b"WAVE" + parts


def inspect(path, expected, reference):
    b = path.read_bytes()
    assert b[:4] == b"RIFF" and len(b) == 8 + struct.unpack_from("<I", b, 4)[0]
    chunks = {}
    pos = 12
    while pos < len(b):
        size, = struct.unpack_from("<I", b, pos + 4)
        ident = b[pos:pos+4]
        assert ident not in chunks
        chunks[ident] = b[pos+8:pos+8+size]
        pos += 8 + size + (size % 2)
    assert pos == len(b) and chunks[b"data"] == expected
    assert chunks[b"fmt "] == struct.pack("<HHIIHHHHI16s", 65534, 6, 48000, 864000,
                                          18, 24, 22, 24, 0x60f, PCM_GUID)
    assert struct.unpack_from("<Q", chunks[b"bext"], 338)[0] == reference
    check_media(path, expected, len(expected) // 18)


def proof(k, d):
    tracks = [b"".join(word(ch, i) for i in range(FRAMES)) for ch in range(6)]
    six = b"".join(word(ch, i) for i in range(FRAMES) for ch in range(6))
    refs = {}
    originals = []
    for ch, name in enumerate(NAMES):
        f = d / f"recording {ch}.wav"
        b = mono(ch, tracks[ch])
        f.write_bytes(b)
        originals.append(b)
        refs[name] = {"path": str(f), "sha256": sha(b)}
    # Sending JSON keys in reverse speaker order must not change the routing.
    args = {"sources": dict(reversed(refs.items()))}
    cmd = lambda **kw: k.call("join_split_mono_bwf", **kw)
    k.call("new_project", width=64, height=64, fps=25)
    project = k.call("get_project")
    dst = d / "joined.wav"
    report = cmd(path=str(dst), **args)
    assert report["source_file_sha256"] == [sha(b) for b in originals]
    assert report["pcm24_sha256"] == sha(six)
    assert report["sample_frames"] == FRAMES and report["channel_order"] == NAMES
    assert report["source_time_reference_samples"] == REFERENCE
    assert report["time_reference_samples"] == REFERENCE
    inspect(dst, six, REFERENCE)
    crop_dst = d / "exact crop.wav"
    first, length = 4139, 17003
    part = six[first*18:(first+length)*18]
    cropped = cmd(path=str(crop_dst), start_sample=str(first), sample_frames=str(length), **args)
    assert cropped["pcm24_sha256"] == sha(part)
    inspect(crop_dst, part, REFERENCE + first)
    prior = dst.read_bytes()
    refused(lambda: cmd(path=str(dst), **args), "exists")
    assert dst.read_bytes() == prior
    new = d / "must_not_exist.wav"
    refused(lambda: cmd(path=str(new), start_sample=FRAMES, **args), "sample range")
    refused(lambda: cmd(path=str(new), sample_frames=0, **args), "positive")
    for ch, variant, reason in [
        (1, {"reference": REFERENCE+1}, "time reference"),
        (2, {"mask": 2}, "mask"),
        (5, {"bits": 16}, "PCM24"),
        (1, {"bad_ds64": True}, "sample count"),
        (0, {"double_bext": True}, "duplicate"),
        (1, {"bad_plst": True}, "unsupported"),
        (2, {}, "sample count"),
    ]:
        b = mono(ch, tracks[ch][3:] if not variant else tracks[ch], **variant)
        bad = d / "alternate.wav"
        bad.write_bytes(b)
        altered = {**refs, NAMES[ch]: {"path": str(bad), "sha256": sha(b)}}
        refused(lambda: cmd(path=str(new), sources=altered), reason)
        assert not new.exists()
    # Same-name, same-size, same-mtime replacement with changed samples.
    ch = 2
    f = Path(refs[NAMES[ch]]["path"])
    st = f.stat()
    decoy = bytearray(originals[ch])
    decoy[decoy.index(b"data")+8] ^= 4
    f.write_bytes(decoy)
    os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns))
    refused(lambda: cmd(path=str(new), **args), "SHA256")
    f.write_bytes(originals[ch])
    assert not new.exists()
    assert k.call("get_project") == project
    assert [Path(refs[n]["path"]).read_bytes() for n in NAMES] == originals
    print(f"native split-mono BWF: {FRAMES} complete frames, six exact PCM24 channels; "
          f"crop={length} samples, reference={REFERENCE+first}; no failed output published")


if __name__ == "__main__":
    exe = Path(os.environ.get("KIMO_BIN", ROOT / "target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-split-mono-") as tmp, Kimo(str(exe), timeout=120) as k:
        proof(k, Path(tmp))
