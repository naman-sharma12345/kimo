"""Independent EBU EAR 2.1.0 ADM model/AXML/CHNA fixture generator.

Only original technical signal metadata/PCM; independent foreign IDs and
physical column order deliberately differ from Kimo and from XML order.
"""
from fractions import Fraction
import importlib.metadata
import json
from pathlib import Path
import struct

ROOT=Path(__file__).resolve().parent
METADATA=ROOT/'data'/'foreign_adm_point_fixture.json'
COUNT=14400
NAME='Foreign scene & objects'
PROGRAMME_ID='APR_3A7F'
CONTENT_ID='ACO_7B3C'
# Actual XML creation order: centre is physical 3, moving is physical 1,
# high rear is physical 2. Content order and CHNA row order differ again.
OBJECTS=[
    dict(name='Foreign centre Ω',physical=3,n=0x2FC1,uid=0xAD17,blocks=[(0,COUNT,0,0)]),
    dict(name='Foreign moving <point>',physical=1,n=0x6B2E,uid=0xF30A,blocks=[(0,4800,30,0),(4800,4800,-30,0),(9600,4800,30,30)]),
    dict(name='Foreign upper rear',physical=2,n=0x4D99,uid=0x03E2,blocks=[(0,COUNT,-110,30)]),
]


def author():
    from lxml import etree
    from ear.fileio.adm.builder import ADMBuilder
    from ear.fileio.adm.elements import AudioBlockFormatObjects,ObjectPolarPosition,JumpPosition
    from ear.fileio.adm.generate_ids import generate_ids
    from ear.fileio.adm.xml import adm_to_xml
    from ear.fileio.adm.chna import populate_chna_chunk
    from ear.fileio.bw64.chunks import ChnaChunk
    assert importlib.metadata.version('ear')=='2.1.0'
    b=ADMBuilder()
    programme=b.create_programme(audioProgrammeName=NAME,start=Fraction(0),end=Fraction(COUNT,48000))
    content=b.create_content(audioContentName='Explicit foreign point objects')
    items=[]
    for o in OBJECTS:
        item=b.create_item_objects(track_index=o['physical']-1,name=o['name'],
            block_formats=[AudioBlockFormatObjects(rtime=Fraction(at,48000),duration=Fraction(n,48000),
                position=ObjectPolarPosition(azimuth=az,elevation=el,distance=1),
                jumpPosition=JumpPosition(flag=True,interpolationLength=Fraction(0)))
                for at,n,az,el in o['blocks']])
        item.audio_object.start=Fraction(0);item.audio_object.duration=Fraction(COUNT,48000)
        item.track_uid.sampleRate=48000;item.track_uid.bitDepth=24
        items.append(item)
    generate_ids(b.adm)
    programme.id=PROGRAMME_ID;content.id=CONTENT_ID
    for i,(o,item) in enumerate(zip(OBJECTS,items)):
        n=o['n']
        item.audio_object.id=f'AO_{n:04X}'
        item.pack_format.id=f'AP_0003{n:04X}'
        item.channel_format.id=f'AC_0003{n:04X}'
        item.stream_format.id=f'AS_0001{n:04X}'
        item.track_format.id=f'AT_0001{n:04X}_0{2+i}'
        item.track_uid.id=f'ATU_{o["uid"]:08X}'
        for j,block in enumerate(item.channel_format.audioBlockFormats):
            block.id=f'AB_0003{n:04X}_{0x100+j*17:08X}'
    # Content order is not physical, and not XML declaration order.
    content.audioObjects=[items[2].audio_object,items[0].audio_object,items[1].audio_object]
    b.adm.validate()
    xml=etree.tostring(adm_to_xml(b.adm),encoding='UTF-8',xml_declaration=True)
    chna=ChnaChunk()
    populate_chna_chunk(chna,b.adm)
    chna.audioIDs=chna.audioIDs[::-1]
    raw=chna.asByteArray();assert raw[:4]==b'chna'
    return dict(author='official EBU ADM Renderer 2.1.0 ADMBuilder, adm_to_xml and populate_chna_chunk',
                xml=xml.decode('utf8'),chna_hex=raw[8:].hex())


def metadata(verify_ear=False):
    m=json.loads(METADATA.read_bytes())
    if verify_ear:assert author()==m,'committed independent metadata no longer matches actual official generator'
    return m['xml'].encode(),bytes.fromhex(m['chna_hex'])


def packed(values):
    return b''.join(x.to_bytes(3,'little',signed=True) for x in values)


def signals():
    moving=[0]*COUNT
    for n,x in ((1000,1543210),(4799,923456),(4800,-867543),(7000,1234567),(9599,712345),(9600,-823456),(11000,1674321)):
        moving[n]=x
    rear=[0]*COUNT
    for n,x in ((3000,543210),(8500,-654321),(12500,765432)):rear[n]=x
    centre=[0]*COUNT
    for n,x in ((2000,932176),(5200,-843275),(9200,825432),(13200,-765432)):centre[n]=x
    return [moving,rear,centre]


def bw64(xml,chna,lanes=None):
    lanes=signals() if lanes is None else lanes
    data=packed(v for frame in zip(*lanes) for v in frame)
    def chunk(tag,b):
        return tag+struct.pack('<I',len(b))+b+(b'\0' if len(b)%2 else b'')
    fmt=struct.pack('<HHIIHH',1,3,48000,432000,9,24)
    # Genuine independent wrapper (not Kimo writer): simple PCM fmt,
    # odd-sized JUNK pad and AXML *after* data.
    tail=chunk(b'fmt ',fmt)+chunk(b'chna',chna)+chunk(b'JUNK',b'XYZ')+b'data'+struct.pack('<I',0xffffffff)+data+chunk(b'axml',xml)
    return b'BW64\xff\xff\xff\xffWAVE'+chunk(b'ds64',struct.pack('<QQQI',len(tail)+40,len(data),COUNT,0))+tail


if __name__=='__main__':
    METADATA.write_text(json.dumps(author(),ensure_ascii=False,indent=2)+'\n','utf8')
    print(METADATA)
