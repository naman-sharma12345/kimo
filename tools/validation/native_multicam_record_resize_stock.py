#!/usr/bin/env python3
"""Native multicam record resize: compare all 14 frames to ordinary flat edits and audio
to independently generated mono PCM24 BWF samples filtered by a f64 Kaiser-sinc oracle.
Inputs: licensed CC0 silent originals (checked identifiers); not a real synchronized shoot.
Usage: python native_multicam_record_resize_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
"""
import argparse
import hashlib
import json
import os
import subprocess
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw

from native_multicam_recorder_slip_stock import (
    AVAIL, END, FPS, H, INITIAL, W, Kimo, bwf, checked_original, direct, hashfile, image,
    new, nt_reel, oracle, prep_video, protect, refuse, samp, snap, sound, t,
)

TRIM = [(1, 8, 9), (2, 9, 12)]
EXTENDED = [(0, 0, 5), (1, 5, 9), (2, 9, 14)]
A, B = 4701, 9403


def segments(rows):
    return [dict(angle=i, record_in_frame=a, record_out_frame=b) for i, a, b in rows]


def pictures(c, out, label, reference=None, keep=(), *, end_frame=END):
    hashes = []
    for i in range(end_frame):
        path = out / f"{label}-{i:02d}.exr"
        c("render_float_exr", time=t(i), path=str(path))
        data = image(path).tobytes()
        if reference:
            target = image(out / f"{reference}-{i:02d}.exr").tobytes()
            assert data == target, (label, i, "mismatch against ordinary original-only flat edit")
        hashes.append(hashlib.sha256(data).hexdigest())
        if reference and i not in keep:
            path.unlink()
    return hashes


def panel(out, proof):
    # Actual native scene-linear readback; transfer is display-only. This
    # explains a record extent edit, not an effect or novel camera content.
    sheet = Image.new("RGB", (1032, 725), "#111b28")
    d = ImageDraw.Draw(sheet)
    d.text((22, 14), "KIMO  /  A multicamera trim that keeps the originals", fill="white", font_size=29)
    d.text((22, 58), "CC0 stock picture  |  three controlled takes, 29.97 fps  |  48 / 96 kHz PCM24 BWF", fill="#b0d3de", font_size=17)
    def box(label, index, x, y, title):
        linear = np.clip(image(out / f"{label}-{index:02d}.exr")[:, :, :3], 0, 1)
        srgb = np.where(linear < .0031308, 12.92*linear, 1.055*linear**(1/2.4)-.055)
        tile = Image.fromarray(np.uint8(np.round(srgb*255)))
        sheet.paste(tile, (x, y));d.text((x, y+H+7), title, font_size=15, fill="white")
    for label, x, title in [("assembled",22,"Before trim"),("trimmed",356,"Trimmed"),("restored",690,"Restored")]:
        box(label, 3, x, 104, title+"  |  frame 3")
        box(label, 8, x, 344, title+"  |  frame 8")
    d.text((22, 572), "Top: the wide camera drops out of the reel, not out of the source inventory.", fill="white", font_size=19)
    d.text((22, 608), "Bottom: the other camera is still live at frame 8, with identical RGBA in all three states.", fill="#b0d3de", font_size=17)
    d.text((22, 649), f"{proof['exact_complete_f32_frames']} complete frames verified  |  {proof['exact_pcm16_codes']:,} exact PCM16 codes",
           fill="#77e5c6", font_size=21)
    d.text((22, 689), "Independent flat edits and original native recorder words. No automatic sync assumed.", fill="#b0d3de", font_size=15)
    sheet.save(out / "native-multicam-record-resize-stock.png")


