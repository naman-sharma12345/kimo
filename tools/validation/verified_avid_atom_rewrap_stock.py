"""Actual foreign BBC OP1a -> three genuine Avid editorial OP-Atom files.
Real CC0 stock, technical PCM24, independent physical package graph and complete
coded/decoded oracle. No proprietary NLE certification or second picture encode.
"""
import argparse,json,os,struct,subprocess,threading,time
from pathlib import Path
import xml.etree.ElementTree as ET
from PIL import Image,ImageDraw
from verified_foreign_op1a_stock import (
    make,malformed,refuse,ff,mutate,N,TC,TC_FRAMES,PKEY,LKEY,RKEY,
    W,H,FEED,VC3,APF,PROFILE,ROLE,NS,digest,tools,klvs,Kimo,file_sha,
)
OP="060e2b34040101020d01020110030000"
HEADER="060e2b34020501010d01020101020400"
BODY="060e2b34020501010d01020101030400"
FOOTER="060e2b34020501010d01020101040400"
PRIMER="060e2b34020501010d01020101050100"
INDEX="060e2b34025301010d01020101100100"
RIP="060e2b34020501010d01020101110100"
ROOT="8053080036210804b3b398a51c9011d4"
DIRECTORY="9613b38a87348746f10296f056e04d2a"
ATOM_P="060e2b34010201010e04030115010601"
ATOM_A="060e2b34010201010d01030116010201"

def be(v):return int.from_bytes(v,"big")
def records(path):
    b=path.read_bytes();p=0
    while p<len(b):
        off=p;k=b[p:p+16].hex();p+=16
        assert b[p]==0x88;n=be(b[p+1:p+9]);p+=9
        assert p+n<=len(b)
        yield off,k,p,b[p:p+n]
        p+=n
    assert p==len(b)
def local(v):
    p=0;out={}
    while p<len(v):
        tag,n=struct.unpack_from(">HH",v,p);p+=4
        assert p+n<=len(v) and tag not in out
        out[tag]=v[p:p+n];p+=n
    assert p==len(v);return out
def refs(v):
    n,m=struct.unpack_from(">II",v);assert m==16 and len(v)==8+16*n
    out=[v[i:i+16] for i in range(8,len(v),16)];assert len(set(out))==n
    return out
def uid(s):return s.removeprefix("urn:smpte:umid:").replace(".","").lower()
def one(rows,key):
    q=[r for r in rows if r[1]==key];assert len(q)==1,(key,len(q));return q[0]

