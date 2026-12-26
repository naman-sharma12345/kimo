# Depth merge: Periapsis

Render a ring crossing in front of **and** behind the same planet in one shot. No hand-cut foreground/background ring masks or baked composite: two independent RGBA plates and two registered scalar depth maps feed Kimo. The sky is separate. The Kimo graph moves the ring and its depth map together, resolves occlusion at each pixel, blooms the result and moves the camera.

From the checkout, using Python with NumPy and Pillow, a Kimo binary built with this node and FFmpeg on PATH:

    python examples/depth_merge/orbital.py --out /tmp/periapsis --cli /path/to/kimo

Use an empty output directory. You can pass `--mcp /path/to/kimo-mcp` instead to run the same workflow through JSON-RPC. The script writes five **input plates**, the editable project, three PNG frames, and a 3-second 960×540/24 fps MP4. `--plates-only` authors the inputs but does **not** run Kimo or produce compositing evidence.

## Agent-facing graph contract

    {"id":"sorted","type":"depth_merge",
     "inputs":{"a":"planet","b":"rings","depth_a":"planet_z","depth_b":"rings_z"},
     "params":{"near":"dark","bias":0,"softness":0.008,"channel_a":"red","channel_b":"red","output":"composite"}}

Wire graph nodes directly or bind timeline clip IDs through the existing `input` nodes, `clip_inputs` and `hide_inputs` on `add_vfx_graph`. All four inputs must cover the same frame size and have registered coordinates. Use the **same depth units and encoding** for both maps. The node reads raw graph sample values, not gamma-decoded color. If media color management has already transformed an imported Z plate, the node cannot reconstruct the original data; supply matching data passes or pack depth in alpha.

* `near: dark` (default): smaller Z is closer. `bright` reverses the comparison. Finite depths may be negative or greater than one.
* `bias` is added to the signed ordering difference, in depth units. Positive always favors B. `softness` is the **full width** of a smoothstep band, also in depth units; zero makes a hard switch. Both accept ordinary Kimo keyframed Props.
* Each depth channel may be red (default), green, blue, alpha, or luma (weighted RGB). A non-finite sample or fully transparent RGB Z-map pixel counts as missing depth and sorts behind valid depth. With `alpha` as the depth channel, zero is valid. If both are missing, B wins. Equal valid depths favor B in hard mode, or split overlap evenly in soft mode.
* `output: order` emits opaque grayscale: white means B is nearer, black means A is nearer. This is a numeric diagnostic, not object coverage.
* Color is straight RGBA. The node blends the **two possible source-over results** by depth, only redistributing their overlapping coverage. A transparent near surface cannot punch a hole in a farther surface. An sRGB current-quality project mixes picture RGB in linear light; the legacy/natively-linear path uses working-space RGB directly. Float HDR is retained.

This is two-surface, screen-space compositing, **not** deep-EXR ingestion, depth estimation, geometry reconstruction, volumetric transparency or per-fragment 3D rendering. It cannot recover several depths collapsed into a single flat pixel.