def preview(out):
    """Silent display-only inspection reel: 4 fps so each actual frame is legible."""
    width, height = 1032, 374
    path = out / "native-multicam-record-resize-preview.mp4"
    cmd = ["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
           "-s", f"{width}x{height}", "-r", "4", "-i", "pipe:0", "-an", "-c:v", "libx264",
           "-threads:v", "1", "-crf", "17", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(path)]
    raw = bytearray()
    for frame in range(END):
        canvas = Image.new("RGB", (width, height), "#111b28")
        draw = ImageDraw.Draw(canvas)
        draw.text((17, 10), "KIMO   /   Multicamera trim and restore", font_size=25, fill="white")
        draw.text((17, 47), f"Record frame {frame:02d}  |  29.97 fps source, slowed to 4 fps for inspection", font_size=15, fill="#b5d4df")
        for col, (label, title, cuts) in enumerate([("assembled", "Original [1,13)", INITIAL),
                                                  ("trimmed", "Trim [8,12)", TRIM),
                                                  ("restored", "Restored [1,13)", INITIAL)]):
            x = 18 + 337 * col
            a = np.clip(image(out / f"{label}-{frame:02d}.exr")[:, :, :3], 0, 1)
            rgb = np.where(a <= .0031308, a*12.92, 1.055*a**(1/2.4)-.055)
            canvas.paste(Image.fromarray(np.uint8(np.round(rgb*255))), (x, 86))
            draw.text((x, 276), title, font_size=17, fill="white")
            for i, lo, hi in cuts:
                draw.rectangle((x+lo*22, 312, x+hi*22-1, 330), fill=["#2d7778","#b76943","#5e689d"][i])
            draw.line((x+frame*22+11, 306, x+frame*22+11, 337), fill="white", width=2)
        draw.text((17, 348), "Actual native FLOAT32 EXR frames; display-only sRGB. No audio. CC0 stock footage.", font_size=14, fill="#b5d4df")
        raw.extend(canvas.tobytes())
    subprocess.run(cmd, input=raw, check=True)
    info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-count_frames",
           "-show_entries", "stream=codec_type,nb_read_frames,width,height:format=duration", "-of", "json", str(path)]))
    assert len(info["streams"])==1 and info["streams"][0]["codec_type"]=="video"
    stream=info["streams"][0]
    assert (stream["width"],stream["height"],int(stream["nb_read_frames"]))==(width,height,END)
    assert abs(float(info["format"]["duration"])-END/4)<.001
    return {"filename":path.name,"sha256":hashfile(path),"duration_seconds":END/4,"source_frames":END,"audio":False}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ["binary","stock","output"]:
        parser.add_argument(key,type=Path)
    parser.add_argument("--preview",action="store_true",help="encode a silent slowed review reel from the actual native EXRs")
    args=parser.parse_args()
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(args.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(args.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,offset) in enumerate([(orig[0],20),(orig[1],60),(orig[0],120)]):
        tmp=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov"
        prep_video(src,tmp,offset);nt_reel(tmp,nt);reels.append(nt)
    wavs=[out/"boom48.wav",out/"radio96.wav"]
    raw=[bwf(wavs[0],48000,7,"BOOM"),bwf(wavs[1],96000,19,"RADIO")]
    sources={str(p):hashfile(p) for p in [*orig,*reels,*wavs]}
    def expected(lo,hi):
        d=samp(lo)-samp(1)
        return oracle(*raw,A+d,B+2*d,lo,hi)[0]
    exe=str(args.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off")
    os.environ.setdefault("KIMO_MEM_MB","512")
    states={}; audio={}
    def compare(c,label,base,lo,hi,keep=()):
        if args.preview and label in ("assembled","trimmed","restored"):
            keep=range(END)
        states[label]=pictures(c,out,label,base,keep)
        audio[label]=sound(c,out,label,expected(lo,hi))
    def resize(c,g,lo,hi,head=(),tail=(),apply=True):
        req=dict(multicam_id=g,record_in_frame=lo,record_out_frame=hi,head_segments=segments(head),tail_segments=segments(tail))
        p=c("plan_multicam_record_resize",**req)
        if not apply:return req,p
        return c("apply_multicam_record_resize",**req,expected_plan_sha256=p["plan_sha256"])
    for label,edits in [("flat-base",INITIAL),("flat-trim",TRIM),("flat-extended",EXTENDED)]:
        with Kimo(exe=exe,timeout=240) as k:
            direct(k.call,reels,edits);pictures(k.call,out,label)
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;new(c);exterior=protect(c)
        ids=[c("import_media",path=str(p))["asset_id"] for p in [*reels,*wavs]]
        c("pin_original_media",asset_ids=ids)
        req=dict(record_in_frame=1,record_out_frame=13,cameras=[
                    dict(role=r,asset_id=ids[i],record_in_frame=lo,record_out_frame=hi,source_in_frame=src)
                    for i,(r,(lo,hi,src)) in enumerate(zip(["wide","side","reverse"],AVAIL))],
                 sound=[dict(role=r,asset_id=ids[3+i],source_in_sample=first,source_clock="native_wave",source_rate_hz=rate)
                    for i,(r,first,rate) in enumerate([("boom",A,48000),("radio",B,96000)])],
                 picture_segments=segments(INITIAL))
        p=c("plan_native_multicam_assembly",**req)
        base=c("apply_native_multicam_assembly",**req,expected_plan_sha256=p["plan_sha256"]);g=base["multicam_id"];tr=base["track_id"]
        before=snap(c,out,"assembled");assert before["kimo"]["schema_version"]==26
        compare(c,"assembled","flat-base",1,13,(3,8))
        req,p=resize(c,g,8,12,apply=False)
        refuse(c,"apply_multicam_record_resize","stale",**(req|{"record_out_frame":11}),expected_plan_sha256=p["plan_sha256"])
        c("set_track",track_id=tr,locked=True);refuse(c,"plan_multicam_record_resize","locked",**req)
        c("set_track",track_id=tr,locked=False)
        result=resize(c,g,8,12)
        assert [q["overlaps_new_group"] for q in result["camera_availability"]]==[False,True,True]
        originals=before["editorial"]["multicams"][g]["angles"]
        after=snap(c,out,"trimmed");assert after["kimo"]["schema_version"]==27
        trim_recipe=after["editorial"]["multicams"][g];assert trim_recipe["retained_camera_availability"]
        assert trim_recipe["angles"][:3]==originals[:3]
        assert [q["clip_id"] for q in result["picture_segments"]]==[q["clip_id"] for q in base["picture_segments"][1:]]
        for i,q in enumerate(result["fixed_audio_clips"]):
            assert q["clip_id"]==base["fixed_audio_clips"][i]["clip_id"]
            assert q["source_in_sample"]==[A,B][i]+(i+1)*(samp(8)-samp(1))
            assert trim_recipe["angles"][3+i]["audio"]["native_pcm_clock"]==originals[3+i]["audio"]["native_pcm_clock"]
        compare(c,"trimmed","flat-trim",8,12,(3,8))
        c("undo");compare(c,"undo","flat-base",1,13)
        c("redo");compare(c,"redo","flat-trim",8,12)
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;c("load_project",path=str(out/"trimmed.kimo"));compare(c,"reopened","flat-trim",8,12)
        req,p=resize(c,g,1,13,[(0,1,5),(1,5,8)],[(2,12,13)],apply=False)
        refuse(c,"plan_multicam_record_resize","picture angle handles",**(req|{"head_segments":segments([(0,1,8)])}))
        # Even this entirely inactive camera remains content-bound.
        path=reels[0];stat=path.stat();orig_file=path.read_bytes()
        try:
            path.write_bytes(orig_file[:-1]+bytes([orig_file[-1]^1]))
            os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns))
            refuse(c,"apply_multicam_record_resize","identity",**req,expected_plan_sha256=p["plan_sha256"])
        finally:
            path.write_bytes(orig_file);os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns))
        c("apply_multicam_record_resize",**req,expected_plan_sha256=p["plan_sha256"])
        compare(c,"restored","flat-base",1,13,(3,8))
        result=resize(c,g,0,14,[(0,0,1)],[(2,13,14)])
        assert result["fixed_audio_clips"][1]["source_in_sample"]==B-2*samp(1)
        assert result["record_out_sample"]==samp(14)!=samp(13)+samp(1)
        final=snap(c,out,"extended");assert final["kimo"]["schema_version"]==27
        assert final["tracks"][0]==before["tracks"][0] and final["tracks"][0]["id"]==exterior
        compare(c,"extended","flat-extended",0,14)
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;c("load_project",path=str(out/"assembled.kimo"))
        p=c("project_merge",base="file:"+str(out/"assembled.kimo"),theirs="file:"+str(out/"trimmed.kimo"),
            merge_profile="verified_editorial",on_conflict="fail",dry_run=True)
        assert not p["admissible"] and "fixed audio recipe" in p["blocker"]
        c("load_project",path=str(out/"extended.kimo"));compare(c,"extended-reopen","flat-extended",0,14)
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    assert states["assembled"][8:12]==states["trimmed"][8:12]
    for label,lo,hi in [("trimmed",8,12),("restored",1,13),("extended",1,13)]:
        a=np.fromfile(out/"assembled-mix.f32",dtype="<f4").reshape(2,-1)
        b=np.fromfile(out/f"{label}-mix.f32",dtype="<f4").reshape(2,-1)
        assert a[:,samp(lo):samp(hi)].tobytes()==b[:,samp(lo):samp(hi)].tobytes()
    proof=dict(passed=True,engine_sha256=hashfile(Path(exe)),fps=FPS,originals_unchanged=True,
               source_hashes=sources,exact_complete_f32_frames=END*len(states),compared_picture_bytes=END*len(states)*H*W*16,
               exact_pcm16_codes=sum(v["pcm16_codes"] for v in audio.values()),float32_max_abs=max(v["float32_max_abs"] for v in audio.values()),
               float32_bit_mismatches=sum(v["float32_bit_mismatches"] for v in audio.values()),
               independent_sound_per_state=audio,complete_f32_rgba_hashes=states,
               trimmed_range=[8,12],records_at_48k=[samp(8),samp(12)],extended_range=[0,14],
               restored_pcm_and_retained_picture_bit_identical=True,odd_96k_phase_preserved=True,
               source_and_lock_and_stale_refusals=True,unrelated_track_unchanged=True,merge_across_record_extent_refused=True,
               source_credit="Mount Hood (Pastelitodepapa) and speedboat (bellergy), CC0; fixture sound is monotonic-index-derived technical PCM, not music.")
    if args.preview:proof["inspection_preview"]=preview(out)
    panel(out,proof);(out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("complete_f32_rgba_hashes","independent_sound_per_state")}))


if __name__=="__main__":
    main()