def independent_physical(path,role,expected):
    rows=list(records(path));h,b,f=[one(rows,x) for x in (HEADER,BODY,FOOTER)]
    assert h[0]==0 and b[0]==262176
    for i,row in enumerate((h,b,f)):
        _,_,_,v=row;major,minor,kag,this,prev,footer,hbc,ibc,isid,bo,bsid=struct.unpack_from(">HHIQQQQQIQI",v)
        assert (major,minor,this,prev,footer)==(1,2,row[0],(b[0] if i==2 else 0),f[0])
        assert v[64:80].hex()==OP and (hbc,ibc,isid,bo,bsid)==[(261920,0,0,0,0),(0,0,0,0,1),(0,313,2,0,0)][i]
        assert kag==[256,131072 if role==0 else 4096,256][i]
    prim=one(rows,PRIMER);assert digest(prim[3])=="16b1a6963e5955bc51e2dad881f17e4275872a628cf123c26eac30f8836ecbe6"
    table={}
    for off,key,vo,v in rows:
        if off>=b[0]:break
        if key==ROOT or key.startswith("060e2b34025301010d010101"):
            d=local(v);assert d[0x3c0a] not in table;table[d[0x3c0a]]=(off,key,d)
    directory=one(rows,DIRECTORY);v=directory[3];assert be(v[:8])==len(table)==561 and v[8]==25
    assert {v[i:i+16]:be(v[i+16:i+24]) for i in range(9,len(v),25)}=={k:row[0] for k,row in table.items()}
    root=local(one(rows,ROOT)[3]);assert be(root[0x0003][-8:])==directory[0]
    pref=table[root[0x0002]][2];content=table[pref[0x3b03]][2]
    mpid,fpid=refs(content[0x1901]);mp,fp=table[mpid][2],table[fpid][2]
    assert pref[0xffdd]==mp[0x4401] and pref[0xffe0]==fp[0x4401]
    material=mp[0x4401].hex();actual_file=fp[0x4401].hex();source_refs=[]
    expected_n=[N,N*APF,N*APF,N]
    for i,tid in enumerate(refs(mp[0x4403])):
        tr=table[tid][2];seq=table[tr[0x4803]][2];component=table[refs(seq[0x1001])[0]][2]
        assert be(tr[0x4801])==i+1 and be(tr[0x4b02])==0
        assert be(seq[0x0202])==be(component[0x0202])==expected_n[i]
        if i<3:
            assert be(component[0x1201])==0 and be(component[0x1102])==1
            source_refs.append(component[0x1101].hex())
        else:assert (be(component[0x1501]),be(component[0x1502]),be(component[0x1503]))==(TC_FRAMES,25,0)
    assert len(set(source_refs))==3 and actual_file==source_refs[role]
    tr=table[refs(fp[0x4403])[0]][2];d=table[fp[0x4701]][2]
    seq=table[tr[0x4803]][2];sc=table[refs(seq[0x1001])[0]][2]
    assert be(tr[0x4801])==1 and be(tr[0x4b02])==0
    assert be(sc[0x1201])==be(sc[0x1102])==0 and sc[0x1101]==bytes(32)
    assert be(d[0x3006])==1 and be(d[0x3002])==expected_n[role]
    if role==0:
        assert [be(d[x]) for x in (0x3203,0x3202,0x3301,0x3302,0x3308,0x3303,0x3304,0x3305,0x3306,0xfff6)]==[W,H,10,2,1,4,64,940,897,1235]
        assert d[0x3210].hex()=="060e2b34040101010401010101020000" and d[0x3219].hex()=="060e2b34040101060401010103030000"
        assert d[0x321a].hex()=="0401010102020000060e2b3404010101"
    else:assert [be(d[x]) for x in (0x3d07,0x3d01,0x3d0a,0x3d09)]==[1,24,3,144000]
    essence=one(rows,ATOM_P if role==0 else ATOM_A)
    assert essence[3]==expected and len(essence[3])==expected_n[role]*(VC3 if role==0 else 3)
    ix=one(rows,INDEX);d=local(ix[3]);assert [be(d[x]) for x in (0x3f0c,0x3f0d,0x3f05,0x3f06,0x3f07)]==[0,expected_n[role],VC3 if role==0 else 3,2,1]
    assert struct.unpack(">II",d[0x3f0b])==(25 if role==0 else 48000,1)
    r=one(rows,RIP);assert struct.unpack(">IQIQIQI",r[3])==(0,0,1,b[0],0,f[0],65)
    assert r[2]+len(r[3])==path.stat().st_size
    return dict(material_umid=material,file_umid=actual_file,source_file_umids=source_refs,essence_sha256=digest(essence[3]),essence_bytes=len(essence[3]),
                graph_objects=len(table),body_offset=b[0],footer_offset=f[0],native_edit_duration=expected_n[role])

def arguments(source,dest,**kw):
    return dict(source_path=str(source),source_sha256=file_sha(source),input_profile=PROFILE,audio_role=ROLE,
                clip_name="Independent actual OP1a editorial rewrap",dest_dir=str(dest),**kw)

