# Standalone kimo engine on Windows

If you want the timeline editor, download **`kimo-setup-windows-x64.exe`**
from the [latest release](https://github.com/naman-sharma12345/kimo/releases/latest).
The desktop app includes the engine; use **Connections** to connect an agent.
You do not need the standalone engine installer as well.

Use this guide if you want just the MCP server for an external client.
Choose the versioned Windows engine installer
(`kimo-<version>-windows-x86_64-setup.exe`) or its portable ZIP from the same
release. The installer installs for the current user without administrator
access. If you use the ZIP, extract the whole folder and keep `bin` and
`fonts` together.

Install FFmpeg separately, as with the Linux package:

    winget install --id Gyan.FFmpeg --exact

Restart your MCP client after installing FFmpeg so it inherits the updated PATH.
Check `ffmpeg -version` and `ffprobe -version` in a new terminal.

Add this entry to your MCP client's configuration, replacing YOUR_USER with
your Windows username (or use the full path to your portable extraction):

```json
{
  "mcpServers": {
    "kimo": {
      "command": "C:\\Users\\YOUR_USER\\AppData\\Local\\Programs\\kimo\\bin\\kimo-mcp.exe"
    }
  }
}
```

Start with `kimo_search`, `kimo_describe`, or the grouped tools. Fonts are found
relative to the executable, so the client can start it from any directory.
Optional transcription needs `whisper` on PATH. Native OCIO is not bundled.

The installer is unsigned. Verify its SHA-256 against the checksum downloaded
from the matching `.sha256` file on the same GitHub release. Windows may show
a SmartScreen warning.

To uninstall, use Windows Settings > Apps > Installed apps > kimo.
