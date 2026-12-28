"""Independent SDK/native VFR proof for *scene-relative* BT.2100 HLG originals.

Requires ffmpeg/libx264 (10 bit), ffprobe, numpy, Pillow and the ASWF OpenEXR
Python bindings. --legacy-engine is the actual accepted W31 binary; it must
not be the candidate. --fixtures-only validates the fixture authoring without
making any claim about candidate output. The real CC0 plate is not HDR camera
footage; its deliberately authored HLG derivative tests the editing pipeline.
"""
import argparse
from copy import deepcopy
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import subprocess

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw

from managed_native_vfr_highbit import (
    P420, P422, clock, dims, framebytes, frames as sdr_frames, make_authored,
    native, setup,
)
from managed_native_vfr_stock import (
    ACESCG, REC709, RATE, START, append_padding, expected, lanczos,
    make_synthetic, matrix, rec709_native, sec, settings,
)
from managed_vfr_creative_stock import GRADE, checked_refusal, compare, pixels, prop, sequence
from verified_vfr_stock import Kimo, file_sha

HLG = "bt2020_hlg_scene"
REC2020 = np.array([[.708, .292], [.170, .797], [.131, .046], [.3127, .3290]])
A = .17883277
B = 1 - 4*A
C = .5 - A*np.log(4*A)
PTS = [40*i for i in range(30) if i not in (4, 12)]
NEUTRAL = np.array([0, 32, 64, 501, 502, 503, 939, 940, 941, 1023])
STOCK_SHA = "54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def synth(pf, w, h):
    y, x = np.indices((h, w))
    cw, ch = dims(pf, w, h)
    cy, cx = np.indices((ch, cw))
    for i in range(30):
        yy = (179*i + 13*x + 23*y) % 1024
        cb = (17*i + 107*cx + 215*cy) % 1024
        cr = (667 - 41*i + 161*cx - 47*cy) % 1024
        yy[:12] = NEUTRAL[x[:12] % len(NEUTRAL)]
        cb[:8] = 512
        cr[:8] = 512
        yield b"".join(v.astype("<u2").tobytes() for v in (yy, cb, cr))


def stock_planes(stock, w, h):
    # Assign the untagged plate an explicit BT.709 limited-range interpretation
    # for fixture authoring only. No recovery of missing camera metadata.
    raw = subprocess.check_output([
        "ffmpeg", "-v", "error", "-threads", "1", "-i", str(stock), "-an",
        "-vf", f"scale={w}:{h}:flags=lanczos:in_range=tv:in_color_matrix=bt709:out_range=pc",
        "-filter_threads", "1", "-pix_fmt", "rgb48le", "-threads:v", "1",
        "-fps_mode", "passthrough", "-frames:v", "30", "-f", "rawvideo", "-",
    ])
    rgb = np.frombuffer(raw, "<u2").reshape(30, h, w, 3)
    for frame in rgb:
        r = frame.astype(float)/65535
        scene = np.where(r < .081, r/4.5, ((r+.099)/1.099)**(1/.45))
        # Authored relative-light plate; compression into these codes is the test input.
        s = np.maximum(scene @ matrix(REC709, REC2020).T, 0)
        q = np.sqrt(3*s)
        hi = s > 1/12
        q[hi] = A*np.log(12*s[hi]-B)+C
        l = q @ np.array([.2627, .678, .0593])
        u = (q[..., 2]-l)/(2*(1-.0593))
        v = (q[..., 0]-l)/(2*(1-.2627))
        # Store left-sited 4:2:0, with chroma between the two vertical rows.
        def subsample(a):
            return .5*(a[::2, ::2]+a[1::2, ::2])
        yield b"".join(np.rint(z).clip(0, 1023).astype("<u2").tobytes() for z in
                       (64+876*l, 512+896*subsample(u), 512+896*subsample(v)))