def indep_sdk(a,out,path,name,physical,role):
    prefix=out/("independently-extracted-"+name)
    xml=subprocess.check_output([str(a.bmx_reader),"--log-level","2","--check-complete","--check-end","--read-ess","--avid","-i","--info-format","xml","--ess-out",str(prefix),str(path)])
    (out/(name+"-bbc.xml")).write_bytes(xml)
    r=ET.fromstring(xml);clip=r.find("b:clip",NS);tr=clip.find("b:tracks/b:track",NS);file=r.find("b:files/b:file",NS)
    assert file.findtext("b:op_label",namespaces=NS)=="OPAtom" and file.findtext("b:frame_wrapped",namespaces=NS)=="false"
    assert clip.findtext("b:start_timecodes/b:material",namespaces=NS)==TC
    assert tr.findtext("b:edit_rate",namespaces=NS)==("25/1" if role==0 else "48000/1")
    assert tr.find("b:duration",NS).get("count")==str(N if role==0 else N*APF)
    assert uid(tr.findtext("b:packages/b:package/b:material/b:package_uid",namespaces=NS))==physical["material_umid"]
    assert uid(tr.findtext("b:packages/b:package/b:file_source/b:package_uid",namespaces=NS))==physical["file_umid"]
    assert tr.findtext("b:packages/b:package/b:material/b:track_id",namespaces=NS)==str(role+1)
    assert r.findtext("b:checks/b:is_complete",namespaces=NS)==r.findtext("b:checks/b:last_frame",namespaces=NS)=="true"
    raw=Path(str(prefix)+("_v0.raw" if role==0 else "_a0.raw"))
    assert file_sha(raw)==physical["essence_sha256"] and raw.stat().st_size==physical["essence_bytes"]
    return dict(xml_sha256=digest(xml),extracted_sha256=file_sha(raw))

