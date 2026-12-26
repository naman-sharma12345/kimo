# Film camera handoff (OpenUSD)

The `export_camera_usda` engine command publishes a new OpenUSD ASCII stage containing the project camera—including a camera solve once applied to the project—and the plate's raster settings. A downstream DCC can open that stage directly or reference its camera. Camera poses, focal length animation and shot frame numbering are preserved at authored sample times. No new runtime dependencies.

**Example**: hand off the first 100 project frames at 23.976 fps as shot frames 1001–1100; export four samples per frame and specify a physical scale (one Kimo pixel-world-unit is 1 mm).

```json
{
  "path": "shot_010_camera.usda",
  "meters_per_kimo_pixel": 0.001,
  "meters_per_unit": 0.01,
  "film_height_mm": 24,
  "start_frame": 0,
  "end_frame": 99,
  "frame_offset": 1001,
  "samples_per_frame": 4
}
```

- Authored `/Camera` is a standard perspective UsdGeomCamera, with `/Render/Settings` pointing to it and matching the project's resolution and square pixels. The output stage is Y-up.
- Authored timeCodesPerSecond and framesPerSecond use the actual project FPS. Samples are at project frame + offset, with inclusive integer end frame; the offset is a shot-number label, not a delay. The maximum is 100,000 samples.
- Kimo's world axes are X-right, Y-down, Z-forward. Its camera stores the optical eye a screen focal length behind the position control: `eye = (cam_x, cam_y, cam_z - focal_px)`. The exporter transforms the **eye**, not the position control, into Y-up, negative-forward-Z coordinates and multiplies by the explicit world-unit scale. Focal animation therefore preserves the engine's existing optical-eye trajectory, rather than silently assuming a stationary eye.
- Orientation uses a quaternion equivalent to changing the basis of the existing Y-X-Z camera rotation. Adjacent quaternion signs are aligned. Supported DCCs interpolate between exported samples; arbitrary subframe Euler/easing behavior is only exact at authored sample instants. Increase samples per frame (up to 16) if needed.
- Vertical film gate is explicitly chosen (default 24 mm). Horizontal film gate uses raster aspect; focal length is derived from the rendered vertical field of view. USD film/lens values are tenths of stage units, so conversion handles non-centimeter stages correctly. Near and far clipping (in Kimo world units) default to 0.1 and 1,000,000, respectively; customize for shot scale.
- Monocular camera solves have arbitrary scene scale. The command never invents meters or assumes pixels are millimeters. The caller supplies `meters_per_kimo_pixel`; camera solve scale can be anchored to measured geometry first.
- Files are staged and published without clobbering an existing destination; an existing file is an error. Project state is unchanged. The output is a camera handoff, **not** a complete USD scene importer/exporter. Distortion/undistortion maps, off-axis sensor offsets, plate assets, geometry, light rigs, renderer-specific passes and full cross-DCC production certification remain separate work.

Reference conventions: [OpenUSD Camera](https://openusd.org/release/api/class_usd_geom_camera.html), [Xformable](https://openusd.org/release/user_guides/schemas/usdGeom/Xformable.html), [Time and Animated Values](https://openusd.org/release/user_guides/time_and_animated_values.html), and [RenderSettingsBase](https://openusd.org/release/user_guides/schemas/usdRender/RenderSettingsBase.html).

## Verification

`cargo test --locked -p kimo-core --test camera_usd` exercises the actual engine dispatch, time sampling, real file publication, cancellation-safe no-clobber staging behavior (failure cleanup), and read-only state. For an independent OpenUSD interoperability check, install the official Python `usd-core` SDK in a separate test environment, then set `KIMO_OPENUSD_PYTHON` to that Python's executable. The same test reopens the actual USDA with Pixar's SDK and compares its camera's projected pixels against the real Kimo CamView across animated orientation, translation, FOV, non-centimeter units and fractional sample times. Without the opt-in environment variable, the external SDK check is explicitly not run.

## Import back from a DCC

The optional bridge reads an arbitrary **loaded rigid, centered, perspective** UsdGeomCamera (including composed parent transforms) using the official SDK and prints a normalized sample packet for the engine command `import_camera_samples`:

```sh
python tools/camera_usd_to_samples.py shot_010_camera.usda /Camera --meters-per-kimo-pixel 0.001 --start 1001 --end 1100 --samples-per-timecode 4 > camera_args.json
```

Pass the JSON object as the arguments to `import_camera_samples` via the CLI or MCP. The adapter handles Y-up or Z-up stages, authored world units (or explicit override), stage timeCode rate, and quaternion world transforms; the start timecode maps to timeline zero by default. `--timecode-offset` allows a different alignment. The tool rejects a non-rigid camera transform, off-axis aperture offsets or an orthographic lens instead of silently baking an invalid pinhole camera. Payloads are not automatically loaded.

The engine checks finite unit quaternions, strictly increasing sample times, film gate aspect against the square-pixel project, and the supported vertical FOV (5–170 degrees). It converts optical eye to Kimo's focal-plane position control, unwraps Euler angles including crossing gimbal lock, and writes seven curves together in one undoable edit. Existing project camera controls require explicit `replace:true` (bridge flag `--replace`). Rotation and projection are preserved at authored samples; between them Kimo uses its ordinary per-channel linear interpolation, so bake adequately dense samples. Near/far, lens distortion, asymmetric film gates, non-square pixels, orthographic cameras and complete USD scene data are not imported.

The optional SDK test now also imports the exact output of the bridge, compares 27 projected points on the reimported camera against its pre-export state, and reports maximum pixel error. A separate Rust regression tests an orientation trajectory crossing a 90-degree tilt, and verifies atomic import/undo and explicit replacement.
