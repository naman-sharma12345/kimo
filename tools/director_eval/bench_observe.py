"""Time real MCP mutations against a deterministic long timeline (no assets, no provider).

Example: python3 bench_observe.py /opt/kimo-mcp --out results.json
For comparisons, use the same build profile, hardware, scene size and sampling budget.
"""
import argparse
import copy
import json
import statistics
import tempfile
import time
from pathlib import Path

from mcp import Kimo


def bench(binary, clips=640):
    with tempfile.TemporaryDirectory(prefix="kimo-observe-bench-") as work:
        k = Kimo(str(Path(binary).resolve()), cwd=work, env={"KIMO_SPECTATOR":"off","KIMO_OBSERVE":"off","KIMO_OBSERVE_MS":"6000"})
        try:
            k.j("project_set", {"width":128,"height":72,"fps":24})
            tr = k.j("add_track", {})["track_id"]
            k.j("add_clip", {"track_id":tr,"source_type":"solid","color":[1,0,0],"start":0,"duration":1})
            path = Path(work) / "timeline.json"
            k.j("save_project", {"path":str(path)})
            timeline = json.loads(path.read_text())
            track = timeline["tracks"][0]
            template = track["clips"].pop()
            for n in range(clips):
                clip = copy.deepcopy(template)
                clip.update(id=f"c{n}", start=float(n))
                track["clips"].append(clip)
            path.write_text(json.dumps(timeline))
            k.j("load_project", {"path":str(path)})
            metrics = {}
            for mode in ["numbers", "full"]:
                times, reported = [], []
                for n in range(7):
                    value = (-1)**n * (10 + n / 10 + (0.5 if mode == "full" else 0))
                    start = time.perf_counter()
                    err, text, _ = k.call("set_property", {"clip_id":f"c{clips//2}", "property":"x", "value":value, "observe":mode})
                    elapsed = time.perf_counter() - start
                    if err: raise RuntimeError(text)
                    obs = json.JSONDecoder().raw_decode(text)[0]["observe"]
                    if mode == "full" and (len(obs.get("probes", [])) != 3 or "unrendered" in obs):
                        raise RuntimeError("full observation did not render its three probes")
                    if n:
                        times.append(round(1000 * elapsed, 3))
                        reported.append(obs["ms"])
                metrics[mode] = {"rpc_ms":times, "rpc_median_ms":statistics.median(times),
                                  "observe_ms":reported, "observe_median_ms":statistics.median(reported)}
            return {"commit":k.server["serverInfo"]["commit"],"clips":clips,"fps":24,"width":128,"height":72,
                    "samples_per_mode":6,"warmup_per_mode":1,"results":metrics}
        finally:
            k.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--clips", type=int, default=640)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if not 2 <= args.clips <= 10000: parser.error("--clips must be between 2 and 10000")
    out = json.dumps(bench(args.binary, args.clips), indent=2)
    if args.out: args.out.write_text(out + "\n")
    print(out)
