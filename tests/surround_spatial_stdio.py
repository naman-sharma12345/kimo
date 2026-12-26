"""Actual absolute-clock horizontal moving spatial objects with independent VBAP oracle."""
import copy,json,math,os,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_convolution_stdio import floats
from surround_stems_stdio import unpack

N=38400
BASE=1<<23
L=.25
R=-.0625
RING=[(-110,4),(-30,0),(0,2),(30,1),(110,5),(250,4)]
def basis(theta):
    # Independent Cartesian 2x2 solve for sector basis vectors.
    a=(theta+110)%360-110
    for (lo,i),(hi,j) in zip(RING,RING[1:]):
        if lo<=a<=hi:
            x,y=math.cos(math.radians(a)),math.sin(math.radians(a))
            ax,ay=math.cos(math.radians(lo)),math.sin(math.radians(lo))
            bx,by=math.cos(math.radians(hi)),math.sin(math.radians(hi))
            det=ax*by-ay*bx
            p=(x*by-y*bx)/det;q=(ax*y-ay*x)/det
            p,q=max(0.,p),max(0.,q)
            norm=math.hypot(p,q)
            out=[0.]*6;out[i]=p/norm;out[j]=q/norm
            return out
    raise AssertionError("sector not found")

def at(keys,i,mode):
    if i<=keys[0]["sample"]:a=b=keys[0];t=0.
    elif i>=keys[-1]["sample"]:a=b=keys[-1];t=0.
    else:
        a,b=next((a,b) for a,b in zip(keys,keys[1:]) if a["sample"]<=i<b["sample"])
        t=(i-a["sample"])/(b["sample"]-a["sample"])
    a=a["pose"];b=b["pose"]
    val=lambda k,default:a.get(k,default)+(b.get(k,default)-a.get(k,default))*t
    angle=val("azimuth_deg",0.);lfe=val("lfe",0.)
    if mode=="mono_object":out=[g*.5*(L+R) for g in basis(angle)]
    else:
        spread=val("spread_deg",60.)/2
        out=[g*L+h*R for g,h in zip(basis(angle-spread),basis(angle+spread))]
    out[3]=lfe*.5*(L+R)
    return out

def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    wav=d/"stereo-object.wav"
    source(wav,2,[(i,ch,int(v*BASE)) for i in range(48000) for ch,v in [(0,L),(1,R)]])
    aid=c("import_media",path=str(wav))["asset_id"]
    track=c("add_audio_clip",asset_id=aid,start=0,duration=.8)["track_id"]
    def tap(name,**kw):
        path=d/(name+".tar")
        c("export_surround_stems",path=str(path),buses=["object"],master_input=True,include_master=False,**kw)
        m,data=unpack(path,d)
        assert data["stem-01.wav"]==data["master-input.wav"]
        return data["stem-01.wav"]
    keys=[{"sample":i,"pose":{"azimuth_deg":angle,"lfe":lfe}} for i,angle,lfe in
          [(0,-30,0),(9600,30,.25),(19200,110,0),(28800,250,.5),(38400,330,0)]]
    spatial={"mode":"mono_object","keys":keys}
    graph={"routes":[{"track_id":track,"source":"stereo_mix","bus":"object","spatial":spatial}],
           "buses":[{"id":"object"}]}
    c("set_surround_mix",graph=graph)
    full=tap("mono-moving");actual=floats(full);assert len(actual)==N*6
    err=0.;power=0.
    for i in range(N):
        expected=at(keys,i,"mono_object")
        err=max(err,max(abs(actual[i*6+j]-v) for j,v in enumerate(expected)))
        power=max(power,abs(sum(actual[6*i+j]**2 for j in [0,1,2,4,5])-(.5*(L+R))**2))
    assert err<1e-7 and power<1e-8,(err,power)
    assert actual[0]==.5*(L+R) and actual[19200*6+5]==.5*(L+R)
    crop=tap("mono-crop",start_frame=6,end_frame=14)
    assert crop==full[6*1920*24:14*1920*24]
    # Dual stereo objects follow distinct azimuth offsets and explicit
    # spread automation rather than summing before panning.
    keys2=[{"sample":0,"pose":{"azimuth_deg":0,"spread_deg":60}},
           {"sample":12000,"pose":{"azimuth_deg":110,"spread_deg":20,"lfe":.3}},
           {"sample":26400,"pose":{"azimuth_deg":190,"spread_deg":180}},
           {"sample":38400,"pose":{"azimuth_deg":370,"spread_deg":40}}]
    spatial["mode"]="stereo_objects";spatial["keys"]=keys2
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    stereo=tap("stereo-moving");actual=floats(stereo)
    assert actual[0]==L and actual[1]==R and all(actual[j]==0 for j in range(2,6))
    serr=max(abs(actual[i*6+j]-v) for i in range(N) for j,v in enumerate(at(keys2,i,"stereo_objects")))
    assert serr<1e-7,serr
    crop=tap("stereo-crop",start_frame=7,end_frame=16)
    assert crop==stereo[7*1920*24:16*1920*24]
    save=d/"spatial.kimo";c("save_project",path=str(save))
    saved=json.loads(save.read_text());assert saved["kimo"]["schema_version"]==15
    saved["kimo"]["schema_version"]=14;old=d/"old.kimo";old.write_text(json.dumps(saved))
    refused(lambda:c("load_project",path=str(old)),"schema_version 15")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=25);c("load_project",path=str(save))
    assert tap("stereo-reload")==stereo
    bad=copy.deepcopy(graph);bad["routes"][0]["source"]="native_5_1"
    refused(lambda:c("set_surround_mix",graph=bad),"stereo_mix")
    bad=copy.deepcopy(graph);bad["routes"][0]["pan"]={"x":0}
    refused(lambda:c("set_surround_mix",graph=bad),"excludes")
    bad=copy.deepcopy(graph);bad["routes"][0]["spatial"]["mode"]="mono_object"
    refused(lambda:c("set_surround_mix",graph=bad),"no stereo spread")
    bad=copy.deepcopy(graph);bad["routes"][0]["spatial"]["keys"][1]["sample"]=0
    refused(lambda:c("set_surround_mix",graph=bad),"strictly increasing")
    assert c("inspect_surround_mix")==snapshot
    print(json.dumps({"mono_cartesian_oracle_max_abs_error":err,"mono_power_max_abs_error":power,
                      "dual_stereo_cartesian_oracle_max_abs_error":serr,"exact_crop_and_reload":True,
                      "exclusive_route_validation":True,"minimum_schema":15}))
if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-spatial-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))