def encode(path, pf, w, h, source_frames, trc="arib-std-b67"):
    # ISO/IEC AVC VUI orthogonal to the MP4 colr atom. Numeric AVC values
    # avoid libx264 alias differences between HLG and SMPTE 2084 releases.
    vui = {"arib-std-b67":18, "smpte2084":16}[trc]
    tags = ["-color_range", "tv", "-colorspace", "bt2020nc", "-color_primaries",
            "bt2020", "-color_trc", trc, "-chroma_sample_location", "left"]
    frames = list(source_frames)
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", pf,
        "-s", f"{w}x{h}", "-r", "25", *tags, "-i", "-", "-vf",
        r"select=not(eq(n\,4)+eq(n\,12)),setsar=1", "-filter_threads", "1",
        "-an", "-c:v", "libx264", "-qp", "0", "-g", "1", "-bf", "0",
        "-pix_fmt", pf, "-threads:v", "1", "-x264-params",
        f"colorprim=9:transfer={vui}:colormatrix=9", *tags, "-enc_time_base", "1:1000",
        "-video_track_timescale", "1000", "-fps_mode", "passthrough", "-n", str(path)],
        input=b"".join(frames), check=True)
    append_padding(path)
    q = probe(path)
    assert len(q["streams"]) == 1
    fields = ["pix_fmt", "width", "height", "sample_aspect_ratio", "color_range",
              "color_space", "color_primaries", "color_transfer", "chroma_location"]
    for f in [q["streams"][0], *q["frames"]]:
        assert [f[key] for key in fields] == [pf,w,h,"1:1","tv","bt2020nc","bt2020",trc,"left"]
    assert [f["pts"] for f in q["frames"]] == PTS
    assert q["streams"][0]["time_base"] == "1/1000" and q["streams"][0]["duration_ts"] == 1200
    want = [frame for i, frame in enumerate(frames) if i not in (4, 12)]
    assert native(path, pf) == b"".join(want)
    return want


def probe(path):
    return json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-show_streams",
        "-show_frames", "-of", "json", str(path)]))


def scene_oracle(frame, pf, w, h, gamut):
    """Rebuild each frame with float64 arithmetic from the authored word ledger."""
    a = np.frombuffer(frame, "<u2").astype(float)
    cw,ch = dims(pf, w, h)
    n, cn = w*h, cw*ch
    assert len(a) == n + 2*cn
    ix, wx = lanczos(np.arange(w)/2, cw)
    def lift(data):
        pl = (data.reshape(ch,cw)-512)/896
        horiz = np.sum(pl[:,ix]*wx, axis=-1)
        if pf == P422:
            return horiz
        iy, wy = lanczos((np.arange(h)-.5)/2, ch)
        return np.sum(horiz[iy]*wy[:,:,None], axis=1)
    y = (a[:n].reshape(h,w)-64)/876
    u, v = lift(a[n:n+cn]), lift(a[n+cn:])
    r, b = y+2*(1-.2627)*v, y+2*(1-.0593)*u
    q = np.stack((r, (y-.2627*r-.0593*b)/.678, b), axis=2)
    mag = np.abs(q)
    out = mag**2 / 3
    hi = mag > .5
    out[hi] = (np.exp((mag[hi]-C)/A)+B)/12
    lin = np.copysign(out, q) @ matrix(REC2020, REC709 if gamut == 0 else ACESCG).T
    return np.concatenate([lin, np.ones((h,w,1))], axis=2).astype(np.float32)


def changing_tags(folder, initial, changed):
    assert initial.parent == changed.parent == folder
    manifest = folder/"concat.txt"
    manifest.write_text(f"file '{initial.name}'\nfile '{changed.name}'\n")
    out = folder/"dynamic-hlg-to-pq.mp4"
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-f", "concat", "-safe", "0",
                    "-i", str(manifest), "-c", "copy", "-an", "-n", str(out)], check=True)
    q = probe(out)
    assert q["streams"][0]["color_transfer"] == "arib-std-b67"
    assert [f["color_transfer"] for f in q["frames"]] == ["arib-std-b67"]*28 + ["smpte2084"]*28
    return out


def read203(path, gamut):
    with OpenEXR.File(str(path), separate_channels=True) as exr:
        assert exr.header()["whiteLuminance"] == 203.
        np.testing.assert_allclose(exr.header()["chromaticities"],
                                   (REC709 if gamut == 0 else ACESCG).ravel(), rtol=0, atol=1e-6)
        pix = np.stack([exr.channels()[c].pixels.copy() for c in "RGBA"],axis=2)
        assert pix.dtype == np.float32
        return pix


