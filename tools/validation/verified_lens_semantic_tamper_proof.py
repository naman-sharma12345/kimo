#!/usr/bin/env python3
"""Independent SDK-reencoded reserved-blue tamper refusal of native verified pair.

Verify an exact relocation, then reencode one map unchanged using OpenEXR,
recompute both file and manifest SHA256, and require successful admission.
Change just one reserved B sample with the same SDK, rehash both digests,
and require the semantic raw-map check, not the digest/header gate, to refuse.
The reviewed original remains untouched. Use a new output directory.
"""
import argparse,json,shutil,sys,os
from pathlib import Path
import numpy as np
import OpenEXR
from verified_lens_stock_proof import read_rgba,sha


def run(binary,pair,out):
    files=("manifest.json","undistort.exr","redistort.exr")
    original={n:sha(pair/n) for n in files}
    assert out.resolve()!=pair.resolve()
    out.mkdir(parents=True,exist_ok=False)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    exact=out/"exact-relocation";baseline=out/"sdk-reencode-unchanged";altered=out/"sdk-reencode-blue-changed"
    src=pair/"redistort.exr";expected=read_rgba(src,True)
    # Choose one actual valid pixel in the center, and change only reserved B.
    y,x=expected.shape[0]//2,expected.shape[1]//2
    assert expected[y,x,3]==1 and expected[y,x,2].view(np.uint32)==0
    def repack(dest,change):
        shutil.copytree(pair,dest)
        target=dest/"redistort.exr";stage=dest/"sdk-reencoded.exr"
        with OpenEXR.File(str(src),separate_channels=True) as f:
            if change:f.channels()["B"].pixels[y,x]=np.float32(.25)
            f.write(str(stage))
        stage.replace(target)
        raw=read_rgba(target)
        requested=expected.copy()
        if change:requested[y,x,2]=np.float32(.25)
        assert np.array_equal(raw.view(np.uint32),requested.view(np.uint32))
        manifest=json.loads((dest/"manifest.json").read_text())
        manifest["redistort"]["bytes"]=target.stat().st_size
        manifest["redistort"]["sha256"]=sha(target)
        (dest/"manifest.json").write_text(json.dumps(manifest,indent=2)+"\n")
        return sha(dest/"manifest.json")
    shutil.copytree(pair,exact)
    good_hash=repack(baseline,False);bad_hash=repack(altered,True)
    assert good_hash!=bad_hash and sha(baseline/"redistort.exr")!=sha(altered/"redistort.exr")
    with Kimo(exe=str(binary),timeout=180) as k:
        def verify(directory,digest):
            return k.call("verify_lens_stmap_pair",directory=str(directory),expect_manifest_sha256=digest)
        copied=verify(exact,original["manifest.json"]);assert copied["exact_raw_st_words"]
        unchanged=verify(baseline,good_hash);assert unchanged["exact_raw_st_words"]
        try:verify(altered,bad_hash)
        except KimoError as e:
            refusal=str(e)
            assert f"raw ST/blue/validity word mismatch at ({x},{y})" in refusal,refusal
        else:raise AssertionError("rehashed reserved-B semantic tamper unexpectedly verified")
        assert verify(exact,original["manifest.json"])["exact_raw_st_words"]
    assert original=={n:sha(pair/n) for n in files}
    proof={"binary_sha256":sha(binary),"sdk_version":OpenEXR.__version__,"original_sha256":original,
           "exact_relocation_accepted":True,"unchanged_sdk_reencode_accepted":True,"rehashed_tamper_refused":refusal,
           "tampered_sample":{"x":x,"y":y,"channel":"B","before":0.,"after":.25},
           "all_other_float_words_identical":True,"reverified_exact_copy_after_refusal":True,
           "unchanged_original":True,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof,indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("pair",type=Path);a.add_argument("out",type=Path);p=a.parse_args()
    run(p.binary.resolve(),p.pair.resolve(),p.out.resolve())
