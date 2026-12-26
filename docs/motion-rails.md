# Motion rails for layers and cameras

`set_motion_rail_3d` writes an editable position key at each waypoint on three existing engine properties. A clip uses `x`, `y`, `pos_z` and clip-local seconds; passing `camera: true` instead of `clip_id` writes `cam_x`, `cam_y`, `cam_z` in timeline seconds. Units are canvas pixels; the default camera looks toward positive Z. A clip rail also enables persistent 3D layer projection, so the camera remains active at zero depth and tilt. This is a translation rail. It does not aim a camera or rotate a layer, and waypoint timing is not an arc-length or constant-speed guarantee.

Example engine arguments for a camera push that passes a waypoint at exactly 1.25 seconds and stops at 4 seconds:

```json
{
  "camera": true,
  "interpolation": "monotone",
  "stop_ends": true,
  "waypoints": [
    {"t": 0, "x": 0, "y": 0, "z": 0},
    {"t": 1.25, "x": 50, "y": -18, "z": 95},
    {"t": 4, "x": 160, "y": 8, "z": 135}
  ]
}
```

- **Monotone** (default) generates two editable time/value handles per interior axis key. Incoming and outgoing velocities agree at every interior waypoint, including unequal waypoint intervals. Each coordinate stays within that segment's endpoint values. At an axis reversal or plateau its velocity is zero; this is a componentwise constraint, not a collision guarantee. Enable `stop_ends` for zero endpoint velocity.
- **Linear** makes straight segments at the authored times with velocity changes at the waypoints. It does not accept `stop_ends`.
- Times must be finite, nonnegative, increasing by more than one microsecond; supply 2 to 16,384 points. The engine holds the first/last values outside the keyed interval.
- This replaces the three position curves in one undoable operation, not the rotation, scale, or other properties. Existing animated position curves require `replace: true`. An active 2D motion path or live position link/script must be removed separately. To inspect, sample the position properties with `sample_property`; adjust their individual curves with the existing keyframe tools. No new project-file format or renderer is needed.
- Scope: the camera rail drives the project camera on render paths that consume that camera. It does not transform ordinary 2D-only content. The clip rail positions a composited layer, not an independent mesh inside a user-authored 3D scene.

Tests: `cargo test --locked -p kimo-core --test motion_rail_3d` checks knot values, overshoot, velocity continuity, real projected pixels, matching camera movement, project round-trip, undo and atomic validation.

## Persistent camera-projected layers

`set_layer_dimension` takes `clip_id` and `mode`:

- `3d`: the layer always participates in perspective projection, including at zero tilt/depth. A moving camera now affects a flat card at exactly Z=0, and a depth curve that crosses zero does not pop out of perspective.
- `2d`: ignores tilt/depth for the layer projection while retaining all their animation for later use.
- `auto`: restore the previous instantaneous non-zero tilt or depth behavior; this remains the default for existing clips/files.

This classification is used in the main render and adaptive screen-occluder matte path. Camera tracking placements and authored layer rails select explicit 3D so that the placed card stays camera-relative. Classification does not change coordinate inheritance, camera rendering inside a true 3D scene source, or guarantee temporal motion blur on depth-composited layers. The regression includes the real renderer's previously discontinuous Z=0 sample.
