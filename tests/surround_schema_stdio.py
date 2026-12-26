"""MCP-advertised graph schema must permit the actual native accepted inserts.
Uses stdlib strict checker for the exact schema keywords in the registry;
when installed, independently applies jsonschema's Draft202012Validator too.
"""
import copy,json,math,os,re,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused
from surround_convolution_stdio import wave_float

ROOT=Path(__file__).resolve().parents[1]


def strict_subset(v,s):
    """Check precisely the vocabulary used by these registry schemas.
    Reject another keyword rather than silently treating it as valid.
    """
    known={'additionalProperties','anyOf','const','default','description','enum','items','maxItems','maxLength','maximum','minItems','minLength','minimum','oneOf','pattern','properties','required','type','uniqueItems'}
    assert not set(s)-known,set(s)-known
    if 'anyOf' in s and not any(strict_subset(v,p) for p in s['anyOf']):return False
    if 'oneOf' in s and sum(strict_subset(v,p) for p in s['oneOf'])!=1:return False
    if 'const' in s and v!=s['const']:return False
    if 'enum' in s and v not in s['enum']:return False
    num=type(v) in (int,float) and math.isfinite(v)
    types={'object':type(v) is dict,'array':type(v) is list,'null':v is None,'boolean':type(v) is bool,
           'string':type(v) is str,'number':num,'integer':num and int(v)==v}
    if 'type' in s:
        kinds=s['type'] if type(s['type']) is list else [s['type']]
        if not any(types[t] for t in kinds):return False
    if num and (v<s.get('minimum',-math.inf) or v>s.get('maximum',math.inf)):return False
    if type(v) is str:
        if not s.get('minLength',0)<=len(v)<=s.get('maxLength',math.inf):return False
        if 'pattern' in s and re.search(s['pattern'],v) is None:return False
    if type(v) is list:
        if not s.get('minItems',0)<=len(v)<=s.get('maxItems',math.inf):return False
        if s.get('uniqueItems') and len({json.dumps(x,sort_keys=True) for x in v})!=len(v):return False
        if 'items' in s and not all(strict_subset(x,s['items']) for x in v):return False
    if type(v) is dict:
        props=s.get('properties',{})
        if not all(k in v for k in s.get('required',[])):return False
        if s.get('additionalProperties') is False and set(v)-set(props):return False
        if not all(strict_subset(v[k],props[k]) for k in v.keys() & props.keys()):return False
    return True


def strict_valid(value,schema):
    native=strict_subset(value,schema)
    try:from jsonschema import Draft202012Validator
    except ImportError:return native
    Draft202012Validator.check_schema(schema)
    external=Draft202012Validator(schema).is_valid(value)
    assert native==external,'stdlib schema vocabulary checker and external standard checker disagree'
    return external


def tools_schema(k,name):
    return next(t['inputSchema'] for t in k.tools() if t['name']==name)


def proof(k,d,old=False):
    c=k.call;c('new_project',width=32,height=32,fps=25)
    t=c('add_track')['track_id']
    ir=d/'unit-impulse.wav';wave_float(ir,[[.75,.0,.125]])
    aid=c('import_media',path=str(ir))['asset_id'];conv=c('inspect_surround_ir',asset_id=aid)['insert']
    inserts=[conv,
        {'kind':'waveform_repair','regions':[{'start_sample':'100000010','end_sample':'100000020'}],'context_samples':1024,'predictor_order':24,'speakers':['FL','FR']},
        {'kind':'multiband','crossovers_hz':[600,4000],'taps':4097,'bands':[{}, {'compressor':{'ratio':4.,'detector_speakers':['FL']}}, {'compressor':None}],'speakers':['FL','FR']}]
    graph={'routes':[{'track_id':t,'source':'native_5_1','bus':'test','stage':{'inserts':copy.deepcopy(inserts)}}],
        'buses':[{'id':'test','stage':{'inserts':copy.deepcopy(inserts)}}], 'master':{'inserts':copy.deepcopy(inserts)}}
    registry=tools_schema(k,'set_surround_mix');local=json.loads((ROOT/'crates/kimo-core/src/ext/surround_master/graph.schema.json').read_text())
    normalized=c('set_surround_mix',graph=graph)['graph'];assert c('inspect_surround_mix')['graph']==normalized
    assert strict_valid(graph,local) and strict_valid(normalized,local),'source schema rejects native author or normalized graph'
    if old:
        assert not strict_valid({'graph':graph},registry) and not strict_valid({'graph':normalized},registry),'old backend unexpectedly advertised the new variants'
    else:
        assert strict_valid({'graph':graph},registry) and strict_valid({'graph':normalized},registry),'advertised schema rejects actual native graph'
        assert registry['properties']['graph']==local
    # All three positions (route, submix, master) must expose the same
    # insert variants, with the multiband detector's internal-only key.
    st=[local['anyOf'][0]['properties']['routes']['items']['properties']['stage'],
        local['anyOf'][0]['properties']['buses']['items']['properties']['stage'],local['anyOf'][0]['properties']['master']]
    for stage in st:
        for ins in inserts:assert strict_valid({'inserts':[ins]},stage)
    bad=copy.deepcopy(graph);bad['routes'][0]['stage']['inserts'][2]['bands'][1]['compressor']['key_bus']='test'
    assert not strict_valid(bad,local)
    refused(lambda:c('set_surround_mix',graph=bad),'internal band detector')
    unknown=copy.deepcopy(graph);unknown['master']['inserts'][0]['fake_parameter']=1
    assert not strict_valid(unknown,local)
    refused(lambda:c('set_surround_mix',graph=unknown),'unknown field')
    assert c('inspect_surround_mix')['graph']==normalized
    assert strict_valid({'graph':None},registry);c('set_surround_mix',graph=None)
    print(json.dumps({'native_accepted_three_new_inserts_in_all_stages':True,'normalized_graph_strict_source_schema':True,
        'advertised_schema_accepts_actual_graph':not old,'baseline_missing_registry_variants_confirmed':old,'invalid_internal_key_and_unknown_property_rejected':True}))

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-surround-schema-') as t,Kimo(str(exe),timeout=120) as k:proof(k,Path(t),os.environ.get('EXPECT_SCHEMA_BASELINE')=='1')
