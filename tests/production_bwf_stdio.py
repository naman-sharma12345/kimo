"""Native recorder BWF/iXML metadata and exact half-open native PCM transport.
Independent binary WAVE/RF64, XML and actual FFmpeg decoder oracles. All
metadata and signal samples are original technical test fixture values.
"""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import xml.etree.ElementTree as ET

from surround_master_stdio import Kimo, ROOT, refused

RATE=96000
REF=(1<<32)-6
N=49649
GUID=bytes.fromhex("0100000000001000800000aa00389b71")
U32=lambda n:struct.pack("<I",n)
sha=lambda b:hashlib.sha256(b).hexdigest()


def chunk(tag,data,n=None):
    return tag+U32(len(data) if n is None else n)+data+bytes(len(data)%2)


def bext(reference,rate=RATE):
    b=bytearray(602)
    b[:22]=b"Reviewed location test"
    b[256:272]=b"Test recorder 01"
    b[288:301]=b"ORIG-TAKE-123"
    b[320:330]=b"2026-12-27"
    b[330:338]=b"09:42:12"
    struct.pack_into("<QH",b,338,reference,2)
    b[348:412]=bytes(range(64))  # synthetic nonzero prior identifier field
    struct.pack_into("<5h",b,412,-2300,600,-100,-1800,-1900)
    return bytes(b)+f"A=PCM,F={rate},W=24,T=technical fixture\r\n".encode()


def track_xml(reference, *, extra="", conflicting=False, duplicate=False, rate=RATE):
    x=ET.Element("BWFXML")
    def add(p,key,value):return _text(p,key,value)
    def put(k,v):add(x,k,v)
    def _text(p,k,v):e=ET.SubElement(p,k);e.text=str(v);return e
    for k,v in {"IXML_VERSION":"2.10","PROJECT":"Original technical fixture","SCENE":"42A","TAKE":"7","TAPE":"ROLL-004","NOTE":"Boom & Lav <check>","FILE_UID":"ORIG-RECORDING-UID"}.items():put(k,v)
    s=ET.SubElement(x,"SPEED")
    for k,v in {"MASTER_SPEED":"30000/1001","CURRENT_SPEED":"30000/1001","TIMECODE_RATE":"30000/1001","TIMECODE_FLAG":"DF",
                "FILE_SAMPLE_RATE":rate,"AUDIO_BIT_DEPTH":24,"DIGITIZER_SAMPLE_RATE":rate,"TIMESTAMP_SAMPLE_RATE":rate,
                "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI":reference>>32,"TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO":(reference+(1 if conflicting else 0))&0xffffffff}.items():add(s,k,v)
    tr=ET.SubElement(x,"TRACK_LIST");add(tr,"TRACK_COUNT",4)
    tracks=[(9,3,"Boom α","ISO"),(2,1,"Mix L","L-MIX"),(6,4,"Lav R","ISO"),(4,2,"Mix R","R-MIX")]
    for c,i,name,fn in tracks:
        t=ET.SubElement(tr,"TRACK")
        for k,v in {"CHANNEL_INDEX":c,"INTERLEAVE_INDEX":3 if duplicate and i==4 else i,"NAME":name,"FUNCTION":fn}.items():add(t,k,v)
    u=ET.SubElement(x,"USER")
    for k,v in {"AUDIO_RECORDER_MODEL":"Fixture Recorder X","AUDIO_RECORDER_SERIAL_NUMBER":"TEST-0001","AUDIO_RECORDER_FIRMWARE":"0.test"}.items():add(u,k,v)
    b=ET.SubElement(x,"BEXT")
    for k,v in {"BWF_ORIGINATOR":"Test recorder 01","BWF_ORIGINATOR_REFERENCE":"ORIG-TAKE-123","BWF_VERSION":"2.0",
                "BWF_ORIGINATION_DATE":"2026-12-27","BWF_ORIGINATION_TIME":"09:42:12",
                "BWF_TIME_REFERENCE_LOW":reference&0xffffffff,"BWF_TIME_REFERENCE_HIGH":reference>>32}.items():add(b,k,v)
    h=ET.SubElement(x,"HISTORY");add(h,"ORIGINAL_FILENAME","recorded-original.wav");add(h,"PARENT_UID","earlier-source")
    loud=ET.SubElement(x,"LOUDNESS");add(loud,"LOUDNESS_VALUE","-23.00")
    xml=ET.tostring(x,encoding="utf-8",xml_declaration=True)
    return xml.replace(b"</BWFXML>",extra.encode()+b"</BWFXML>")+b"\x00"


