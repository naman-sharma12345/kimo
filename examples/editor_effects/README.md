# Ten Effects

Run `python examples/editor_effects/make_shots.py` from the repository root with FFmpeg on PATH. It creates five short clips from the checked-in KIMO demo images, one at a time. Open [Ten Effects.kimo](<Ten Effects.kimo>) in KIMO. The timeline has a marker every two seconds.

The [effect guide](../../docs/editor-effects.md) covers the ten graphs and their controls. To use the Windows launchers, copy the two CMD files into a KIMO installation containing the CLI, desktop editor and MCP server. Build the installer with `cargo build --release --locked -p kimo-core --example editor_effects` and copy `target/release/examples/editor_effects.exe` beside the launchers as `Kimo Effects.exe`.

Generated videos, fonts and compiled programs stay outside version control.
