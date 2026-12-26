"""Exercise the real MCP worker and grouped/flat catalogs, without a model, key, or network.
Usage: python3 tools/director_eval/check_edit_evidence.py /absolute/path/to/kimo-mcp [--png evidence.png]
"""
import argparse
import base64
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from mcp import Kimo


def check(binary, png=None):
    with TemporaryDirectory(prefix="kimo-evidence-") as tmp:
        client = Kimo(str(Path(binary).resolve()), cwd=tmp, env={"KIMO_SPECTATOR":"off"})
        try:
            return exercise(client, png)
        finally:
            client.close()


def exercise(client, png):
    retired = {"review", "self_review", "apply_review_fixes"}
    catalog = {tool["name"] for tool in client.request("tools/list", {"mode":"flat"})["tools"]}
    assert not retired & catalog
    assert {"watch", "validate_timeline", "contact_sheet", "review_export"} <= catalog
    assert "not creative ratings" in client.server["instructions"]
    assert any(t["name"] == "output" for t in client.request("tools/list", {"mode":"grouped"})["tools"])
    for name in sorted(retired):
        assert client.call(name, {})[0], f"retired flat command still works: {name}"
        assert client.call("output", {"action":name,"args":{}})[0], f"retired group action still works: {name}"
    client.j("project_set", {"width":128,"height":72,"fps":24,"observe":"off"})
    track = client.j("add_track", {"observe":"off"})["track_id"]
    def clip_args():
        return {"track_id":track,"source_type":"solid","start":0,"color":[0,0,0],"duration":1/24}
    arg = dict(clip_args(), observe="full", expect=[{"luma":[0,0.01],"at":0}])
    err, text, imgs = client.call("add_clip", arg)
    assert not err, text
    ret = json.JSONDecoder().raw_decode(text)[0]
    obs = ret["observe"]
    assert ret["expect_passed"] == 1
    assert not {"findings","counts","score","verdict"} & obs.keys()
    assert obs["probes"][0]["after"]["crushed"] == 1
    assert imgs and imgs[0][0] == "image/png", "no inline PNG returned by MCP"
    data = base64.b64decode(imgs[0][1], validate=True)
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    if png: Path(png).write_bytes(data)
    before = client.j("timeline_summary", {})
    fail, reason, _ = client.call("add_clip", dict(clip_args(), start=1,observe="off",expect={"max_findings":"info"}))
    assert fail and "rolled back" in reason and "unsupported expectation" in reason, reason
    assert before == client.j("timeline_summary", {}), "failed assertion must not change the project"
    return {"server":client.server["serverInfo"], "flat_tool_count":len(catalog),
            "removed_in_flat_and_group":sorted(retired), "black_flash_seconds":1/24,
            "touched":obs["touched"], "sample":obs["probes"][0]["after"],
            "image_bytes":len(data), "legacy_constraint_rolled_back":True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--png")
    args = parser.parse_args()
    print(json.dumps(check(args.binary, args.png), indent=2))