def run_hlg(engine, folder, src, pf, w, h, authored, controls=False):
    folder.mkdir()
    count = 8
    ords, _ = clock(PTS, 1200, 123, count)
    idx = 2
    out = {"source_sha256":file_sha(src), "hz":"24000/1001", "native_frames":len(authored),
           "native_format":pf, "native_bytes":sum(map(len,authored)), "comparisons":{}}
    with Kimo(str(engine)) as k:
        aid, _, clip = setup(k,src,w,h,123,count,0)
        receipt = k.call("set_original_vfr_conform", asset_id=aid, enabled=True,
                         source_color=HLG)["working_color"]
        assert receipt["native_code_bits"] == 10 and receipt["binding_version"] == 3
        assert receipt["source_domain"] == "scene_relative" and receipt["source_color"] == HLG
        assert receipt["display_ootf_applied"] is receipt["reference_white_applied_to_source"] is False
        binding = k.call("get_project")["editorial"]["original_vfr"][aid]
        assert binding["version"] == 3 and binding["source_color"] == HLG
        assert binding["presentation_ticks"] == PTS and binding["exclusive_end_tick"] == 1200
        assert binding["native_layout"] == pf and "native_yuv420p_frame_sha256" not in binding
        assert binding["native_10bit_yuv_frame_sha256"] == list(map(digest,authored))
        assert binding["original_sha256"] == file_sha(src)
        refuse = out["refusals"] = {}
        for gamut in (0,3):
            k.call("set_color_pipeline",settings=settings(gamut))
            oracle = [scene_oracle(frame,pf,w,h,gamut) for frame in authored]
            path = folder/f"scene-g{gamut}.exr"
            k.call("render_float_exr", time=sec(START+idx), path=str(path))
            got = pixels(path,gamut)
            out["comparisons"][f"plain-g{gamut}"] = compare(got,oracle[ords[idx]],str(path))
            if controls:
                row = got[0,:len(NEUTRAL),0]
                assert np.all(np.diff(row)>0) and row[2]==0 and row[-1]>1 and row[0]<0
                assert abs(row[4]-1/12)<1e-7 and abs(row[7]-1)<1e-7
                out["neutral_controls"] = list(zip(NEUTRAL.tolist(),row.tolist()))
            k.call("set_color_pipeline",settings=dict(settings(gamut),reference_white=203))
            w203 = folder/f"scene-g{gamut}-white203.exr"
            k.call("render_float_exr",time=sec(START+idx),path=str(w203))
            assert np.array_equal(read203(w203,gamut).view("u4"),got.view("u4"))
        k.call("set_color_pipeline",settings=settings(3))
        # Not just the ingest call: a fractional retime, native signed grade, hard crop
        # and opacity are evaluated on complete stock/control frames, before/after reload.
        k.call("set_speed",clip_id=clip,speed=1000/1001)
        ords,_ = clock(PTS,1200,123,count,Fraction(1000,1001))
        for key,val in [("x",7),("y",-5),("opacity",.625)]:
            prop(k,clip,key,val)
        k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)
        out["comparisons"]["associated"] = sequence(k,folder/"associated",3,"associated",
            START,count,oracle,ords,7,-5,.625)
        k.call("split_clip",clip_id=clip,at=sec(START+3))
        saved = folder/"split.kimo"
        k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text())
        assert doc["kimo"]["schema_version"] == 30 and doc["editorial"]["original_vfr"][aid]==binding
        k.call("load_project",path=str(saved))
        out["comparisons"]["straight-reopen"] = sequence(k,folder/"straight",3,"straight",
            START,count,oracle,ords,7,-5,.625)
        if controls:
            refuse["unmanaged"] = checked_refusal(k,"set_color_pipeline","native 10-bit VFR requires",settings={"enabled":False})
            refuse["clip_override"] = checked_refusal(k,"set_clip_input_color","plain forward",clip_id=clip,gamut=1,transfer=7)
            for key in ("missing_color","downgraded_binding","downgraded_schema"):
                bad=deepcopy(doc)
                v=bad["editorial"]["original_vfr"][aid]
                if key=="missing_color": del v["source_color"]
                if key=="downgraded_binding": v["version"]=2
                if key=="downgraded_schema": bad["kimo"]["schema_version"]=29
                f=folder/(key+".kimo");f.write_text(json.dumps(bad))
                refuse[key]=checked_refusal(k,"load_project","schema_version 30" if key=="downgraded_schema" else "inventories conflict",path=str(f))
            # A coherent old-format forgery cannot force actual HLG material
            # down the legacy SDR branch even when its native frame hashes match.
            bad=deepcopy(doc)
            b=bad["editorial"]["original_vfr"][aid]
            del b["source_color"]; b["version"]=2; bad["kimo"]["schema_version"]=29
            forged=folder/"coherent-sdr-forgery.kimo";forged.write_text(json.dumps(bad))
            k.call("load_project",path=str(forged))
            prior=file_sha(path)
            refuse["forged_legacy_color"]=checked_refusal(k,"render_float_exr","tagged BT.709",time=sec(START+idx),path=str(path))
            assert file_sha(path)==prior
            k.call("load_project",path=str(saved))
            # Bitwise identical stat, genuinely different content; restore the generated fixture.
            before = src.read_bytes(); st=src.stat(); prior=file_sha(path)
            try:
                changed=bytearray(before);changed[-1]^=1;src.write_bytes(changed)
                os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
                assert src.stat().st_mtime_ns==st.st_mtime_ns and src.stat().st_size==st.st_size
                refuse["stale"]=checked_refusal(k,"render_float_exr","changed",time=sec(START+idx),path=str(path))
                assert file_sha(path)==prior
            finally:
                src.write_bytes(before);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    return out


