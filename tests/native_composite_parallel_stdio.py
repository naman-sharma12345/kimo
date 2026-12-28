#!/usr/bin/env python3
"""Same-binary exact native joint composite: serial vs opt-in pixel bands.

Run only in the serialized native queue. Reuse the already verified original
one-ordinal plate and reviewed full-quality scene plan; no new source download,
quality reduction or PIZ decoding by external codecs.
"""
import argparse, json, os, sys, time
from pathlib import Path
from unittest.mock import patch
# Shared explicit encoded-chunk/stamp and strict KIMOPX helpers.
from native_ray_basis_stdio import sha,read,dump,exr_parts,exact_encoded_reference,strict_pixels

def remaining(deadline, cap):
    left=deadline-time.monotonic()
    if left<=0:raise TimeoutError("entire native proof reached its wall-time ceiling")
    return min(left,cap)

def call(k,deadline,cap,tool,**args):
    return k.call(tool,timeout=remaining(deadline,cap),**args)

def failure_checks(Kimo,KimoError,exe,out,env,call_args,deadline,receipt):
    # The synchronous MCP loop cannot consume client cancellation notifications
    # during a tool call. Exercise the real guarded engine timeout instead.
    # A client-side timeout/process kill does NOT pass this check.
    def expect(k,destination,kind,expected,cap=15):
        before={p.name for p in out.glob(".kimo-conform-*")}
        assert not destination.exists()
        then=time.monotonic()
        try:
            call(k,deadline,cap,"render_native_shot_composite_return",
                 **call_args,output_dir=str(destination))
        except KimoError as e:
            assert expected(e), (kind,e.code,e.text)
            status={"error_code":e.code,"error":e.text,"seconds":time.monotonic()-then}
        else:raise AssertionError(f"{kind} unexpectedly published a return")
        assert not destination.exists(),f"{kind} published a partial return"
        assert {p.name for p in out.glob(".kimo-conform-*")}==before, f"{kind} leaked a staging directory"
        assert k.p.poll() is None, f"{kind} killed the MCP server"
        status["no_published_or_leaked_stage"]=True
        return status
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=remaining(deadline,15)) as k:
        limits=call(k,deadline,15,"set_limits",memory_bytes=8<<20)
        assert limits["memory_bytes"]["effective"]<=8<<20
        receipt["low_memory_refusal"]=expect(k,out/"impossible-memory-return",
            "impossible memory",lambda e:"memory" in e.text.lower())
        call(k,deadline,15,"set_limits",memory_bytes=None,max_samples=1)
        receipt["ray_budget_refusal"]=expect(k,out/"impossible-ray-return",
            "impossible ray",lambda e:"planned camera/light rays" in e.text)
        call(k,deadline,15,"set_limits",max_samples=None)
        call(k,deadline,15,"kimo_info")
        receipt["low_memory_refusal"]["same_server_responsive"]=True
        receipt["ray_budget_refusal"]["same_server_responsive"]=True
        dump(out/"receipt.json",receipt)
    # Fresh process, same binary + same high-quality active fixture + opt-in.
    # 15s cooperative grace in guard.rs; leave time for the typed response and
    # follow-up health call. Do not confuse driver interruption with cancellation.
    assert remaining(deadline,25)>=20,"not enough remaining time for guarded cancel check"
    cancel_env={**env,"KIMO_TIMEOUT_S":"2"}
    with patch.dict(os.environ,cancel_env),Kimo(str(exe),timeout=remaining(deadline,20)) as k:
        receipt["guarded_cancellation"]=expect(k,out/"cancelled-return",
            "guarded deadline",lambda e:e.code=="timeout" and "stopped: exceeded the 2s time limit" in e.text,
            cap=20)
        call(k,deadline,5,"kimo_info")
        receipt["guarded_cancellation"]["same_server_responsive"]=True
        receipt["guarded_cancellation"]["engine_deadline_seconds"]=2
        receipt["guarded_cancellation"]["scope"]="Actual native public guarded call cancellation; the focused worker-token test separately establishes all bands join."
        dump(out/"receipt.json",receipt)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path);p.add_argument("--binary-sha",required=True)
    p.add_argument("--repo",type=Path,required=True)
    p.add_argument("--plate",type=Path,required=True)
    p.add_argument("--plan",type=Path,required=True)
    p.add_argument("--original-stage",type=Path,required=True)
    p.add_argument("--expected-stage-sha",required=True)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--workers",type=int,default=4)
    p.add_argument("--mem-mb",type=int,default=2048)
    p.add_argument("--timeout",type=int,default=100,help="normal engine per-tool deadline in seconds")
    p.add_argument("--wall-seconds",type=int,default=180,help="entire proof RPC deadline, including local input validation")
    p.add_argument("--skip-failure-checks",action="store_true",help="run exact A/B only; focused Rust tests still required for fallback/cancellation")
    a=p.parse_args();assert 2<=a.workers<=16 and 5<=a.timeout<=140 and 30<=a.wall_seconds<=300
    deadline=time.monotonic()+a.wall_seconds
    exe=a.binary.resolve();assert sha(exe)==a.binary_sha
    sys.path.insert(0,str(a.repo.resolve()/"examples"))
    from mcp_client import Kimo,KimoError
    plate=a.plate.resolve();plan=a.plan.resolve();stage=a.original_stage.resolve()
    manifest=read(plate/"plate-map.json");q=read(plan/"scene-plan.json")
    pd=sha(plate/"plate-map.json");qd=sha(plan/"scene-plan.json")
    assert q["plate_manifest_sha256"]==pd
    assert q["plate_movie_sha256"]==manifest["output_sha256"]==sha(plate/"plate.mov")
    assert len(manifest["plate_frames"])==len(manifest["record_frame_map"])==len(q["frames"])==1
    row=manifest["plate_frames"][0];assert row["source_ordinal"]==q["frames"][0]["source_ordinal"]==0
    assert row["decoded_sha256"]==q["frames"][0]["decoded_sha256"]
    assert q["schema"]=="kimo.native-shot-composite-plan.2"
    assert q["options"]["pixel_grid"]==2 and q["options"]["suns"][0]["samples"]==8
    assert q["options"]["suns"][0]["angular_radius_deg"]==2.2
    assert sha(stage)==a.expected_stage_sha
    for t in q["texture_bundle"]:
        v=plan/t["file"];assert v.stat().st_size==t["bytes"] and sha(v)==t["sha256"]
    reference=exr_parts(stage)
    w,h=512,288;out=a.out.resolve();out.mkdir(parents=True)
    receipt={"binary_sha256":a.binary_sha,"plate_manifest_sha256":pd,"plan_sha256":qd,
        "source_ordinal":0,"source_decoded_sha256":row["decoded_sha256"],"width":w,"height":h,
        "pixel_grid":2,"sun_samples":8,"sun_radius_deg":2.2,"mem_mb":a.mem_mb,
        "driver_wall_seconds":a.wall_seconds,"normal_engine_timeout_seconds":a.timeout}
    call_args={"plate_directory":str(plate),"plate_manifest_sha256":pd,
        "plan_directory":str(plan),"plan_manifest_sha256":qd,"max_output_mib":96}
    results=[];working=[]
    for role,workers,flag in (("serial",1,"0"),("parallel",a.workers,"1")):
        env={"KIMO_THREADS":str(workers),"KIMO_NATIVE_RAY_PARALLEL":flag,"KIMO_MEM_MB":str(a.mem_mb),
             "KIMO_INLINE_IMAGES":"0","KIMO_OBSERVE":"off","KIMO_SPECTATOR":"off","KIMO_AUTO_PROXY":"off",
             "KIMO_TIMEOUT_S":str(a.timeout)}
        dest=out/(role+"-return");record=out/(role+"-record")
        with patch.dict(os.environ,env),Kimo(str(exe),timeout=remaining(deadline,15)) as k:
            info=call(k,deadline,15,"kimo_info")
            then=time.monotonic()
            result=call(k,deadline,a.timeout+16,"render_native_shot_composite_return",
                **call_args,output_dir=str(dest))
            elapsed=time.monotonic()-then
            mf=read(dest/"return-manifest.json");assert len(mf["frames"])==1
            assert sha(dest/"return-manifest.json")==result["return_manifest_sha256"]
            path=dest/f"frame-{row['plate_frame']:06}.exr";assert sha(path)==mf["frames"][0]["sha256"]
            encoded=exact_encoded_reference(path,reference,row["plate_frame"])
            native=read(dest/"native-composite-receipt.json")
            stat=native["frames"][0]["stats"];assert stat["beauty"]["primary_rays"]==w*h*4
            meta=stat.get("parallel_execution")
            if role=="serial":assert meta is None,"default/explicit disabled path must not change result fields"
            else:
                assert meta and meta["waves"]>0 and meta["max_workers"]>=2 and meta["parallel_pixels"]>0,meta
                assert meta["max_workers"]<=workers and meta["parallel_pixels"]+meta["serial_pixels"]==w*h
                assert meta["max_wave_admitted_work"]<=200000000
                assert meta["max_stack_and_overhead_bytes"]>0
                assert meta["max_estimated_loader_queue_margin_bytes"]==w*h*16
            then=time.monotonic()
            call(k,deadline,a.timeout+16,"ingest_native_shot_return",plate_directory=str(plate),
                plate_manifest_sha256=pd,return_directory=str(dest),
                return_manifest_sha256=result["return_manifest_sha256"],output_dir=str(record),
                max_output_mib=128)
            ingest_seconds=time.monotonic()-then
        raw,pixel=strict_pixels(record,w,h)
        working.append(raw)
        clean={k:v for k,v in stat.items() if k!="parallel_execution"};results.append(clean)
        receipt[role]={"server":info,"requested_threads":workers,"opt_in":flag=="1","native_seconds":elapsed,
            "ingest_seconds":ingest_seconds,"strict_pixels":pixel,"encoded_original_stage":encoded,
            "stats":clean,"actual_band_execution":meta}
        dump(out/"receipt.json",receipt)
    assert working[0]==working[1],"actual native working F32 bits differ"
    assert results[0]==results[1],"actual visibility/work/sample counters differ"
    receipt["exact_working_rgba32f_samples"]=w*h*4
    receipt["same_actual_ray_visibility_and_work_counters"]=True
    receipt["same_full_quality_encoded_reference"]=True
    receipt["timing_scope"]="One same-binary one-ordinal native command each, including material/geometry preparation, source decode and EXR write/readback. Not isolated kernel or movie-length timing."
    dump(out/"receipt.json",receipt)
    if not a.skip_failure_checks:
        failure_checks(Kimo,KimoError,exe,out,env,call_args,deadline,receipt)
    else:receipt["public_failure_checks"]="not run; use focused Rust cancellation and low-budget tests"
    receipt["driver_elapsed_seconds"]=a.wall_seconds-remaining(deadline,a.wall_seconds)
    dump(out/"receipt.json",receipt);print(json.dumps(receipt,indent=2))

if __name__=="__main__":main()
