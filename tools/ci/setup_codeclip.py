#!/usr/bin/env python3
"""Install the official hashed CodeClip dependencies into a private CI venv."""
import argparse
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--skip-os-deps", action="store_true",
                   help="Local verification only; hosted CI always installs Linux prerequisites.")
    a = p.parse_args()
    root = a.root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    venv = root / "venv"
    subprocess.run([sys.executable, "-m", "venv", str(venv)], check=True, timeout=120)
    py = venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    env = dict(os.environ, KIMO_PYTHON=str(py), PLAYWRIGHT_BROWSERS_PATH=str(root / "browsers"))
    subprocess.run([str(py), "-m", "pip", "install", "--disable-pip-version-check",
                    "--only-binary=:all:", "--require-hashes", "--index-url", "https://pypi.org/simple",
                    "-r", str(HERE / "codeclip-requirements.txt")], env=env, check=True, timeout=300)
    install = [str(py), "-m", "playwright", "install"]
    if sys.platform.startswith("linux") and not a.skip_os_deps:
        install.append("--with-deps")
    install += ["--only-shell", "chromium"]
    subprocess.run(install, env=env, check=True, timeout=360)
    subprocess.run([str(py), str(HERE / "check_codeclip.py")], env=env, check=True, timeout=180)
    if os.environ.get("GITHUB_ENV"):
        with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as fh:
            fh.write(f"KIMO_PYTHON={py}\nPLAYWRIGHT_BROWSERS_PATH={root / 'browsers'}\n")
    print(f"CodeClip interpreter: {py}")


if __name__ == "__main__":
    main()