def pcm(channels,frames):
    return b"".join((((i*(113+c*19)+c*799)%(1<<24))-(1<<23)).to_bytes(3,"little",signed=True)
                    for i in range(frames) for c in range(channels))


def wave(raw,reference=REF,ixml=None,rate=RATE,channels=4,rf64=True,bad_count=False,extra=b""):
    align=channels*3
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,channels,rate,rate*align,align,24,22,24,0,GUID)
    p=chunk(b"bext",bext(reference,rate))+chunk(b"fmt ",fmt)+chunk(b"JUNK",b"odd")+chunk(b"fact",U32(len(raw)//align))
    p+=chunk(b"data",raw,0xffffffff if rf64 else None)
    if ixml is not None:p+=chunk(b"iXML",ixml)
    p+=extra
    if rf64:
        ds=struct.pack("<QQQI",4+36+len(p),len(raw),len(raw)//align+bad_count,0)
        return b"RF64"+U32(0xffffffff)+b"WAVE"+chunk(b"ds64",ds)+p
    return b"RIFF"+U32(4+len(p))+b"WAVE"+p


def decode(riff):
    assert riff[:4]==b"RIFF" and riff[8:12]==b"WAVE" and struct.unpack_from("<I",riff,4)[0]==len(riff)-8
    pos=12;chunks={}
    while pos<len(riff):
        tag=riff[pos:pos+4];n=struct.unpack_from("<I",riff,pos+4)[0]
        assert tag not in chunks
        chunks[tag]=riff[pos+8:pos+8+n]
        if n%2:assert riff[pos+8+n]==0
        pos+=8+n+n%2
    assert pos==len(riff)
    return chunks


def ff(path):
    return subprocess.check_output(["ffmpeg","-v","error","-i",str(path),"-map","0:a:0","-c:a","pcm_s24le","-f","s24le","-"])


def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25);state=c("get_project")
    raw=pcm(4,N)
    src=d/"recorded poly.wav"
    original=wave(raw,ixml=track_xml(REF));src.write_bytes(original)
    info=c("inspect_bwf_recording",path=str(src),expected_sha256=sha(original))
    assert info["source_checked_twice"] and info["container"]=="RF64" and info["trim_eligible"]
    assert info["pcm_sha256"]==sha(raw) and info["file_sha256"]==sha(original)
    assert info["sample_frames"]==N and info["sample_rate"]==RATE and info["channels"]==4
    assert info["declared_wave_channel_mask"]==0 and info["bwf"]["time_reference_samples"]==REF
    assert info["bwf"]["originator"]=="Test recorder 01" and info["bwf"]["originator_reference"]=="ORIG-TAKE-123"
    assert info["ixml"]["recorder"]["AUDIO_RECORDER_SERIAL_NUMBER"]=="TEST-0001"
    tracks=info["ixml"]["tracks"];assert [r["channel_index"] for r in tracks]==[2,4,9,6]
    assert [r["interleave_index"] for r in tracks]==[1,2,3,4] and tracks[2]["name"]=="Boom α"
    assert info["ixml"]["speed"]["TIMECODE_RATE"]=="30000/1001" and info["ixml"]["speed"]["TIMECODE_FLAG"]=="DF"
    start,count=37,17003
    out=d/"reviewed crop.wav"
    args=dict(source_path=str(src),expected_sha256=sha(original),start_sample=start,sample_frames=count,
              output_file_uid="DERIVED-POLY-001",output_originator_reference="TRIM_REF_1")
    result=c("trim_bwf_recording",path=str(out),**args)
    got=out.read_bytes();ch=decode(got);expected=raw[start*12:(start+count)*12]
    ref=REF+start
    assert ch[b"data"]==expected==ff(out) and result["selected_pcm_sha256"]==sha(expected)
    assert struct.unpack_from("<QH",ch[b"bext"],338)==(ref,2)
    assert ch[b"bext"][288:320].rstrip(b"\x00")==b"TRIM_REF_1"
    assert ch[b"bext"][348:412]==bytes(64)
    assert struct.unpack_from("<5H",ch[b"bext"],412)==(0x7fff,)*5
    assert ch[b"bext"][602:]==bext(REF)[602:]
    assert ch[b"bext"][256:288]==bext(REF)[256:288] and ch[b"bext"][320:338]==bext(REF)[320:338]
    assert struct.unpack("<I",ch[b"fact"])[0]==count
    xml=ET.fromstring(ch[b"iXML"])
    assert xml.findtext("FILE_UID")=="DERIVED-POLY-001"
    assert xml.findtext("HISTORY/PARENT_UID")=="ORIG-RECORDING-UID"
    assert xml.findtext("HISTORY/PARENT_FILENAME")==src.name
    assert xml.findtext("HISTORY/ORIGINAL_FILENAME")==out.name
    assert xml.find("LOUDNESS") is None and xml.findtext("NOTE")=="Boom & Lav <check>"
    for lo,hi in [("SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO","SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI"),
                  ("BEXT/BWF_TIME_REFERENCE_LOW","BEXT/BWF_TIME_REFERENCE_HIGH")]:
        assert (int(xml.findtext(hi))<<32)|int(xml.findtext(lo))==ref
    assert xml.findtext("BEXT/BWF_ORIGINATOR_REFERENCE")=="TRIM_REF_1"
    q=c("inspect_bwf_recording",path=str(out),expected_sha256=sha(got))
    assert q["sample_frames"]==count and q["bwf"]["time_reference_samples"]==ref
    assert q["ixml"]["tracks"]==tracks and q["ixml"]["recorder"]==info["ixml"]["recorder"]
    assert q["bwf"]["loudness_metadata_lufs_lu_dbtp_momentary_short_term"]==[None]*5
    assert q["bwf"]["umid_hex"] is None and q["pcm_sha256"]==sha(expected)
    # A second-generation trim without allocated new IDs must not invent
    # or duplicate a recorder identity. Immediate parent is the prior crop.
    child=d/"no invented uid.wav"
    qr=c("trim_bwf_recording",source_path=str(out),path=str(child),expected_sha256=sha(got),start_sample=9,sample_frames=333)
    qch=decode(child.read_bytes());qx=ET.fromstring(qch[b"iXML"])
    assert qch[b"bext"][288:320]==bytes(32) and qx.find("FILE_UID") is None
    assert qx.findtext("HISTORY/PARENT_UID")=="DERIVED-POLY-001"
    assert qx.find("BEXT/BWF_ORIGINATOR_REFERENCE") is None
    assert qch[b"data"]==expected[9*12:(9+333)*12] and qr["output"]["bwf"]["time_reference_samples"]==ref+9

    # Plain 48 kHz mono with an odd sample extent: RIFF pad is not audio,
    # no source iXML means no manufactured iXML or channel labels.
    mono=d/"mono plain.wav";mraw=pcm(1,101);mono.write_bytes(wave(mraw,reference=1024,rate=48000,channels=1,rf64=False))
    mono_out=d/"mono crop.wav"
    m=c("trim_bwf_recording",source_path=str(mono),path=str(mono_out),expected_sha256=sha(mono.read_bytes()),start_sample=3,sample_frames=17)
    mch=decode(mono_out.read_bytes())
    assert b"iXML" not in mch and mch[b"data"]==mraw[9:60] and ff(mono_out)==mraw[9:60]
    assert m["output"]["ixml"] is None and m["output"]["bwf"]["time_reference_samples"]==1027
    # A collection of precise refusals, never replace or rewrite originals.
    refused(lambda:c("trim_bwf_recording",path=str(out),**args),"exists")
    dst=d/"must not publish.wav"
    def deny(opts,phrase):
        refused(lambda:c("trim_bwf_recording",path=str(dst),**opts),phrase)
        assert not dst.exists()
    deny(args|{"start_sample":N,"sample_frames":1},"outside source")
    deny(args|{"output_file_uid":"ORIG-RECORDING-UID"},"must differ")
    deny(args|{"output_file_uid":"earlier-source"},"must differ")
    deny(args|{"output_originator_reference":"ORIG-TAKE-123"},"must differ")
    bad=d/"bad source.wav"
    for xml,why in [(track_xml(REF,duplicate=True),"ambiguous"),(track_xml(REF,conflicting=True),"timestamp conflicts"),
                    (track_xml(REF).replace(f"<BWF_TIME_REFERENCE_LOW>{REF}</BWF_TIME_REFERENCE_LOW>".encode(),f"<BWF_TIME_REFERENCE_LOW>{REF+1}</BWF_TIME_REFERENCE_LOW>".encode()),"BEXT timestamp conflicts"),
                    (track_xml(REF).replace(b"encoding='utf-8'",b"encoding='UTF-16'"),"declaration conflicts"),
                    (b'<!DOCTYPE BWFXML [<!ENTITY x SYSTEM "file:///not-authorized">]><BWFXML>&x;</BWFXML>',"invalid bounded iXML")]:
        b=wave(raw,ixml=xml);bad.write_bytes(b)
        deny(args|{"source_path":str(bad),"expected_sha256":sha(b)},why)
    for extra in ["<FILE_SET><TOTAL_FILES>2</TOTAL_FILES></FILE_SET>","<SYNC_POINT_LIST><SYNC_POINT_COUNT>0</SYNC_POINT_COUNT></SYNC_POINT_LIST>","<PRIVATE_VENDOR_META>do not silently mis-time</PRIVATE_VENDOR_META>"]:
        b=wave(raw,ixml=track_xml(REF,extra=extra));bad.write_bytes(b)
        m=c("inspect_bwf_recording",path=str(bad));assert not m["trim_eligible"]
        deny(args|{"source_path":str(bad),"expected_sha256":sha(b)},"unsafe iXML")
    b=wave(raw,ixml=track_xml(REF),bad_count=True);bad.write_bytes(b)
    deny(args|{"source_path":str(bad),"expected_sha256":sha(b)},"sample count")
    b=wave(raw,reference=RATE*86400-4);bad.write_bytes(b)
    deny(args|{"source_path":str(bad),"expected_sha256":sha(b)},"crosses native time-reference day")
    st=src.stat();decoy=bytearray(original);decoy[decoy.index(b"data")+8]^=1
    src.write_bytes(decoy);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    deny(args,"reviewed full SHA256");src.write_bytes(original)
    assert src.read_bytes()==original and out.read_bytes()==got and c("get_project")==state
    print(json.dumps({"source_frames":N,"crop_frames":count,"native_channels":4,"native_rate":RATE,"source_reference":REF,
        "trimmed_reference":ref,"actual_pcm_sha256":sha(expected),"output_file_sha256":sha(got),
        "metadata_channel_map_exact":True,"parent_uid_preserved":True,"new_ids_only_when_supplied":True,
        "source_umid_not_reused":True,"stale_v2_loudness_invalidated":True,"second_generation_exact":True,
        "mono_odd_padding_exact":True,"ffmpeg_native_decode_exact":True,"refusals_preserve_sources":True}))

if __name__=="__main__":
    exe=Path(os.environ.get("KIMO_BIN",ROOT/"target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-production-bwf-") as t,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(t))