# This controlled test wrapper executes the actual configured trusted BBC SDK,
# then deliberately changes its own output before Kimo's physical preflight.
# A separate SDK reader wrapper logs actual pathnames. Hostile emitted Atom
# bytes must not reach the external reader after the original source preflight.
ATTACK_CODE=r'''
import os,struct,sys,subprocess
from pathlib import Path
args=sys.argv[1:]
code=subprocess.run([REAL_WRITER,*args]).returncode
if code or "--version" in args:sys.exit(code)
prefix=Path(args[args.index("-o")+1]);v=Path(str(prefix)+"_v1.mxf");l=Path(str(prefix)+"_a1.mxf");r=Path(str(prefix)+"_a2.mxf")
b=bytearray(v.read_bytes())
def records(b):
 p=0
 while p<len(b):
  off=p;k=b[p:p+16].hex();p+=16
  assert b[p]==0x88;n=int.from_bytes(b[p+1:p+9],"big");p+=9
  yield off,k,p,n
  p+=n
def one(rows,key):return next(z for z in rows if z[1]==key)
def loc(b,row,tag):
 p=row[2];end=p+row[3]
 while p<end:
  t,n=struct.unpack_from(">HH",b,p);p+=4
  if t==tag:return p,n
  p+=n
 raise AssertionError(tag)
rows=list(records(b))
if ATTACK=="primer":p=one(rows,"060e2b34020501010d01020101050100")[2];b[p:p+4]=b"\xff"*4
elif ATTACK=="footer":p=one(rows,"060e2b34020501010d01020101040400")[2]+40;b[p:p+8]=b"\xff"*8
elif ATTACK=="index":p,n=loc(b,one(rows,"060e2b34025301010d01020101100100"),0x3f0d);b[p:p+n]=(999999999).to_bytes(n,"big")
elif ATTACK=="directory":p=one(rows,"9613b38a87348746f10296f056e04d2a")[2]+9+16;b[p+7]^=1
elif ATTACK=="graph":
 clips=[z for z in rows if z[1]=="060e2b34025301010d01010101011100"]
 p,n=loc(b,clips[0],0x1101);q,m=loc(b,clips[1],0x1101);assert n==m==32
 b[p:p+n],b[q:q+m]=b[q:q+m],b[p:p+n]
elif ATTACK=="vc3":p=one(rows,"060e2b34010201010e04030115010601")[2];b[p+511]^=1
elif ATTACK=="swap-pcm":
 x,y=bytearray(l.read_bytes()),bytearray(r.read_bytes())
 p=one(list(records(x)),"060e2b34010201010d01030116010201");q=one(list(records(y)),p[1])
 assert p[3]==q[3];x[p[2]:p[2]+p[3]]=y[q[2]:q[2]+q[3]];l.write_bytes(x)
elif ATTACK=="extra":(prefix.parent/"unexpected.bin").write_bytes(b"not reviewed")
elif ATTACK=="static":
 q=one(rows,"060e2b34025301010d01010102250000")
 p,n=loc(b,q,0x0003);assert n>=8;b[p:p+4]=b"\xff"*4
elif ATTACK=="live-source":
 p=Path(LIVE_SOURCE);st=p.stat()
 with p.open("r+b") as f:f.seek(-100,2);orig=f.read(1);f.seek(-100,2);f.write(bytes([orig[0]^1]))
 os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
else:raise AssertionError(ATTACK)
v.write_bytes(b)
'''
def hostile_writer(a,out,source,mode):
    root=out/("attack-"+mode);root.mkdir();script=root/"writer";reader=root/"reader";events=root/"sdk-inputs.txt"
    script.write_text("#!/usr/bin/python3\nREAL_WRITER="+repr(str(a.bmx_writer))+"\nATTACK="+repr(mode)+"\nLIVE_SOURCE="+repr(str(source))+"\n"+ATTACK_CODE)
    reader.write_text("#!/usr/bin/python3\nimport sys,subprocess\nfrom pathlib import Path\n"
        +"real="+repr(str(a.bmx_reader))+"\nlog="+repr(str(events))+"\n"
        +"if '--version' not in sys.argv:\n    with open(log,'a') as f:f.write(Path(sys.argv[-1]).name+'\\n')\nsys.exit(subprocess.run([real,*sys.argv[1:]]).returncode)\n")
    script.chmod(0o700);reader.chmod(0o700)
    old=source.stat()
    with source.open("rb") as f:f.seek(-100,2);last=f.read(1)
    original_sha=file_sha(source);dest=root/"refused"
    os.environ["KIMO_OP1A_BMX_WRITER"]=str(script);os.environ["KIMO_OP1A_BMX_WRITER_SHA256"]=file_sha(script)
    os.environ["KIMO_OP1A_BMX_READER"]=str(reader);os.environ["KIMO_OP1A_BMX_READER_SHA256"]=file_sha(reader)
    try:
        with Kimo(str(a.engine)) as k:result=refuse(k,"rewrap_verified_op1a_to_avid_atom",None,**arguments(source,dest))
    finally:
        if mode=="live-source":
            mutate(source,old.st_size-100,last);os.utime(source,ns=(old.st_atime_ns,old.st_mtime_ns))
        tools(a)
    assert file_sha(source)==original_sha and not dest.exists()
    assert events.exists(),result
    consumed=events.read_text().splitlines()
    if mode!="live-source":assert consumed==["original.mxf"],(mode,consumed,result)
    return result|{"external_sdk_inputs":consumed}

