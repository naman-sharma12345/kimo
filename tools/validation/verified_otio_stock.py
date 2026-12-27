"""Independent real-stock picture-turnover proof, using the native Kimo MCP and ASWF OTIO.

Usage: PYTHONPATH=/path/to/optional/otio-sdk python tools/validation/verified_otio_stock.py \
           --engine /path/to/kimo-mcp --stock Mt_Hood_Aerial_View.webm --out /new/output/dir
No network fetch, no music. This checks editorial conform, not a studio-wide benchmark.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

import opentimelineio as otio
from PIL import Image, ImageDraw
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo, KimoError

WIDTH, HEIGHT = 320, 180
LOCATOR = "studio:/plates/mt-hood-original.webm"
# (first record frame, exclusive end, source-in frame)
CUTS = [(2,12,29),(13,20,73)]
SAMPLE_FRAMES = list(range(20))

def digest(path):
    h=hashlib.sha256()
    with path.open("rb") as f:
        while piece:=f.read(1<<20): h.update(piece)
    return h.hexdigest()

def setup(k,path,sha):
    k.call("project_set",fps=24,width=WIDTH,height=HEIGHT)
    aid=k.call("import_media",path=str(path))["asset_id"]
    k.call("pin_original_media",asset_ids=[aid])
    return aid,{LOCATOR:{"asset_id":aid,"sha256":sha}}

def pictures(k,prefix,out):
    images={};files={}
    # Use the actual RGBA64 engine path. Reading a preview PNG and merely
    # expanding its 8-bit values into a 16-bit container is not a 16-bit proof.
    k.call("export_alpha",format="png16",path=str(out/f"{prefix}-%03d.png"))
    frames=sorted(out.glob(f"{prefix}-*.png"))
    assert len(frames)==len(SAMPLE_FRAMES)
    for n,p in enumerate(frames):
        with p.open("rb") as f: header=f.read(26)
        assert header[:8]==b"\x89PNG\r\n\x1a\n" and header[24:26]==bytes([16,6]), "not actual 16-bit RGBA PNG"
        rgba=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(p),
                       "-threads","1","-frames:v","1","-pix_fmt","rgba64le","-f","rawvideo","-"])
        assert len(rgba)==WIDTH*HEIGHT*8
        images[n]=hashlib.sha256(rgba).hexdigest()
        files[n]=p
    return images,files

def sdk_reference():
    # Genuine standard foreign OTIO document, no Kimo private metadata.
    R,T=otio.opentime.RationalTime,otio.opentime.TimeRange
    t=otio.schema.Timeline(name="Studio validation",global_start_time=R(0,24))
    tr=otio.schema.Track(name="Review picture",kind="Video");t.tracks.append(tr)
    pos=0
    for start,end,source in CUTS:
        if pos<start:
            tr.append(otio.schema.Gap(source_range=T(R(0,24),R(start-pos,24))))
        tr.append(otio.schema.Clip(name="Artist's shot label",source_range=T(R(source,25),R(end-start,24)),
            media_reference=otio.schema.ExternalReference(target_url=LOCATOR,
                    available_range=T(R(0,25),R(173,25)))))
        pos=end
    return t

def verify_sdk(t):
    tr=t.tracks[0];cuts=[]
    for c in tr:
        if isinstance(c,otio.schema.Clip):
            r=tr.range_of_child(c);src=c.source_range
            cuts.append((round(r.start_time.to_seconds()*24),round(r.end_time_exclusive().to_seconds()*24),
                         round(src.start_time.to_seconds()*25)))
            assert c.media_reference.target_url==LOCATOR
    assert cuts==CUTS,cuts

def failure(k,**args):
    try: k.call("import_verified_otio",**args)
    except KimoError as e: return str(e)
    raise AssertionError("unsupported OTIO was silently accepted")

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    ap.add_argument("--negative-vfr",type=Path,help="Optional reviewed CC0 speedboat original; nominal 25 fps but native timestamp gaps")
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    stock=a.stock.resolve();assert hashlib.sha1(stock.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381","not the reviewed CC0 Mt Hood original"
    sha=digest(stock);engine=str(a.engine.resolve())
    binary_sha=digest(Path(engine))
    with Kimo(engine) as k:
        server=k.server_info
        aid,binding=setup(k,stock,sha);tid=k.call("add_track",name="Online Picture")["track_id"]
        for start,end,source in CUTS:
            k.call("add_clip",source_type="media",asset_id=aid,track_id=tid,start=start/24,
                   duration=(end-start)/24,in_point=source/25)
        baked=k.call("export_verified_otio",track_id=tid,bindings=binding)["content"]
        (out/"kimo-export.otio").write_text(baked,encoding="utf-8")
        verify_sdk(otio.adapters.read_from_string(baked,"otio_json"))
        reference,refs=pictures(k,"direct",out)
    foreign=sdk_reference();verify_sdk(foreign)
    document=otio.adapters.write_to_string(foreign,"otio_json")
    (out/"foreign-sdk.otio").write_text(document,encoding="utf-8")
    moved=out/"relocated original.webm";shutil.copyfile(stock,moved)
    with Kimo(engine) as k:
        aid,binding=setup(k,moved,sha)
        plan=k.call("import_verified_otio",content=document,bindings=binding,dry_run=True)
        assert [(e["record_in_frame"],e["record_out_exclusive_frame"],e["source_in_frame"]) for e in plan["edit_map"]]==CUTS
        res=k.call("import_verified_otio",content=document,bindings=binding);assert res["edit_map"]==plan["edit_map"]
        assert all(e["otio_label"]=="Artist's shot label" for e in res["edit_map"])
        before=k.call("get_project");bad=json.loads(document)
        bad["tracks"]["children"][0]["children"][1]["enabled"]=False
        refusal=failure(k,content=json.dumps(bad),bindings=binding)
        assert k.call("get_project")==before
        k.call("save_project",path=str(out/"relocated-cut.kimo"))
        actual,files=pictures(k,"conformed",out)
        assert actual==reference
    vfr_refusal=None
    if a.negative_vfr:
        vfr=a.negative_vfr.resolve()
        assert hashlib.sha1(vfr.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
        with Kimo(engine) as k:
            _,review=setup(k,vfr,digest(vfr))
            state=k.call("get_project")
            vfr_refusal=failure(k,content=document,bindings=review)
            assert "native picture" in vfr_refusal and "constant frame lattice" in vfr_refusal,vfr_refusal
            assert state==k.call("get_project")
    assert digest(stock)==sha==digest(moved)
    assert len(set(reference.values()))>=6,"fixed-frame or duplicate-picture false success"
    # Display-only sheet; reference/data comparison above used every RGBA16 code.
    canvas=Image.new("RGB",(WIDTH*4,2*(HEIGHT+30)),(21,24,28));d=ImageDraw.Draw(canvas)
    for col,n in enumerate([2,8,13,19]):
        for j,(word,paths) in enumerate([("direct",refs),("conformed",files)]):
            x,y=col*WIDTH,j*(HEIGHT+30);canvas.paste(Image.open(paths[n]).convert("RGB"),(x,y))
            d.text((x+5,y+HEIGHT+6),f"{word} | record frame {n}",fill=(231,235,241))
    canvas.save(out/"stock-otio-conform.png")
    report={"stock":"Mt Hood Aerial View / Pastelitodepapa / CC0","source_sha256":sha,
            "tested_engine_sha256":binary_sha,"server_info":server,
            "source_frames":173,"source_fps":"25/1","record_fps":"24/1",
            "reference_cuts":CUTS,"sdk_version":otio.__version__,"samples":SAMPLE_FRAMES,
            "rgba16_frame_sha256":actual,"complete_rgba64_bytes_compared":len(actual)*WIDTH*HEIGHT*8,
            "rejection":refusal,"real_speedboat_vfr_refusal":vfr_refusal,"labels_preserved_in_map":True,"reviewed_native_edit_map":res["edit_map"],
            "contract":"single silent picture track; mixed-rate exact geometry, byte-identical relocation, output equivalence on every native record frame; not Adobe parity"}
    (out/"proof.json").write_text(json.dumps(report,indent=2),encoding="utf-8")
    print(json.dumps(report,indent=2))

if __name__=="__main__": main()
