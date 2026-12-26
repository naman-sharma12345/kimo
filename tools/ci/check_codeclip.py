#!/usr/bin/env python3
"""Actual embedded sidecar smoke, not a module-import or browser-version test."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import importlib.metadata

ROOT = Path(__file__).resolve().parents[2]
SIDECAR = ROOT / "crates/kimo-core/src/codeclip_sidecar.py"
SIZE = (16, 8)
HEAD = """<!doctype html><html><head><meta charset=utf-8><style>
html,body{margin:0;overflow:hidden;background:transparent}
canvas{display:block;width:16px;height:8px}
</style></head><body><canvas id="c" width=16 height=8></canvas><script>
const c=document.getElementById('c');
"""
CANVAS = HEAD + """
const g=c.getContext('2d');
window.renderFrame=(t,p)=>{
  g.clearRect(0,0,16,8);
  g.fillStyle=t<0.5?'rgb(255,0,0)':'rgb(0,255,0)';
  g.fillRect(0,0,8,8);
};
window.__ready=true;
</script></body></html>"""
WEBGL = HEAD + """
const gl=c.getContext('webgl2',{alpha:true,premultipliedAlpha:false,preserveDrawingBuffer:true});
if(!gl) throw new Error('WebGL2 unavailable');
window.renderFrame=(t,p)=>{
  gl.disable(gl.SCISSOR_TEST);gl.clearColor(0,0,0,0);gl.clear(gl.COLOR_BUFFER_BIT);
  gl.enable(gl.SCISSOR_TEST);gl.scissor(0,0,8,8);
  gl.clearColor(t<0.5?1:0,t<0.5?0:1,0,1);gl.clear(gl.COLOR_BUFFER_BIT);
  gl.disable(gl.SCISSOR_TEST);gl.finish();
};
window.__ready=true;
</script></body></html>"""


def check(root: Path, name: str, html: str):
    folder = root / name
    folder.mkdir()
    (folder / "index.html").write_text(html, encoding="utf-8")
    outputs = [root / f"{name}-{i}.rgba" for i in range(2)]
    job = {"dir": str(folder), "entry": "index.html", "width": SIZE[0], "height": SIZE[1],
           "frame_timeout_ms": 15000, "load_timeout_ms": 45000,
           "steps": [{"t": t, "out": str(path), "params": {}} for t, path in zip((0., 1.), outputs)]}
    cfg = root / f"{name}.json"
    cfg.write_text(json.dumps(job), encoding="utf-8")
    p = subprocess.run([sys.executable, str(SIDECAR), str(cfg)], text=True,
                       capture_output=True, timeout=90)
    if p.returncode:
        raise RuntimeError(f"{name} sidecar failed: {p.stdout.strip()}\n{p.stderr.strip()}")
    events = [json.loads(line) for line in p.stdout.splitlines()]
    if not events or not events[-1].get("ok") or events[-1]["frames"] != 2:
        raise RuntimeError(f"{name} incomplete sidecar receipt: {events}")
    for path, rgb in zip(outputs, ((255,0,0),(0,255,0))):
        raw = path.read_bytes()
        expected = (bytes((*rgb,255))*8 + b"\x00\x00\x00\x00"*8)*8
        if raw != expected:
            raise RuntimeError(f"{name} {path.name} unexpected decoded straight RGBA: {len(raw)} bytes")
    if events[-1].get("gl") in (None, "no webgl"):
        raise RuntimeError(f"{name}: no working WebGL backend")
    print(json.dumps({"route": name, "actual_frames": 2, "exact_rgba_bytes": 2*len(expected),
                      "renderer": events[-1]["gl"]}, sort_keys=True))


def main():
    for n in ("playwright", "Pillow", "greenlet"):
        print(f"{n} {importlib.metadata.version(n)}")
    with tempfile.TemporaryDirectory(prefix="kimo-codeclip-check-") as name:
        root = Path(name)
        check(root, "canvas2d", CANVAS)
        check(root, "webgl2", WEBGL)
    print("CodeClip actual sidecar prerequisites passed.")


if __name__ == "__main__":
    main()