def binding_wire(saved):
    """Select the exact serialized JSON object bytes (including whitespace/order)."""
    text = saved.read_text()
    marker = '"original_vfr": '
    assert text.count(marker) == 1
    start = text.index(marker) + len(marker)
    _, n = json.JSONDecoder().raw_decode(text[start:])
    return text[start:start+n].encode()


def cut_project(engine, folder, sources):
    """Four record frames per source, including the irregular authored 160 ms gap."""
    folder.mkdir()
    w,h = 96,64
    count = 4
    with Kimo(str(engine)) as k:
        k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
        k.call("project_set",auto_motion_blur=0)
        k.call("set_color_pipeline",settings=settings(3))
        tr = k.call("add_track")["track_id"]
        ords,_ = clock(PTS,1200,123,count)
        ledger, ids, clips = [],[],[]
        for i,(src,pf,raw,is_hlg) in enumerate(sources):
            aid = k.call("import_media",path=str(src))["asset_id"]
            clip = k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,
                          start=sec(START+i*count),duration=sec(count),in_point=.123)["clip_id"]
            k.call("set_original_vfr_conform",asset_id=aid,enabled=True,**({"source_color":HLG} if is_hlg else {}))
            ids.append(aid);clips.append(clip)
            if is_hlg:
                ref = [scene_oracle(v,pf,w,h,3) for v in raw]
            elif pf=="yuv420p":
                n=w*h*3//2
                ref=[expected(rec709_native(raw[j:j+n],w,h),3) for j in range(0,len(raw),n)]
            else:
                ref=sdr_frames(raw,pf,w,h,3)
            ledger.extend(ref[j] for j in ords)
        if any(s[-1] for s in sources):
            by_id = {m["asset_id"]:m for m in k.call("inspect_color_pipeline")["media_input_contracts"]}
            for aid,(_,_,_,is_hlg) in zip(ids,sources,strict=True):
                m = by_id[aid]
                assert (m["input_gamut_id"],m["input_transfer_id"]) == ((1,7) if is_hlg else (0,8))
                assert m.get("native_source_color") == (HLG if is_hlg else None)
            assert all(by_id[aid].get("display_ootf_applied") is False for aid,s in zip(ids,sources) if s[-1])
        saved = folder/"cuts.kimo";k.call("save_project",path=str(saved))
        doc = json.loads(saved.read_text())
        assert doc["kimo"]["schema_version"] == (30 if any(s[-1] for s in sources) else 29)
        for aid,(_,pf,data,is_hlg) in zip(ids,sources,strict=True):
            b=doc["editorial"]["original_vfr"][aid]
            assert b["version"]== (3 if is_hlg else 1 if pf=="yuv420p" else 2)
            assert b.get("source_color") == (HLG if is_hlg else None)
            n=w*h*3//2 if pf=="yuv420p" else framebytes(pf,w,h)
            chunks = data if is_hlg else [data[j:j+n] for j in range(0,len(data),n)]
            key = "native_yuv420p_frame_sha256" if pf=="yuv420p" else "native_10bit_yuv_frame_sha256"
            assert b[key]==list(map(digest,chunks))
        k.call("load_project",path=str(saved))
        dest=folder/"frames"
        r=k.call("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=START,
                 frame_count=len(ledger),alpha_mode="straight")
        manifest=dest/"manifest.json"; assert r["manifest_sha256"]==file_sha(manifest)
        m=json.loads(manifest.read_text());assert len(m["frames"])==len(ledger)
        comparisons=[]
        for j,(item,ref) in enumerate(zip(m["frames"],ledger,strict=True)):
            p=dest/item["file"];assert file_sha(p)==item["sha256"] and item["frame"]==START+j
            comparisons.append(compare(pixels(p,3,"straight",START+j),ref,str(p)))
        if any(s[-1] for s in sources):
            for cid, s in zip(clips,sources,strict=True):
                if s[-1]: k.call("delete_clip",clip_id=cid)
            unused=folder/"unused.kimo";k.call("save_project",path=str(unused))
            assert json.loads(unused.read_text())["kimo"]["schema_version"]==30
            for aid,s in zip(ids,sources,strict=True):
                if s[-1]: k.call("set_original_vfr_conform",asset_id=aid,enabled=False)
            legacy=folder/"unbound.kimo";k.call("save_project",path=str(legacy))
            assert json.loads(legacy.read_text())["kimo"]["schema_version"]==29
    return binding_wire(saved),comparisons


