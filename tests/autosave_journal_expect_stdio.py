"""MCP expectation hooks must be inside the recovery-generation boundary."""
import json
import os
import sys
import tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo

def run(binary, folder):
    with Kimo(exe=str(binary.resolve())) as k:
        c = k.call
        c("new_project", width=64, height=64, fps=24)
        c("set_autosave", enabled=True, mode="journal", keep=20, dir=str(folder))
        t = c("add_track", observe="off")["track_id"]
        clip = c("add_clip", track_id=t, source_type="solid", color=[1,0,0], start=0, duration=1, observe="off")["clip_id"]
        c("set_property", clip_id=clip, property="x", value=12, observe="off")
        c("undo", observe="off")
        before = c("get_project")
        history = c("history_list")
        files = [x["path"] for x in c("list_autosaves")["autosaves"]]
        try:
            c("add_clip", track_id=t, source_type="solid", start=2, duration=1, observe="numbers",
              expect={"visible":"@missing","at":2.5})
        except Exception as e:
            assert "rolled back" in str(e), e
        else:
            raise AssertionError("rejected expectation succeeded")
        assert c("get_project") == before
        assert c("history_list") == history
        assert [x["path"] for x in c("list_autosaves")["autosaves"]] == files
        saved = c("add_clip", track_id=t, source_type="solid", start=2, duration=1, observe="numbers",
                  expect={"visible":"@missing","at":2.5}, on_fail="keep")
        assert saved["expect_failed"] and saved["autosave"]["durable"]
        assert len(c("list_autosaves")["autosaves"]) == len(files) + 1
        final = c("get_project")
    with Kimo(exe=str(binary.resolve())) as fresh:
        fresh.call("set_autosave", dir=str(folder))
        r=fresh.call("recover_autosave")
        assert r["mode"]=="journal" and fresh.call("get_project")==final
    print(json.dumps({"rejected_generations":0,"explicit_keep_generations":1,"history_rollback":"exact","fresh_recovery":"matched"}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    binary=Path(sys.argv[1] if len(sys.argv)>1 else os.environ.get("KIMO_BIN",root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))
    if len(sys.argv)>2:
        folder=Path(sys.argv[2]).resolve();folder.mkdir(parents=True,exist_ok=True);run(binary,folder)
    else:
        with tempfile.TemporaryDirectory(prefix="kimo-expect-journal-") as d:run(binary,Path(d))
