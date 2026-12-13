//! Tool definitions, part 3 of 5: a verbatim slice of the registry table (order is preserved, see `build_registry`).
#![allow(unused_imports)]
use super::*;

pub(super) fn tools(eff_kinds: &[&str]) -> Vec<Command> {
    vec![
    Command { name: "set_camera", description: "Virtual 3D camera used by every layer that has rot_x/rot_y/pos_z. cam_x/cam_y/cam_z move the camera (cam_z>0 dollies in; pixels), cam_pan/cam_tilt/cam_roll rotate it (degrees), cam_fov is vertical field of view (default 50). Values are base values; keyframe with set_camera_keyframe. Default camera makes a z=0 layer map 1:1 to 2D.", mutates: true,
        schema: obj(vec![("cam_x", n("px")), ("cam_y", n("px")), ("cam_z", n("px, + = toward scene")), ("cam_pan", n("deg")), ("cam_tilt", n("deg")), ("cam_roll", n("deg")), ("cam_fov", n("deg 5..170"))], &[]),
        run: |ss, a| { for k in ["cam_x","cam_y","cam_z","cam_pan","cam_tilt","cam_roll","cam_fov"] { if a.get(k).map_or(false, |v| !v.is_null()) { num_arg(a, k)?; } if let Some(v) = a.get(k).and_then(|v| v.as_f64()) { if !v.is_finite() { return Err(format!("{k} must be finite")); } if k == "cam_fov" && !(5.0..=170.0).contains(&v) { return Err("cam_fov must be 5..170".into()); } ss.project.camera.entry(k.into()).or_insert(Prop::new(0.0)).base = v; } }
            Ok(json!(ss.project.camera.iter().map(|(k, p)| (k.clone(), p.base)).collect::<std::collections::BTreeMap<_,_>>())) } },
    Command { name: "set_camera_keyframe", description: "Keyframe a camera property (cam_x, cam_y, cam_z, cam_pan, cam_tilt, cam_roll, cam_fov) at TIMELINE time. Use for dollies, pans, orbits, rack zooms. ease: linear|in|out|in_out|hold, out_back/in_back/in_out_back, *_elastic, *_bounce, expo, quart, quint.", mutates: true,
        schema: obj(vec![("property", json!({"type":"string","enum":["cam_x","cam_y","cam_z","cam_pan","cam_tilt","cam_roll","cam_fov"]})), ("time", n("timeline seconds")), ("value", n("value")), ("ease", json!({"type":"string","enum":crate::keyframe::EASE_NAMES}))], &["property","time","value"]),
        run: |ss, a| { let k = str_arg(a, "property")?.to_string(); if !k.starts_with("cam_") { return Err("property must be a cam_* property".into()); } let t = num_arg(a, "time")?; let v = num_arg(a, "value")?; let e: crate::keyframe::Ease = serde_json::from_value(a.get("ease").cloned().unwrap_or(json!("linear"))).map_err(|e| e.to_string())?;
            ss.project.camera.entry(k).or_insert(Prop::new(0.0)).set_key(t, v, e); Ok(json!({"ok":true})) } },
    Command { name: "add_shard_burst", description: "Add a 3D glass shard burst: hundreds of translucent faceted shards flying through the project camera's view. 3D glass shard burst: hundreds of thick translucent faceted shards flying in 3D, seen through the project camera (use set_camera_keyframe cam_z for a fly-through). Fields in config: material legacy/glass/concrete/metal (legacy default, opt-in distinct shading), size_bias (0.125..8, default 1 log-uniform, 2.8 favors fine chips), size_scale (0.01..4, default 1; free bursts only, also used by physics), env_reflection (0..1 default 0 exact identity, world-space analytic sky/ground, alpha unchanged), env_roughness (0..1 softbox width), shutter_deg (motion-blur shutter angle, default 180, 0 = off) and blur_samples (temporal samples, default 4/8; 16-32 removes the stepped ghost copies of fast shards, cost linear in samples), count, glass 0..1 (soft translucent glass: wider softer edges, tinted rims instead of white outlines, facet glints; 0 = old look), thickness [min,max] (shard thickness as a fraction of size, default [0.3,0.9]; thin e.g. [0.015,0.04] for glass facets), aspect [min,max] (shard width/height ratio, default [0.62,1.22]), origin [x,y,z px], speed, size_min/size_max px (heavy-tailed: many tiny, few big), drag, gravity, spin deg/s, tint rgb, light dir, brightness, dof (depth-of-field strength, 0=off), focus (view depth in px of the sharp plane), toward_camera 0..1 (bias shards toward the lens), spread_time (stagger births), fade_out s, dispersion (chromatic rim px), refract (px scale of the screen-space bend of the canvas behind transmissive glass shards), refract_dispersion (0..1, default 0 = unchanged: bends R, G, B by (1-d, 1, 1+d) times the offset, so blue bends most), seed. Time sub-sampled motion blur is built in. Best on dark backgrounds or additive blend.", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("start", n("s")), ("duration", n("s")), ("config", json!({"type":"object","description":"ShardBurst fields"}))], &["track_id","start","duration"]),
        run: |ss, a| { let tid = str_arg(a, "track_id")?.to_string(); let cfg = a.get("config").cloned().unwrap_or(json!({})); let e: crate::shards::ShardBurst = serde_json::from_value(cfg).map_err(|e| format!("bad shard config: {e}"))?;
            if e.count > 5000 { return Err("count must be <= 5000".into()); } if e.size_min <= 0.0 || e.size_max < e.size_min { return Err("need 0 < size_min <= size_max".into()); }
            let id = ss.project.gen_id("clip"); let c = Clip { id: id.clone(), source: Source::ShardBurst(e), start: num_arg(a, "start")?, duration: num_arg(a, "duration")?, in_point: 0.0, speed: 1.0, speed_curve: None, time_remap: None, speed_blend: Default::default(), props: default_props(), grade_graph: None, effects: vec![], blend: "normal".into(), mask: None, time_mode: TimeMode::Normal, corners: None, audio: Audio::default(), motion_blur: 0.0, echo: None, motion_path: None, posterize_fps: 0.0, text_fx: None, parent: None, inherit: Default::default(), name: None, role: None, tags: vec![], transition_in: None };
            ss.project.tracks.iter_mut().find(|t| t.id == tid).ok_or("no such track")?.clips.push(std::sync::Arc::new(c)); Ok(json!({"clip_id":id})) } },
    Command { name: "add_scene3d", description: "Add a real 3D scene layer with z-buffered geometry, lights and PBR-style materials, seen through the project camera. Add a real 3D scene layer: z-buffered geometry (box, rounded box, cylinder, capsule, sphere, plane, null) with parenting, keyframed transforms, PBR-style materials, directional/point/ambient lights, supersampling and depth of field, seen through the project camera.", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("start", n("s")), ("duration", n("s")), ("config", json!({"type":"object","description":"Scene3D. UNITS ARE PIXELS at depth 0: in a 1920x1080 project a 400-unit cube at pos [0,0,0] fills about 400 px. Axes: +x right, +y DOWN, +z away from the camera; the frame centre is [0,0,0]; rotations in degrees. \
objects[{kind box|rbox|cylinder|capsule|sphere|plane|null|mesh, size [x,y,z] px (sphere: size[0] is the radius; cylinder/capsule: [radius, height]; plane: [width, -, depth], faces up), round (rbox corner radius px, a number), pos, rot, scale, parent (index), keys[{t (s from clip start), pos, rot, scale}] (smooth in and out), color (\"#rrggbb\" or [r,g,b] 0..1), rough 0..1, metal 0..1, emissive, opacity, flat, catcher (true: invisible surface that only shows the shadows falling on it, to ground objects on footage)}], \
lights[{kind directional|point, dir [x,y,z] (the way the light travels: [0.45,0.8,0.55] comes from the upper left, in front) | pos, color, intensity}], ambient, \
look: studio (default for new scenes: linear-light PBR like three.js MeshStandardMaterial, a soft studio environment for reflections and fill, filmic tone mapping, soft shadows) or basic (the older look), env (environment strength, default 1), tonemap neutral|aces|none, exposure (stops), shadows (default true), shadow_soft (soft edge width in px, default 2% of the objects' size), ao (default 0.4), dof, focus, ssaa (supersampling 1-4, default 2), \
shutter_deg (motion blur shutter angle, default 0 = off; animated objects/camera and moving keyframed transforms blur -- each sample re-poses the whole scene), blur_samples (instants averaged across the shutter, default 8 when shutter_deg > 0, clamped 2..32). With no lights given a key light from the upper left is added. Hex colours, a single number for size/scale and three.js names (roughness, metalness, position, rotation) are accepted."}))], &["track_id","start","duration"]),
        run: |ss, a| { let tid = str_arg(a, "track_id")?.to_string(); let cfg = a.get("config").cloned().unwrap_or(json!({}));
            let (cfg, mut warnings) = crate::scene3d::prepare_config(cfg)?; let e: crate::scene3d::Scene3D = serde_json::from_value(cfg).map_err(|e| format!("bad scene config: {e}"))?;
            if e.objects.len() > 500 || e.lights.len() > 16 { return Err("too many objects (max 500) or lights (max 16)".into()); }
            let start = num_arg(a, "start")?; warnings.extend(crate::scene3d::framing_warnings(&e, &crate::three_d::Camera::from_props(&ss.project.camera, start), ss.project.width as usize, ss.project.height as usize));
            let id = ss.project.gen_id("clip"); let c = Clip { id: id.clone(), source: Source::Scene3D(e), start: num_arg(a, "start")?, duration: num_arg(a, "duration")?, in_point: 0.0, speed: 1.0, speed_curve: None, time_remap: None, speed_blend: Default::default(), props: default_props(), grade_graph: None, effects: vec![], blend: "normal".into(), mask: None, time_mode: TimeMode::Normal, corners: None, audio: Audio::default(), motion_blur: 0.0, echo: None, motion_path: None, posterize_fps: 0.0, text_fx: None, parent: None, inherit: Default::default(), name: None, role: None, tags: vec![], transition_in: None };
            ss.project.tracks.iter_mut().find(|t| t.id == tid).ok_or("no such track")?.clips.push(std::sync::Arc::new(c));
            let mut r = json!({"clip_id":id}); if !warnings.is_empty() { r["warnings"] = json!(warnings); } Ok(r) } },
    Command { name: "list_fonts", description: "List bundled/system font families usable as the `font` of text clips (pass the name, or a file path). Variable fonts accept weight via set_text_weight (100-900).", mutates: false, schema: obj(vec![], &[]),
        run: |_, _| Ok(json!(crate::text::all_fonts().iter().map(|(n, _)| n.clone()).collect::<Vec<_>>())) },
    Command { name: "set_text_weight", description: "Set font weight (100-900) for variable fonts, uppercase, skew and line-mask reveal on a text clip.", mutates: true,
        schema: obj(vec![("clip_id", s("text clip")), ("weight", n("100..900")), ("uppercase", json!({"type":"boolean"})), ("skew", n("italic skew, 0..0.4")), ("line_mask", json!({"type":"boolean","description":"clip glyphs to their line box so line animators reveal from a mask"}))], &["clip_id"]),
        run: |ss, a| { let c = clip(&mut ss.project, a)?; let fx = c.text_fx.get_or_insert_with(TextFx::default); if a.get("weight").is_some() { fx.weight = opt_num(a, "weight", 400.0); } if let Some(u) = a.get("uppercase").and_then(|v| v.as_bool()) { fx.uppercase = u; } if a.get("skew").is_some() { fx.italic_skew = opt_num(a, "skew", 0.0); } if let Some(m) = a.get("line_mask").and_then(|v| v.as_bool()) { fx.line_mask = m; } Ok(json!({"ok":true})) } },
    Command { name: "set_time_mode", description: "Time remap: mode normal | reverse | freeze (hold the frame at clip-local time `at`).", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("mode", json!({"type":"string","enum":["normal","reverse","freeze"]})), ("at", n("freeze time, clip-local seconds"))], &["clip_id","mode"]),
        run: |ss, a| { let m = match str_arg(a, "mode")? { "normal" => TimeMode::Normal, "reverse" => TimeMode::Reverse, "freeze" => TimeMode::Freeze { at: opt_num(a, "at", 0.0) }, o => return Err(format!("bad mode {o}")) }; clip(&mut ss.project, a)?.time_mode = m; Ok(json!({"ok":true})) } },
    Command { name: "freeze_frame", description: "Freeze the WHOLE clip on the frame it shows at timeline time `at` (the clip holds that frame from its first to its last second; nothing is split). `at` must lie inside the clip. Works on any clip, not only media. With hold_from_here=true the clip is split at `at` instead: the first part plays normally and the second part holds its first frame (one undo step; needs a normal-speed-direction clip and `at` strictly inside it; returns right_clip_id).", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("at", n("timeline seconds")), ("hold_from_here", json!({"type":"boolean","description":"split at `at` and freeze only the second part, default false"}))], &["clip_id","at"]),
        run: |ss, a| { let at = num_arg(a, "at")?; let hold = a.get("hold_from_here").and_then(|v| v.as_bool()).unwrap_or(false);
            { let c = clip(&mut ss.project, a)?; if !at.is_finite() || at < c.start - 1e-9 || at > c.start + c.duration + 1e-9 { return Err(format!("at {at} is outside the clip ({}..{})", c.start, c.start + c.duration)); }
              if !hold { c.time_mode = TimeMode::Freeze { at: (at - c.start).max(0.0) }; return Ok(json!({"ok":true})); }
              if c.time_remap.is_some() { return Err("hold_from_here: clip has a time remap; add a hold key instead".into()); }
              if !matches!(c.time_mode, TimeMode::Normal) { return Err("hold_from_here needs a clip with normal time mode".into()); }
              if at <= c.start + 1e-9 || at >= c.start + c.duration - 1e-9 { return Err("hold_from_here: `at` must be strictly inside the clip".into()); } }
            let id = str_arg(a, "clip_id")?.to_string(); let nid = ss.project.gen_id("clip");
            let tr = ss.project.tracks.iter_mut().find(|t| t.clips.iter().any(|c| c.id == id)).ok_or("no such clip")?;
            let c = tr.clips.iter_mut().find(|c| c.id == id).map(|c| std::sync::Arc::make_mut(c)).unwrap();
            let mut r = crate::edit::cut(c, at, nid.clone()); r.time_mode = TimeMode::Freeze { at: 0.0 }; tr.clips.push(std::sync::Arc::new(r)); ss.project.grade_scopes.copy_binding(&id, &nid); Ok(json!({"ok":true,"right_clip_id":nid})) } },
    Command { name: "set_corner_pin", description: "Perspective corner pin: pixel offsets of the 4 corners [[dx,dy] x4: top-left, top-right, bottom-right, bottom-left] from their normal positions. Pass null/empty to clear.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("corners", json!({"type":"array","items":{"type":"array","items":{"type":"number"}}}))], &["clip_id"]),
        run: |ss, a| { let cs = a.get("corners").and_then(|v| v.as_array()); let c = clip(&mut ss.project, a)?; match cs { Some(v) if v.len() == 4 => { let mut o = [[0.0; 2]; 4]; for (i, p) in v.iter().enumerate() { let p = p.as_array().ok_or("corner must be [dx,dy]")?; o[i] = [p.get(0).and_then(|x| x.as_f64()).unwrap_or(0.0), p.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0)]; } c.corners = Some(o); } _ => c.corners = None } Ok(json!({"ok":true})) } },
    Command { name: "move_clip", description: "Move a clip to a new timeline start time, optionally onto another track (track_id). A clip that changes track keeps everything (effects, keyframes, masks, grade) except its transition_in, which belonged to its old neighbour.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("start", n("seconds, >= 0")), ("track_id", s("optional destination track; default the clip's own track"))], &["clip_id","start"]),
        run: |ss, a| { let st = num_arg(a, "start")?; if !st.is_finite() || !(0.0..=1.0e6).contains(&st) { return Err("start must be a finite time from 0 to 1e6 seconds".into()); }
            let id = str_arg(a, "clip_id")?.to_string();
            if let Some(t) = a.get("track_id").and_then(|v| v.as_str()) {
                let dst = ss.project.tracks.iter().position(|x| x.id == t).ok_or_else(|| format!("no track '{t}'"))?;
                let (ti, ci) = ss.project.tracks.iter().enumerate().find_map(|(ti, tr)| tr.clips.iter().position(|c| c.id == id).map(|ci| (ti, ci))).ok_or_else(|| format!("no clip '{id}'"))?;
                if ti != dst { let mut c = ss.project.tracks[ti].clips.remove(ci); { let m = std::sync::Arc::make_mut(&mut c); m.start = st; m.transition_in = None; } ss.project.tracks[dst].clips.push(c); return Ok(json!({"ok":true,"track_id":t})); }
            }
            clip(&mut ss.project, a)?.start = st; Ok(json!({"ok":true})) } },
    Command { name: "trim_clip", description: "Set a clip's source in-point and/or duration.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("in_point", n("seconds")), ("duration", n("seconds"))], &["clip_id"]),
        run: |ss, a| { let ip = if a.get("in_point").map_or(false, |v| !v.is_null()) { Some(num_arg(a, "in_point")?) } else { None }; let du = if a.get("duration").map_or(false, |v| !v.is_null()) { Some(num_arg(a, "duration")?) } else { None }; if let Some(v) = ip { if !v.is_finite() || v < 0.0 { return Err("in_point must be a finite time >= 0".into()); } } if let Some(v) = du { if !v.is_finite() || v <= 0.0 || v > 1.0e6 { return Err("duration must be > 0 and at most 1e6 seconds".into()); } } let c = clip(&mut ss.project, a)?; if let Some(v) = ip { c.in_point = v; } if let Some(v) = du { c.duration = v; } Ok(json!({"in_point":c.in_point,"duration":c.duration})) } },
    Command { name: "replace_clip_media", description: "Replace footage: swap a media clip's source asset. The clip keeps its position, duration, in_point (unless a new one is given), effects, keyframes, mask and every other property -- only which file it decodes changes. When the new file's length differs, the result says so (`length_note`); pass `length: \"match\"` to size the clip to the new file (from in_point to its end), or `length: \"keep\"` (default) to keep the clip's duration. Only applies to a clip whose source is media (`source_type: \"media\"` on add_clip); use import_media first to get the new asset_id.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("asset_id", s("the already-imported asset to point this clip at")), ("in_point", n("optional: new source in-point, seconds; omitted keeps the current in_point")), ("length", s("keep (default: the clip keeps its duration) | match (the clip runs to the end of the new file)"))], &["clip_id","asset_id"]),
        run: |ss, a| { let new_asset = str_arg(a, "asset_id")?.to_string();
            if !ss.project.assets.contains_key(&new_asset) { return Err(format!("no such asset '{new_asset}'; import it first with import_media")); }
            let new_ip = if a.get("in_point").map_or(false, |v| !v.is_null()) { let v = num_arg(a, "in_point")?; if !v.is_finite() || v < 0.0 { return Err("in_point must be a finite time >= 0".into()); } Some(v) } else { None };
            let mode = a.get("length").and_then(|v| v.as_str()).unwrap_or("keep").to_string();
            if mode != "keep" && mode != "match" { return Err(format!("length must be keep or match, not {mode:?}")); }
            let new_len = ss.project.assets.get(&new_asset).map(|x| x.duration).unwrap_or(0.0);
            let old_len = match clip(&mut ss.project, a)?.source { Source::Media { ref asset } => asset.clone(), ref other => return Err(format!("replace_clip_media only applies to a media clip; this clip's source is {other:?}")) };
            let old_len = ss.project.assets.get(&old_len).map(|x| x.duration).unwrap_or(0.0);
            let c = clip(&mut ss.project, a)?;
            c.source = Source::Media { asset: new_asset.clone() };
            if let Some(v) = new_ip { c.in_point = v; }
            let speed = if c.speed.is_finite() && c.speed > 0.0 { c.speed } else { 1.0 };
            // what the new file can fill from in_point, in timeline seconds (0 = unknown length, e.g. a still)
            let fits = if new_len > 0.0 { ((new_len - c.in_point) / speed).max(0.0) } else { 0.0 };
            let before = c.duration;
            if mode == "match" && fits > 0.0 { c.duration = fits; }
            let mut out = json!({"clip_id": c.id, "asset_id": new_asset, "in_point": c.in_point, "duration": c.duration, "old_file_s": old_len, "new_file_s": new_len});
            if new_len > 0.0 && (new_len - old_len).abs() > 0.5 / 30.0 {
                out["length_note"] = json!(if mode == "match" {
                    format!("the new file is {new_len:.2} s (the old one was {old_len:.2} s); the clip now runs {:.2} s (was {before:.2} s)", c.duration)
                } else if fits + 1e-6 < c.duration {
                    format!("the new file is {new_len:.2} s, shorter than this {:.2} s clip needs from in_point {:.2}: the last {:.2} s would have no picture. Call again with length: \"match\" to end the clip with the file", c.duration, c.in_point, c.duration - fits)
                } else {
                    format!("the new file is {new_len:.2} s (the old one was {old_len:.2} s); the clip kept its {:.2} s, so {:.2} s of the new file is not used. Call again with length: \"match\" to use all of it", c.duration, fits - c.duration)
                });
            }
            Ok(out) } },
    Command { name: "split_clip", description: "Split a clip at a timeline time into two clips. Returns the new right-hand clip id.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("at", n("timeline seconds"))], &["clip_id","at"]),
        run: |ss, a| { let at = num_arg(a, "at")?; let id = str_arg(a, "clip_id")?.to_string(); let nid = ss.project.gen_id("clip");
            let tr = ss.project.tracks.iter_mut().find(|t| t.clips.iter().any(|c| c.id == id)).ok_or("no such clip")?;
            let c = tr.clips.iter_mut().find(|c| c.id == id).map(|c| std::sync::Arc::make_mut(c)).unwrap();
            if at <= c.start || at >= c.start + c.duration { return Err("split point outside clip".into()); }
            let r = crate::edit::cut(c, at, nid.clone()); tr.clips.push(std::sync::Arc::new(r)); ss.project.grade_scopes.copy_binding(&id,&nid); Ok(json!({"right_clip_id":nid})) } },
    Command { name: "delete_clip", description: "Delete a clip.", mutates: true,
        schema: obj(vec![("clip_id", s("clip"))], &["clip_id"]),
        run: |ss, a| { let id = str_arg(a, "clip_id")?; let mut found = false; for t in ss.project.tracks.iter_mut() { let l = t.clips.len(); t.clips.retain(|c| c.id != id); found |= t.clips.len() != l; } if found { Ok(json!({"ok":true})) } else { Err("no such clip".into()) } } },
    Command { name: "set_speed", description: "Set constant playback speed (0.1..100). Duration on the timeline is unchanged; source consumed = duration*speed.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("speed", n("multiplier"))], &["clip_id","speed"]),
        run: |ss, a| { let v = num_arg(a, "speed")?; if !(0.1..=100.0).contains(&v) { return Err("speed must be 0.1..100".into()); } clip(&mut ss.project, a)?.speed = v; Ok(json!({"ok":true})) } },
    Command { name: "set_property", description: "Set a base transform property: opacity, position, scale, rotation and the 3D rotations and depth. Set a base transform property: opacity (0..1), x, y (pixels), scale, rotation (degrees, = rot_z), 3D: rot_x, rot_y (degrees), pos_z (pixels, +z away from camera; any non-zero 3D prop makes the layer a perspective plane seen through the project camera), backface (1 = visible from behind). Shapes: fill_alpha and stroke_alpha (0..1) are separate from opacity and compose with it (layer opacity x fill/stroke alpha).", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("property", json!({"type":"string","enum":["opacity","x","y","scale","rotation","rot_x","rot_y","pos_z","backface","fill_alpha","stroke_alpha"]})), ("value", n("value"))], &["clip_id","property","value"]),
        run: |ss, a| { if a.get("time").map_or(false, |v| !v.is_null()) { return Err("set_property sets the static value and has no time; use set_keyframe with time to animate".into()); } let k = str_arg(a, "property")?.to_string(); let v = num_arg(a, "value")?;
            if let Some(tool) = match k.as_str() { "speed" | "playback_speed" | "rate" => Some("set_speed"), "start" | "position" | "time" => Some("move_clip"), "duration" | "in_point" | "out_point" | "trim" => Some("trim_clip"), _ => None } { return Err(format!("'{k}' is a structural clip field, not a transform property: set_property would only create an inert generic prop. Use {tool} instead.")); }
            const KNOWN: &[&str] = &["opacity", "x", "y", "scale", "rotation", "rot_x", "rot_y", "pos_z", "backface", "fill_alpha", "stroke_alpha", "flow_blur", "flow_quality", "pin_gain", "reveal", "path", "fit", "input_transfer", "input_gamut"];
            if !KNOWN.contains(&k.as_str()) { return Err(format!("unknown property '{k}': nothing reads it, so it would silently do nothing. Valid: opacity, x, y, scale, rotation, rot_x, rot_y, pos_z, backface, fill_alpha, stroke_alpha. For crop use add_effect/crop tools; for effect params use set_effect_param.")); }
            let c = clip(&mut ss.project, a)?; c.props.entry(k).or_insert(Prop::new(0.0)).base = v; Ok(json!({"ok":true})) } },
    Command { name: "set_keyframe", description: "Keyframe a transform property or an effect param (effect_id + property = param name) at clip-local time. ease: linear|in|out|in_out|hold, out_back/in_back/in_out_back, *_elastic, *_bounce, expo, quart, quint.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("property", s("opacity|x|y|scale|rotation or effect param")), ("effect_id", s("optional: target an effect")), ("time", n("clip-local seconds")), ("value", n("value")), ("ease", json!({"type":"string","enum":crate::keyframe::EASE_NAMES}))], &["clip_id","property","time","value"]),
        run: |ss, a| { let k = str_arg(a, "property")?.to_string(); let t = num_arg(a, "time")?; let v = num_arg(a, "value")?;
            let e: Ease = serde_json::from_value(a.get("ease").cloned().unwrap_or(json!("linear"))).map_err(|e| e.to_string())?;
            let eid = a.get("effect_id").and_then(|v| v.as_str()).map(String::from);
            if eid.is_none() && !matches!(k.as_str(), "opacity" | "x" | "y" | "scale" | "rotation" | "rot_x" | "rot_y" | "pos_z" | "backface" | "fill_alpha" | "stroke_alpha" | "gradient_angle" | "flow_blur" | "flow_quality" | "pin_gain" | "reveal" | "path") { return Err(format!("unknown clip property '{k}': nothing reads it. Valid: opacity, x, y, scale, rotation, rot_x, rot_y, pos_z, backface, fill_alpha, stroke_alpha. To keyframe an effect param pass effect_id.")); }
            let c = clip(&mut ss.project, a)?;
            let pr = match eid { Some(id) => c.effects.iter_mut().find(|x| x.id == id).ok_or("no such effect")?.params.entry(k).or_insert(Prop::new(v)), None => c.props.entry(k).or_insert(Prop::new(v)) };
            pr.set_key(t, v, e); Ok(json!({"keys":pr.keys.len()})) } },
    Command { name: "list_effects", description: "List all available effects with parameters and defaults.", mutates: false,
        schema: obj(vec![], &[]),
        run: |_, _| Ok(json!(CATALOG.iter().chain(CATALOG2.iter()).chain(catalog3().iter()).map(|(k, d, ps)| json!({"kind":k,"description":d,"params":ps.iter().map(|(n,dv,dd)| json!({"name":n,"default":dv,"description":dd})).collect::<Vec<_>>()})).collect::<Vec<_>>())) },
    Command { name: "add_effect", description: "Add an effect to a clip (see list_effects). params is {name: number}. Effects run in order.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("kind", json!({"type":"string","enum":eff_kinds})), ("params", json!({"type":"object","additionalProperties":{"type":"number"}})), ("strings", json!({"type":"object","additionalProperties":{"type":"string"},"description":"string params, e.g. lut: {path:\"/x.cube\"}"}))], &["clip_id","kind"]),
        run: |ss, a| { let kind = str_arg(a, "kind")?.to_string(); let Some(cat) = CATALOG.iter().chain(CATALOG2.iter()).chain(catalog3().iter()).find(|c| c.0 == kind) else { return Err(format!("unknown effect '{kind}'")); };
            // A key the effect does not read used to be stored and ignored in silence (chroma_key strings {"screen":"green"} -> ok, nothing keyed;
            // a params typo never read). Both are refused, naming the tool, the effect and the key (task brief item b, Naman m:abe1df3d).
            if let Some(o) = a.get("params").and_then(|v| v.as_object()) { for k in o.keys() { if !cat.2.iter().any(|p| p.0 == k.as_str()) {
                let valid: Vec<&str> = cat.2.iter().map(|p| p.0).collect(); return Err(format!("add_effect: unknown param '{k}' for effect '{kind}': nothing reads it, so it would silently do nothing. Valid params: {}", if valid.is_empty() { "(none)".to_string() } else { valid.join(", ") })); } } }
            if let Some(o) = a.get("strings").and_then(|v| v.as_object()) { for k in o.keys() { if !crate::effects::STRING_KEYS.contains(&k.as_str()) && !crate::ec_bridge::string_keys(&kind).iter().any(|x| x == k) {
                return Err(format!("add_effect: unknown strings key '{k}' for effect '{kind}': no effect reads it, so it would silently do nothing. String keys effects read: {}", crate::effects::STRING_KEYS.join(", "))); } } }
            let eid = ss.project.gen_id("fx"); let mut params = std::collections::BTreeMap::new();
            let mut strings = std::collections::BTreeMap::new();
            if let Some(o) = a.get("strings").and_then(|v| v.as_object()) { for (k, v) in o { strings.insert(k.clone(), v.as_str().unwrap_or("").to_string()); } }
            if let Some(o) = a.get("params").and_then(|v| v.as_object()) { for (k, v) in o { params.insert(k.clone(), Prop::new(v.as_f64().ok_or("param must be number")?)); } }
            clip(&mut ss.project, a)?.effects.push(Effect { id: eid.clone(), kind, params, strings }); Ok(json!({"effect_id":eid})) } },
    Command { name: "set_effect_param", description: "Set a base effect parameter value.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("effect_id", s("effect")), ("param", s("name")), ("value", n("value"))], &["clip_id","effect_id","param","value"]),
        run: |ss, a| { let eid = str_arg(a, "effect_id")?.to_string(); let k = str_arg(a, "param")?.to_string(); let v = num_arg(a, "value")?;
            let e = clip(&mut ss.project, a)?.effects.iter_mut().find(|x| x.id == eid).ok_or("no such effect")?;
            let known = CATALOG.iter().chain(CATALOG2.iter()).chain(catalog3().iter()).find(|c| c.0 == e.kind).map(|c| c.2.iter().map(|p| p.0).collect::<Vec<_>>());
            let warn = match known { Some(ps) if !ps.contains(&k.as_str()) => Some(format!("'{k}' is not a listed parameter of {}: it is stored but may be ignored. Listed: {}", e.kind, ps.join(", "))), _ => None };
            e.params.entry(k).or_insert(Prop::new(v)).base = v; Ok(match warn { Some(w) => json!({"ok":true,"warning":w}), None => json!({"ok":true}) }) } },
    Command { name: "remove_effect", description: "Remove an effect from a clip.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("effect_id", s("effect"))], &["clip_id","effect_id"]),
        run: |ss, a| { let eid = str_arg(a, "effect_id")?.to_string(); let c = clip(&mut ss.project, a)?; let l = c.effects.len(); c.effects.retain(|x| x.id != eid); if c.effects.len() == l { Err("no such effect".into()) } else { Ok(json!({"ok":true})) } } },
    Command { name: "add_transition", description: "Transition INTO a clip over its first `duration` seconds. Works on clips cut back to back on one track: the incoming clip is lifted to the track above and the outgoing clip plays on under it (from its spare footage, else the incoming clip starts earlier); auto_ab:false turns that off. kinds: crossfade, wipe_left/right/up/down, diagonal, blinds, checker, iris, slide_left/right/up/down, zoom, spin, flash.", mutates: true,
        schema: obj(vec![("clip_id", s("incoming clip")), ("kind", json!({"type":"string","enum":crate::transitions::KINDS})), ("graph", json!({"type":"object","description":"For kind vfx_graph. Wire __from__ (underlay) and __to__ (finished incoming composite). Graph time is eased 0..1. Default is a linear-light mix. See vfx_graph_describe."})), ("duration", n("seconds")), ("ease", json!({"type":"string","enum":crate::transitions::EASES})), ("softness", n("edge softness 0..1, default 0.08")), ("angle", n("wipe/clock angle degrees")), ("color", col_schema("", false)), ("intensity", n("effect strength, default 1")), ("count", n("blinds/checker/noise scale")), ("seed", n("random seed")), ("auto_ab", json!({"type":"boolean","description":"default true: when the previous clip is on the same track, make the overlap automatically"}))], &["clip_id","kind","duration"]),
        run: |ss, a| { let k = str_arg(a, "kind")?.to_string(); let d = num_arg(a, "duration")?; let col = color(a, "color", [0.0; 3])?;
            let spec = if k == "vfx_graph" {
                if d <= 0. { return Err("graph transition duration must be positive".into()); }
                let graph = a.get("graph").cloned().unwrap_or_else(|| json!({
                    "nodes":[{"id":"fade","type":"mix","inputs":{"a":"__from__","b":"__to__"}}],"output":"fade"
                }));
                crate::vfx_graph::validate_transition(&graph)?;
                Some(TransitionSpec { graph: Some(graph), ..Default::default() })
            } else if a.get("graph").is_some() {
                return Err("graph requires kind vfx_graph".into());
            } else { None };
            let ab = if a.get("auto_ab").and_then(|v| v.as_bool()).unwrap_or(true) && d > 0.0 { let cid = str_arg(a, "clip_id")?.to_string(); crate::ext::ab_transition::prepare(ss, &cid, d)? } else { None };
            clip(&mut ss.project, a)?.transition_in = Some(Transition { kind: k, duration: d, ease: a.get("ease").and_then(|v| v.as_str()).unwrap_or("in_out").into(), softness: opt_num(a, "softness", 0.08), angle: opt_num(a, "angle", 0.0), color: col, intensity: opt_num(a, "intensity", 1.0), count: opt_num(a, "count", 10.0), seed: opt_num(a, "seed", 1.0) as u32, spec }); let mut out = json!({"ok":true}); if let Some(r) = ab { out["same_track"] = r; } Ok(out) } },
    Command { name: "set_blend", description: "AE blend modes (W3C math): normal add multiply screen overlay darken lighten difference *light dodge/burn HSL. linear_dodge clamped; use add for HDR.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("mode", json!({"type":"string","enum":crate::render::BLEND_MODES}))], &["clip_id","mode"]),
        run: |ss, a| { let m = str_arg(a, "mode")?.to_string(); clip(&mut ss.project, a)?.blend = m; Ok(json!({"ok":true})) } },
    Command { name: "get_project", description: "Return the full project JSON (tracks, clips, effects, keyframes).", mutates: false,
        schema: obj(vec![], &[]), run: |ss, _| serde_json::to_value(&ss.project).map_err(|e| e.to_string()) },
    ]
}
