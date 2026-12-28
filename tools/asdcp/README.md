# Optional, local AS-DCP sound-track bridge

This is Kimo's narrowly scoped C++ wrapper over the official CineCert
AS-DCP Lib, not an external music-generation model. No SDK binary or
source is bundled or automatically fetched by Kimo. The verified source
revision is release `rel_2_13_2` / commit
`d53aac87d1e52d71bbc47631911e75e01e6ad328`.
The complete upstream license is retained in
[`LICENSE.asdcplib.txt`](LICENSE.asdcplib.txt).

A verified Linux reference build used a locally checked-out, unmodified
[official CineCert repository](https://github.com/cinecert/asdcplib),
CMake, GNU C++ 14, and OpenSSL 3. The SDK contains a larger library;
build just the required static targets and optional official independent
validation CLIs:

```sh
git clone --branch rel_2_13_2 https://github.com/cinecert/asdcplib.git asdcplib
git -C asdcplib rev-parse HEAD
# Review that the commit is exactly d53aac87d1e52d71bbc47631911e75e01e6ad328.
cmake -S asdcplib -B asdcplib/build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DWITHOUT_XML=ON
cmake --build asdcplib/build --target asdcp-wrap asdcp-info asdcp-unwrap
cmake -S tools/asdcp -B asdcp-bridge-build -DCMAKE_BUILD_TYPE=Release \
  -DASDCP_SOURCE_DIR=/absolute/asdcplib -DASDCP_BUILD_DIR=/absolute/asdcplib/build
cmake --build asdcp-bridge-build --config Release
sha256sum asdcp-bridge-build/kimo_asdcp_sound
```

On Windows the bridge target is an .exe and uses the configured local
SDK/OpenSSL development libraries; the CMake target is supplied for
local builds but this proof does not establish Windows SDK compatibility.
For the actual binary you reviewed/built locally, set both
`KIMO_ASDCP_BRIDGE` (absolute executable path) and
`KIMO_ASDCP_BRIDGE_SHA256` (full lowercase digest) in the Kimo process
environment before running the cinema export. The engine copies only
that hash-verified local executable to its private stage, uses fixed
wrap/verify argument lists with no shell or caller-specified executable,
and refuses missing/mismatched configuration. Do not configure
untrusted downloaded executables or use Kimo to bypass system approvals.
The bridge receives only private staged raw PCM and MXF paths, and writes
no encryption, KDM, picture, subtitle, CPL, PKL or AssetMap.

The native engine independently validates actual SMPTE PCM essence KLV
and operational pattern/partition/index/descriptor/UUID/primer bytes,
rather than relying on the external library's success alone.

## Separate optional picture Track File adapter

`cmake --build asdcp-bridge-build --target kimo_asdcp_picture --config Release`
builds the independent plaintext SMPTE 2K/24 JPEG2000 picture adapter against
the same pinned CineCert library and license. Its own executable and full
reviewed SHA are supplied by `KIMO_ASDCP_PICTURE_BRIDGE` and
`KIMO_ASDCP_PICTURE_BRIDGE_SHA256`; it is not interchangeable with the sound
bridge. It verifies exact indexed codestreams and explicitly writes matching
XYZ12 picture descriptor and J2K subdescriptor layouts. Kimo separately
checks actual MXF KLV/index/codestreams and performs native color/quality
validation using a trusted configured FFmpeg installation. See
[`docs/verified-cinema-picture-track.md`](../../docs/verified-cinema-picture-track.md).
