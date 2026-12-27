"""Native current/legacy unflattened multicam refusal and exact flatten proof.

Run after verified_vfr_clip_stock.py. Uses two identical *fixture* takes of
its real stock-derived VFR asset to establish the actual multicam guard, not
a claim to synchronize different cameras. The saved legacy-shaped group
omits fields that were absent before generated clip identity was persisted.
"""
import argparse
import hashlib
import json
from pathlib import Path
from PIL import Image
from verified_vfr_stock import Kimo, KimoError, file_sha, raw


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","proof","out"):
        ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args();engine=a.engine.resolve();proof=a.proof.resolve();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    save=proof/"verified-trim.kimo";data=json.loads(save.read_text())
    c=data["tracks"][0]["clips"][0];aid=c["source"]["asset"];clip=c["id"]
    source=proof/"native-tagged-stock.mp4";source_sha=file_sha(source);dst=out/"legacy-unflattened-must-not-render.png"
    with Kimo(str(engine)) as k:
        k.call("load_project",path=str(save));k.call("move_clip",clip_id=clip,start=0)
        track=k.call("add_track")["track_id"]
        second=k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=0,duration=c["duration"],in_point=c["in_point"])["clip_id"]
        group=k.call("add_multicam",angles=[clip,second],audio_angle=0);gid=group["multicam_id"];track=group["track_id"]
        current=out/"native-multicam-project.kimo";k.call("save_project",path=str(current))
        data=json.loads(current.read_text());m=data["editorial"]["multicams"][gid];assert len(m["generated_ids"])==2
        generated=next(t for t in data["tracks"] if t["id"]==track)["clips"][0]["id"];assert generated in m["generated_ids"].values()
        def deny():
            try:k.call("proxy_preview_verified_vfr_clip",clip_id=generated,record_frame=5,path=str(dst))
            except KimoError as e:
                assert "unflattened multicam" in str(e) and not dst.exists()
                return str(e)
            raise AssertionError("unflattened multicam accepted")
        modern=deny()
        for key in ("grid_fps","generated_ids","generated_digest"):
            m.pop(key,None)
        legacy=out/"legacy-unflattened-multicam.kimo";legacy.write_text(json.dumps(data));k.call("load_project",path=str(legacy))
        reread=k.call("list_multicam")[gid];assert reread["track_id"]==track and not reread.get("generated_ids")
        old=deny()
        k.call("flatten_multicam",multicam_id=gid)
        panel=out/"flattened-legacy-source-monitor.png";r=k.call("proxy_preview_verified_vfr_clip",clip_id=generated,record_frame=5,path=str(panel))
        assert r["source_query_tick_num"]=="3119" and r["source_query_tick_den"]=="6" and r["source_ordinal"]==11
        expect=raw(source,11);assert Image.open(panel).convert("RGBA").tobytes()==expect
        assert r["display_rgba8_sha256"]==hashlib.sha256(expect).hexdigest()
    assert file_sha(source)==source_sha
    report={"engine_sha256":file_sha(engine),"actual_native_modern_multicam_refusal":modern,
            "actual_legacy_track_without_generated_ids_refusal":old,"flattened_exact_picture_bytes":len(expect),
            "flattened_receipt":r,"original_source_sha256":source_sha}
    (out/"multicam-guard-proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))


if __name__=="__main__":main()
