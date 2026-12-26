"""Strict MCP schema accepts real native saved spatial authoring; legacy one-shot refuses."""
import copy,json,os,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_schema_stdio import strict_valid,tools_schema

ROOT=Path(__file__).resolve().parents[1]
BASE=1<<23

def pcm(path):
    return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])

def proof(k,d):
    c=k.call;c('new_project',width=32,height=32,fps=25)
    wav=d/'two-test-signals.wav';source(wav,2,[(100,0,BASE//8),(1000,1,-BASE//8),(3000,0,BASE//16)])
    asset=c('import_media',path=str(wav))['asset_id'];t=c('add_audio_clip',asset_id=asset,start=0,duration=.2)['track_id']
    r={'track_id':t,'source':'stereo_mix','spatial':{'mode':'stereo_objects','pose':{'azimuth_deg':-40,'spread_deg':60},'keys':[{'sample':0,'pose':{'azimuth_deg':-40,'lfe':0}}, {'sample':'100000050','pose':{'azimuth_deg':720,'spread_deg':30,'lfe':0.2}}]}}
    graph={'routes':[r]};g=tools_schema(k,'set_surround_mix');o=tools_schema(k,'export_surround_master')
    local_g=json.loads((ROOT/'crates/kimo-core/src/ext/surround_master/graph.schema.json').read_text());local_o=json.loads((ROOT/'crates/kimo-core/src/ext/surround_master/routes.schema.json').read_text())
    assert g['properties']['graph']==local_g and o['properties']['routes']==local_o
    assert strict_valid({'graph':graph},g)
    before=c('set_surround_mix',graph=graph)['graph'];assert strict_valid({'graph':before},g)
    authored=d/'authored.wav';p=c('export_surround_master',path=str(authored));assert p['authored_graph']
    unknown=copy.deepcopy(graph);unknown['routes'][0]['spatial']['unexpected']=True
    assert not strict_valid({'graph':unknown},g);refused(lambda:c('set_surround_mix',graph=unknown),'unknown field')
    bad=copy.deepcopy(graph);bad['routes'][0]['spatial']['pose']['azimuth_deg']=3601.
    assert not strict_valid({'graph':bad},g);refused(lambda:c('set_surround_mix',graph=bad),'azimuth')
    assert c('inspect_surround_mix')['graph']==before
    c('set_surround_mix',graph=None)
    one=d/'one-shot.wav';args={'path':str(one),'routes':[r]};assert not strict_valid(args,o)
    refused(lambda:c('export_surround_master',**args),'requires a saved surround graph');assert not one.exists()
    assert len(pcm(authored))==9600*18 and any(pcm(authored))
    print(json.dumps({'advertised_saved_spatial_schema':True,'native_normalized_spatial_graph_schema':True,'legacy_one_shot_spatial_refused_by_schema_and_engine':True,'actual_authored_print':True,'unknown_and_invalid_pose_refused':True}))

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-spatial-schema-') as d,Kimo(str(exe),timeout=120) as k:proof(k,Path(d))
