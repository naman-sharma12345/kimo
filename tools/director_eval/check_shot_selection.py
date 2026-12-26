"""Native MCP regression for bounded shot context and exhaustive batch selection.

Default verifies the new contract. --baseline records the historical behavior.
The fixture is metadata on synthetic solid clips; no artistic score or remote API.
"""
import argparse
import copy
import json
import tempfile
import time
from pathlib import Path

from mcp import Kimo


def size(v):
    return len(json.dumps(v, separators=(",", ":")).encode())


def ids(v):
    return [x["id"] for x in v["matches"]]


def summary_ids(v):
    return [c["id"] for t in v["tracks_bottom_to_top"] for c in t["clips"]]


def parsed_call(k, name, args):
    error, body, _ = k.call(name, args)
    if error:
        return {"error": body}
    return json.JSONDecoder().raw_decode(body)[0]


def check(binary, baseline):
    with tempfile.TemporaryDirectory(prefix="kimo-shot-selection-") as work:
        k = Kimo(str(Path(binary).resolve()), cwd=work,
                 env={"KIMO_SPECTATOR":"off","KIMO_OBSERVE":"off","KIMO_AUTO_PROXY":"off"})
        try:
            catalog = {}
            for mode in ("flat", "director", ""):
                listed = k.list_tools(mode or None)
                catalog[mode or "default"] = {"tools":len(listed), "bytes":size(listed)}
            k.j("project_set", {"width":192,"height":108,"fps":24})
            tr = k.j("add_track", {})["track_id"]
            k.j("add_clip", {"track_id":tr,"source_type":"solid","color":[0.2,0.3,0.4],"start":0,"duration":2})
            project = Path(work)/"timeline.json"
            k.j("save_project", {"path":str(project)})
            template = json.loads(project.read_text())
            src = template["tracks"][0]["clips"][0]
            cases = []
            for count in (25,150,620):
                doc = copy.deepcopy(template)
                track = doc["tracks"][0]
                track["name"] = "Picture"
                track["clips"] = []
                for i in range(count):
                    c = copy.deepcopy(src)
                    c.update(id=f"shot{i:04}",name=f"Scene{i//25:02}_Shot{i%25:02}",
                             start=2*i,duration=2,tags=["narrative"])
                    track["clips"].append(c)
                project.write_text(json.dumps(doc))
                k.j("load_project",{"path":str(project)})
                legacy=k.j("timeline_summary",{})
                scope = {"track":"@Picture","time_range":[20,40],"limit":5}
                window = k.j("timeline_summary",scope)
                first = k.j("find",{"tag":"narrative"})
                query = {"tag":"narrative","limit":100,"offset":100}
                if not baseline:
                    query["expect_revision"] = first["revision"]
                second = k.j("find",query)
                boundary = k.j("find",{"time_range":[20,22]})
                half = parsed_call(k,"find",{"time_range":[20,22],"range_mode":"half_open"})
                arg = {"return":"minimal","ops":[{"foreach":{"var":"c","in":{"find":{"tag":"narrative"}}},
                    "ops":[{"tool":"set_meta","args":{"id":"{{c}}","add_tags":["new_look"]}}]}]}
                if not baseline:
                    arg["expect_revision"]=first["revision"]
                    assert summary_ids(window)==[f"shot{i:04}" for i in range(10,15)]
                    assert window["total"]==10 and window["count"]==5
                    nxt = k.j("timeline_summary",{**scope,"offset":window["next_offset"],"expect_revision":window["revision"]})
                    assert summary_ids(nxt)==[f"shot{i:04}" for i in range(15,20)] and nxt["next_offset"] is None
                    assert ids(second)==[f"shot{i:04}" for i in range(100,min(200,count))]
                    assert ids(half)==["shot0010"]
                start = time.perf_counter()
                change = parsed_call(k,"batch",arg)
                elapsed_ms=1000*(time.perf_counter()-start)
                modified=k.j("find",{"tag":"new_look","limit":500})["total"]
                if "created" in change: change.pop("created")
                invalid = parsed_call(k,"batch",{"return":"minimal","ops":[{"foreach":{"var":"c","in":{"find":{"tagg":"narrative"}}},
                          "ops":[{"tool":"set_meta","args":{"id":"{{c}}","add_tags":["bad_selector"]}}]}]})
                stale = None
                if not baseline:
                    assert "error" in invalid
                    if count <= 500:
                        assert change["ok"] and change["count"]==count and modified==count
                        stale = parsed_call(k,"find",query)
                        assert "project_drift:" in stale["error"]
                        k.j("undo",{})
                        assert k.j("find",{"tag":"new_look"})["total"]==0
                    else:
                        assert "matched 620" in change["error"] and modified==0
                        assert k.j("find",{"tag":"bad_selector"})["total"]==0
                cases.append({"clips":count,"full_summary_bytes":size(legacy),"scoped_summary_bytes":size(window),
                              "scoped_rows":len(summary_ids(window)),"find_first_count":first["count"],"find_total":first["total"],
                              "offset100_first_id":ids(second)[0] if ids(second) else None,"inclusive_ids":ids(boundary),
                              "half_open_ids":ids(half) if "matches" in half else [],"batch":change,"modified":modified,
                              "batch_rpc_ms":round(elapsed_ms,3),"invalid_selector_rejected":"error" in invalid,
                              "stale_rejected":stale is not None and "error" in stale})
            return {"commit":k.server["serverInfo"]["commit"],"catalog":catalog,"cases":cases}
        finally:
            k.close()


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    p.add_argument("--baseline",action="store_true")
    p.add_argument("--out",type=Path)
    args=p.parse_args()
    result=json.dumps(check(args.binary,args.baseline),indent=2)
    if args.out: args.out.write_text(result+"\n")
    print(result)
