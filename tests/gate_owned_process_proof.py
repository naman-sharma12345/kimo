"""Independent process-ownership regression for the proof runner."""
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from gate_owned_process import run_owned


def main():
    # The timeout must kill only the proof and its descendant. An unrelated
    # sibling launched at the same time must remain alive.
    unrelated = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(20)"])
    try:
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / "descendant-survived"
            child = "import time,pathlib,sys; time.sleep(3); pathlib.Path(sys.argv[1]).write_text('leaked')"
            script = "import sys,subprocess,time; subprocess.Popen([sys.executable,'-c',sys.argv[1],sys.argv[2]]); print('launched',flush=True); time.sleep(20)"
            rc, text, seconds = run_owned([sys.executable, "-c", script, child, str(marker)], timeout=1.5, env=dict(os.environ))
            assert rc == 124, (rc, text)
            assert "launched" in text and "proof timed out" in text, text
            assert seconds < 7.0, seconds
            time.sleep(3)
            assert not marker.exists(), "proof descendant escaped timeout cleanup"
            assert unrelated.poll() is None, "unrelated process was killed"
        rc, text, _ = run_owned([sys.executable, "-c", "import sys; print('stdout'); print('stderr',file=sys.stderr); sys.exit(7)"], timeout=5, env=dict(os.environ))
        assert rc == 7 and "stdout" in text and "stderr" in text, (rc, text)
        print("owned process proof: timeout tree cleaned; unrelated sibling survived; original status preserved")
    finally:
        unrelated.terminate()
        unrelated.wait(timeout=5)


if __name__ == "__main__":
    main()