def negatives(engine, sources):
    results={}
    with Kimo(str(engine)) as k:
        k.call("new_project",width=96,height=64,fps=float(RATE),render_quality="current")
        k.call("set_color_pipeline",settings=settings(3))
        for label,src,opts,reason in sources:
            aid=k.call("import_media",path=str(src))["asset_id"]
            results[label]=checked_refusal(k,"set_original_vfr_conform",reason,asset_id=aid,enabled=True,**opts)
    return results


def stock_panel(folder):
    before = pixels(folder/"scene-g0.exr",0)[...,:3]
    seq = folder/"straight"
    m=json.loads((seq/"manifest.json").read_text())
    after=pixels(seq/m["frames"][2]["file"],3,"straight",START+2)[...,:3] @ matrix(ACESCG,REC709).T
    canvas=Image.new("RGB",(640,222),(18,21,26));draw=ImageDraw.Draw(canvas)
    for i,(a,label) in enumerate(((before,"Native HLG cut | Rec.709 working"),
                                 (after,"Native HLG cut | ACEScg grade + crop"))):
        bounded=np.clip(a,0,1)
        srgb=np.where(bounded<=.0031308,12.92*bounded,1.055*bounded**(1/2.4)-.055)
        canvas.paste(Image.fromarray(np.rint(255*srgb).astype("uint8")).resize((320,180)),(i*320,0))
        draw.text((i*320+4,183),label,fill="white")
    draw.text((4,202),"CC0 speedboat derivative | display-only sRGB clipping | scene-relative, not HDR camera capture",fill="white")
    canvas.save(folder.parent/"stock-scene-hlg.png")


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("stock","out","engine","legacy-engine"):
        ap.add_argument("--"+key,type=Path,required=key in ("stock","out"))
    ap.add_argument("--fixtures-only",action="store_true")
    a=ap.parse_args()
    if not a.fixtures_only and not (a.engine and a.legacy_engine):
        ap.error("--engine and --legacy-engine required for native verification")
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    stock=a.stock.resolve();assert file_sha(stock)==STOCK_SHA
    result={"openexr_sdk":OpenEXR.__version__,"stock_sha256":STOCK_SHA,"fixtures_only":a.fixtures_only,
            "stock_provenance":"bellergy, CC0: Aerial Shot Of Sea With Speedboat (Wikimedia Commons); explicitly scene-encoded derivative of untagged 8-bit footage, no HDR capture claim",
            "source_semantics":"signed inverse BT.2100 HLG scene OETF only; no viewing OOTF, nits or photographic highlight recovery"}
    controls={}
    for pf in (P420,P422):
        path=out/f"authored-{pf}.mp4"
        controls[pf]=(path,encode(path,pf,96,64,synth(pf,96,64)))
    real=out/"stock-hlg.mp4"
    stock_raw=encode(real,P420,320,180,stock_planes(stock,320,180))
    pq=out/"pq.mp4";encode(pq,P420,96,64,synth(P420,96,64),trc="smpte2084")
    eight=out/"hlg-8bit.mp4"
    encode(eight,"yuv420p",96,64,((np.frombuffer(frame,"<u2")//4).astype("u1").tobytes()
                                  for frame in synth(P420,96,64)))
    dynamic=changing_tags(out,controls[P420][0],pq)
    legacy8=out/"legacy-v1.mp4";raw8=make_synthetic(legacy8,96,64)
    legacy10=out/"legacy-v2.mp4";raw10=make_authored(legacy10,P422)
    sdr=[(legacy8,"yuv420p",raw8,False),(legacy10,P422,raw10,False)]
    result["fixture_sha256"]={p.name:file_sha(p) for p in out.glob("*.mp4")}
    result["genuine_transfer_change"]={"initial_stream":"arib-std-b67","first_conflicting_pq_ordinal":28,"native_frames":56}
    if a.legacy_engine:
        baseline=a.legacy_engine.resolve()
        result["legacy_engine_sha256"]=file_sha(baseline)
        result["legacy_refusal"]=negatives(baseline,[("legacy_has_no_scene_hlg",controls[P420][0],{},"tagged BT.709")])
        oldwire, oldcmp=cut_project(baseline,out/"baseline-legacy-cuts",sdr)
        result["legacy_checkpoint_wire_sha256"]=digest(oldwire)
    if not a.fixtures_only:
        engine=a.engine.resolve();result["engine_sha256"]=file_sha(engine)
        assert result["engine_sha256"]!=result["legacy_engine_sha256"]
        for pf,(src,frames) in controls.items():
            result[pf]=run_hlg(engine,out/f"proof-{pf}",src,pf,96,64,frames,controls=True)
        result["stock"]=run_hlg(engine,out/"proof-stock",real,P420,320,180,stock_raw)
        stock_panel(out/"proof-stock")
        wire,cmp=cut_project(engine,out/"candidate-legacy-cuts",sdr)
        assert wire==oldwire,"legacy serialized original_vfr binding bytes changed"
        assert [v["rgba_sha256"] for v in cmp]==[v["rgba_sha256"] for v in oldcmp]
        result["legacy_bit_identity"]={"wire_bytes":len(wire),"wire_sha256":digest(wire),
            "output_f32_rgba_bytes":sum(v["rgba_bytes"] for v in cmp),"frame_sha256":[v["rgba_sha256"] for v in cmp]}
        _,result["mixed_cuts"]=cut_project(engine,out/"mixed-cuts",
            [sdr[0],(controls[P420][0],P420,controls[P420][1],True),sdr[1],
             (controls[P422][0],P422,controls[P422][1],True)])
        with Kimo(str(baseline)) as old:
            result["legacy_reader_refusal"]=checked_refusal(old,"load_project",
                "schema_version 30 is newer",path=str(out/"mixed-cuts"/"unused.kimo"))
        result["source_refusals"]=negatives(engine,[
            ("no_inference",controls[P420][0],{},"tagged BT.709"),
            ("genuine_pq",pq,{"source_color":HLG},"arib-std-b67"),
            ("hlg8",eight,{"source_color":HLG},"requires 10-bit"),
            ("sdr_tag",legacy10,{"source_color":HLG},"arib-std-b67"),
            ("dynamic_hlg_to_pq",dynamic,{"source_color":HLG},"per-picture interpretation at ordinal 28")])
    proof=out/"proof.json";proof.write_text(json.dumps(result,indent=2)+"\n")
    print(("fixture preflight" if a.fixtures_only else "candidate native proof"),"SHA256",file_sha(proof),flush=True)

if __name__=="__main__":
    main()