def compete(k,out,source):
    dest=out/"competition";existing=set(out.glob(".kimo-op1a-*"));stop=threading.Event();done=threading.Event();errors=[]
    def attacker():
        try:
            while not stop.is_set():
                if any(x not in existing for x in out.glob(".kimo-op1a-*")):
                    dest.mkdir();(dest/"owner.txt").write_text("competing owner");done.set();return
                time.sleep(.001)
        except BaseException as e:errors.append(repr(e))
    t=threading.Thread(target=attacker);t.start()
    try:r=refuse(k,"rewrap_verified_op1a_to_avid_atom",None,**arguments(source,dest))
    finally:stop.set();t.join()
    assert done.is_set() and not errors and (dest/"owner.txt").read_text()=="competing owner" and not (dest/"manifest.json").exists()
    return r

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("engine","out","mount","speed","bmx-writer","bmx-reader","ffmpeg"):ap.add_argument("--"+n,type=Path,required=True)
    a=ap.parse_args()
    for n,v in vars(a).items():
        if isinstance(v,Path):setattr(a,n,v.resolve())
    tools(a);out=a.out;out.mkdir(parents=True,exist_ok=False)
    source,decoded,q,packed,prior_encode_quality,feeder_sha=make(a,out)
    source_sha=file_sha(source);source_rows=klvs(source)
    original_coded=b"".join(v for _,k,v in source_rows if k==PKEY)
    original_left=b"".join(v for _,k,v in source_rows if k==LKEY)
    original_right=b"".join(v for _,k,v in source_rows if k==RKEY)
    assert len(original_coded)==N*VC3 and original_left==packed[:,0,:].tobytes() and original_right==packed[:,1,:].tobytes()
    negative={}
    with Kimo(str(a.engine)) as k:
        before=k.call("get_project");dest=out/"avid-clip-set"
        ret=k.call("rewrap_verified_op1a_to_avid_atom",**arguments(source,dest))
        assert k.call("get_project")==before and ret["manifest_sha256"]==file_sha(dest/"manifest.json")
        m=json.loads((dest/"manifest.json").read_text())
        assert m["source_op1a_sha256"]==source_sha and m["picture_reencoded"] is False and m["material_timecode"]==TC and m["picture_frames"]==N
        assert set(x.name for x in dest.iterdir())=={"avid_v1.mxf","avid_a1.mxf","avid_a2.mxf","manifest.json"}
        print("Actual native lossless OP1a -> three Atom files published",flush=True)
        outputs=[];material=None
        for i,(name,role,essence) in enumerate(zip(("avid_v1.mxf","avid_a1.mxf","avid_a2.mxf"),("picture","FL","FR"),(original_coded,original_left,original_right),strict=True)):
            p=dest/name;v=independent_physical(p,i,essence);sdk=indep_sdk(a,out,p,role,v,i)
            if material is None:material=v["material_umid"]
            else:assert material==v["material_umid"]
            entry=m["files"][i]
            assert entry["explicit_role"]==role and entry["file_sha256"]==file_sha(p)
            assert entry["physical"]["graph"]["actual_file_umid"]==v["file_umid"] and entry["physical"]["graph"]["file_umids"]==v["source_file_umids"]
            assert entry["physical"]["essence_sha256"]==v["essence_sha256"]
            outputs.append(v|sdk|{"role":role,"file_sha256":file_sha(p)})
        assert len({v["file_umid"] for v in outputs})==3 and all(v["source_file_umids"]==[x["file_umid"] for x in outputs] for v in outputs)
        source_xml=ET.parse(out/"independent-bbc-report.xml").getroot()
        assert m["source_physical_material_umid"]==uid(source_xml.findtext("b:files/b:file/b:material_packages/b:material_package/b:package_uid",namespaces=NS))
        assert m["source_physical_file_umid"]==uid(source_xml.findtext("b:files/b:file/b:file_source_packages/b:file_source_package/b:package_uid",namespaces=NS))
        actual=ff(a,dest/"avid_v1.mxf","-map","0:v:0","-an","-pix_fmt","yuv422p10le","-threads:v","2","-f","rawvideo","-")
        assert actual==decoded and len(actual)==N*FEED;del actual
        for i,frame in enumerate(m["frames"]):
            assert frame["vc3_sha256"]==digest(original_coded[i*VC3:(i+1)*VC3])
            assert frame["decoded_yuv422p10le_sha256"]==digest(decoded[i*FEED:(i+1)*FEED])
            assert frame["FL_pcm24_sha256"]==digest(original_left[i*APF*3:(i+1)*APF*3]) and frame["FR_pcm24_sha256"]==digest(original_right[i*APF*3:(i+1)*APF*3])
        for i,name in enumerate(("avid_a1.mxf","avid_a2.mxf")):
            assert ff(a,dest/name,"-map","0:a:0","-vn","-c:a","pcm_s24le","-f","s24le","-")==packed[:,i,:].tobytes()
        print("Independent actual complete native coded VC3, decoded picture and both mono PCM24 streams bit-exact",flush=True)
        stable={p.name:file_sha(p) for p in dest.iterdir()}
        negative["occupied-destination"]=refuse(k,"rewrap_verified_op1a_to_avid_atom","already exists",**arguments(source,dest))
        negative["wrong-hash"]=refuse(k,"rewrap_verified_op1a_to_avid_atom",None,**(arguments(source,out/"bad-hash")|{"source_sha256":"0"*64}))
        negative["wrong-role"]=refuse(k,"rewrap_verified_op1a_to_avid_atom",None,**(arguments(source,out/"bad-role")|{"audio_role":"stereo_FR_FL"}))
        malformed_dir=out/"malformed-op1a";malformed_dir.mkdir()
        for name,p in malformed(source,malformed_dir):
            negative[name]=refuse(k,"rewrap_verified_op1a_to_avid_atom",None,**arguments(p,out/(name+"-refused")))
        negative["competing-destination"]=compete(k,out,source)
        assert {p.name:file_sha(p) for p in dest.iterdir()}==stable
    if os.name=="posix":
        for mode in ("primer","footer","index","directory","graph","vc3","swap-pcm","extra","static","live-source"):
            negative["actual-sdk-injected-"+mode]=hostile_writer(a,out,source,mode)
            print("Native typed staged output/source attack refused",mode,flush=True)
    assert file_sha(source)==source_sha and {p.name:file_sha(p) for p in dest.iterdir()}==stable
    # Display-only thumbnails, exact native YUV10 proof above is independent.
    panel=Image.new("RGB",(1640,670),(15,18,24));draw=ImageDraw.Draw(panel)
    draw.text((27,19),"KIMO | LOSSLESS OP1a TO AVID EDITORIAL OP-ATOM",fill="white")
    for i,path in enumerate((source,dest/"avid_v1.mxf")):
        pix=ff(a,path,"-map","0:v:0","-an","-vf","scale=384:216","-pix_fmt","rgb24","-f","rawvideo","-")
        assert len(pix)==N*384*216*3
        for j in range(N):
            thumb=Image.frombytes("RGB",(384,216),pix[j*384*216*3:(j+1)*384*216*3])
            x=26+j*400;y=65+i*240;panel.paste(thumb,(x,y))
            draw.text((x,y+219),f"{'Original OP1a' if i==0 else 'Actual Avid Atom'} native frame {j}",fill="white")
    draw.text((28,566),f"All {N} actual VC-3 coding units and {N*FEED//2:,} native YUV10 component words identical. No picture re-encode.",fill=(180,230,193))
    draw.text((28,591),f"Exact {N*APF*2:,} PCM24 channel samples, common material identity, distinct physical picture/A1/A2 file IDs.",fill="white")
    draw.text((28,616),f"{len(negative)} typed refusals; prior output preserved. Native SDK/physical proofs; no proprietary app certification.",fill=(181,207,230))
    panel.save(out/"native-avid-atom-rewrap.png")
    proof={"engine_sha256":file_sha(a.engine),"source_sha256":source_sha,"stock_sha256":[file_sha(a.mount),file_sha(a.speed)],"prior_lossy_vc3_encode_metrics":prior_encode_quality,"prior_input_feeder_sha256":feeder_sha,
           "output_files":outputs,"complete_native_decoded_words":N*FEED//2,"picture_compressed_bytes_exact":len(original_coded),"pcm24_words_exact":N*APF*2,"native_picture_reencoded":False,
           "native_yuv10_sha256":digest(decoded),"source_unchanged":True,"typed_refusals":negative,"manifest_sha256":file_sha(dest/"manifest.json"),"panel_sha256":file_sha(out/"native-avid-atom-rewrap.png")}
    (out/"proof.json").write_text(json.dumps(proof,indent=2))
    print(json.dumps({"proof_sha256":file_sha(out/"proof.json"),"picture_words":proof["complete_native_decoded_words"],"pcm_words":proof["pcm24_words_exact"],"typed_refusals":len(negative),"panel_sha256":proof["panel_sha256"]}),flush=True)

if __name__=="__main__":main()
