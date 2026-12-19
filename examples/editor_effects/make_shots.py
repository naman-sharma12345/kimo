import subprocess as sp
from pathlib import Path
here = Path(__file__).resolve().parent
frames = here.parents[1] / "crates/kimo-gui/demo/frames"
dst = here / "Shots"
dst.mkdir(exist_ok=True)
for i,name,pad in [(2,"Ridge",.03),(4,"Studio",.02),(6,"Traffic",.15),(11,"Amber",.15),(14,"Trail",.03)]:
    if (dst / (name + '.mp4')).exists():
        continue
    # Slow 6 percent push. Supersample the camera path before downsampling.
    scale=1-2*pad
    vf=f"crop=iw*{scale}:ih*{scale},scale=2048:1152,zoompan=z='1+on*0.0013':x='iw/2-iw/zoom/2':y='ih/2-ih/zoom/2':s=512x288:d=48:fps=24,format=yuv420p"
    sp.run(['ffmpeg','-n','-v','error','-threads','1','-filter_threads','1','-i',frames / f'm{i:02}.jpg','-vf',vf,'-c:v','libx264','-threads','1','-crf','13','-preset','ultrafast',dst/(name+'.mp4')],check=True)
