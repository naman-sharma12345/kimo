//! add_text3d: extruded 3D text with PBR materials and lights, seen through the project camera (a Scene3D layer). Each
//! letter is its own object (its outline triangulated for the front and back faces, side walls along the actual filled boundary),
//! pivoting on its own centre, so per-character 3D animation (flip in, rise, spin) works on top of the whole-word
//! transform.
use super::kit::*;

#[path = "text3d/tess.rs"]
mod tess;
use tess::{tessellate, P};
const MAX_TEXT_TRIANGLES: usize = 262_144;
const MAX_TEXT_GLYPHS: usize = 256;

fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let text = str_arg(a, "text")?.replace("\\n", "\n");
    if text.chars().count() > 1024 {
        return Err("limit_exceeded: extruded text input max1024 characters".into());
    }
    let font = a
        .get("font")
        .and_then(|v| v.as_str())
        .unwrap_or("Inter")
        .to_string();
    let (w, h) = (ss.project.width as f64, ss.project.height as f64);
    let size = opt_num(a, "size", h.min(w) * 0.16).clamp(8.0, 2000.0);
    let depth = opt_num(a, "depth", size * 0.22).clamp(0.0, size * 4.0);
    let weight = opt_num(a, "weight", 800.0);
    let mut fx = crate::model::TextFx::default();
    fx.weight = weight;
    let glyphs = crate::text::glyph_contours(
        &text,
        &font,
        size,
        opt_num(a, "letter_spacing", 0.0),
        weight,
        "center",
        w,
        h,
        Some(&fx),
    )?;
    if glyphs.is_empty() {
        return Err("the text has no visible glyphs".into());
    }
    if glyphs.len() > MAX_TEXT_GLYPHS {
        return Err("limit_exceeded: extruded text max256 visible glyphs".into());
    }
    let col = |k: &str, d: [f64; 3]| -> [f64; 3] {
        a.get(k)
            .and_then(|v| v.as_array())
            .filter(|v| v.len() == 3)
            .map(|v| {
                [
                    v[0].as_f64().unwrap_or(d[0]),
                    v[1].as_f64().unwrap_or(d[1]),
                    v[2].as_f64().unwrap_or(d[2]),
                ]
            })
            .unwrap_or(d)
    };
    let (color, side) = (
        col("color", [0.95, 0.95, 0.95]),
        col("side_color", [0.0; 3]),
    );
    let side = if a.get("side_color").is_some() {
        Some(side)
    } else {
        None
    };
    let (rough, metal) = (opt_num(a, "rough", 0.35), opt_num(a, "metal", 0.0));
    let (start, dur) = (opt_num(a, "start", 0.0), opt_num(a, "duration", 4.0));
    let anim = a.get("per_char").and_then(|v| v.as_str()).unwrap_or("none");
    if !["none", "flip", "rise", "spin", "drop"].contains(&anim) {
        return Err("per_char must be none|flip|rise|spin|drop".into());
    }
    let stagger = opt_num(a, "stagger", 0.05).max(0.0);
    let anim_len = opt_num(a, "anim_duration", 0.7).max(0.05);
    // object 0: a null that carries the whole word's transform; each letter is parented to it
    let mut objects = vec![
        json!({"kind": "null", "pos": a.get("pos").cloned().unwrap_or(json!([0, 0, 0])), "rot": a.get("rot").cloned().unwrap_or(json!([0, 0, 0])), "keys": a.get("keys").cloned().unwrap_or(json!([]))}),
    ];
    let mut ntri = 0usize;
    let mut work = 0usize;
    for (k, (ch, contours)) in glyphs.iter().enumerate() {
        let pts: Vec<P> = contours.iter().flatten().copied().collect();
        if pts.is_empty() {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &pts {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let (cx, cy, cz) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, depth / 2.0);
        // Keep glyph calculations local to the pivot, avoiding coordinate
        // cancellation on long lines. Nonzero winding of the actual font
        // contours determines disjoint cap triangles and outward boundaries.
        let local: Vec<Vec<P>> = contours
            .iter()
            .map(|c| c.iter().map(|p| [p[0] - cx, p[1] - cy]).collect())
            .collect();
        let tess = tessellate(&local).map_err(|e| {
            if e.starts_with("limit_exceeded:") {
                e
            } else {
                format!("glyph {ch:?}: {e}")
            }
        })?;
        work = work
            .checked_add(tess.workload)
            .ok_or("text tessellation workload overflow")?;
        let count = if depth > 0. {
            tess.faces.len() * 2 + tess.boundary.len() * 2
        } else {
            tess.faces.len()
        };
        ntri = ntri
            .checked_add(count)
            .ok_or("text mesh triangle overflow")?;
        let limits = crate::resource_limits::current();
        if ntri > MAX_TEXT_TRIANGLES
            || ntri as u64 > limits.max_samples
            || work as u64 > limits.max_samples
        {
            return Err(
                "limit_exceeded: extruded text mesh triangle or contour workload budget".into(),
            );
        }
        crate::resource_limits::reserve(count * 512).map_err(|e| format!("limit_exceeded: {e}"))?;
        let mut tris: Vec<[f64; 9]> =
            Vec::with_capacity(tess.faces.len() * if depth > 0. { 2 } else { 1 });
        let v3 = |p: P, z: f64| [p[0], p[1], z - cz];
        // Screen y points down: reverse the positive-winding cap on the
        // negative-Z face; the opposite cap keeps that winding.
        for t in tess.faces {
            let (a, b, c) = (v3(t[0], 0.), v3(t[1], 0.), v3(t[2], 0.));
            tris.push([a[0], a[1], a[2], c[0], c[1], c[2], b[0], b[1], b[2]]);
            if depth > 0. {
                let (a, b, c) = (v3(t[0], depth), v3(t[1], depth), v3(t[2], depth));
                tris.push([a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]]);
            }
        }
        let mut walls: Vec<[f64; 9]> = Vec::new();
        if depth > 0. {
            walls.reserve(tess.boundary.len() * 2);
            // Each boundary edge has actual filled region on its left.
            // This winding faces outward for both outer and hole walls, and
            // excludes interiors shared by overlapping glyph contours.
            for (p, q) in tess.boundary {
                let (a0, b0, a1, b1) = (v3(p, 0.), v3(q, 0.), v3(p, depth), v3(q, depth));
                walls.push([
                    a0[0], a0[1], a0[2], b0[0], b0[1], b0[2], b1[0], b1[1], b1[2],
                ]);
                walls.push([
                    a0[0], a0[1], a0[2], b1[0], b1[1], b1[2], a1[0], a1[1], a1[2],
                ]);
            }
        }
        let t0 = k as f64 * stagger;
        let keys = match anim {
            "flip" => {
                json!([{"t": t0, "rot": [-90, 0, 0]}, {"t": t0 + anim_len, "rot": [0, 0, 0]}])
            }
            "spin" => {
                json!([{"t": t0, "rot": [0, 180, 0]}, {"t": t0 + anim_len, "rot": [0, 0, 0]}])
            }
            "rise" => {
                json!([{"t": t0, "pos": [cx, cy + size * 0.6, 0.0]}, {"t": t0 + anim_len, "pos": [cx, cy, 0.0]}])
            }
            "drop" => {
                json!([{"t": t0, "pos": [cx, cy - size * 1.2, -size]}, {"t": t0 + anim_len, "pos": [cx, cy, 0.0]}])
            }
            _ => json!([]),
        };
        let base = json!({"kind": "mesh", "parent": 0, "pos": [cx, cy, 0.0], "color": color, "rough": rough, "metal": metal, "flat": false, "keys": keys});
        match side {
            Some(sc) => {
                let mut f = base.clone();
                f["tris"] = json!(tris);
                objects.push(f);
                let mut wv = base.clone();
                wv["tris"] = json!(walls);
                wv["color"] = json!(sc);
                objects.push(wv);
            }
            None => {
                let mut f = base.clone();
                let mut all = tris;
                all.extend(walls);
                f["tris"] = json!(all);
                objects.push(f);
            }
        }
        let _ = ch;
    }
    let lights = a.get("lights").cloned().unwrap_or(json!([{"kind": "directional", "dir": [-0.4, 0.5, 1.0], "color": [1.0, 0.97, 0.92], "intensity": 1.1}, {"kind": "directional", "dir": [0.6, -0.2, 0.8], "color": [0.6, 0.7, 0.9], "intensity": 0.45}]));
    let config = json!({"objects": objects, "lights": lights, "ambient": a.get("ambient").cloned().unwrap_or(json!([0.12, 0.12, 0.14])), "shadows": a.get("shadows").cloned().unwrap_or(json!(false))});
    let tid = match a.get("track_id").and_then(|v| v.as_str()) {
        Some(t) => t.to_string(),
        None => crate::commands::dispatch_nested(ss, "add_track", &json!({"name": "3D text"}))?
            ["track_id"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    };
    let mut r = crate::commands::dispatch_nested(
        ss,
        "add_scene3d",
        &json!({"track_id": tid, "start": start, "duration": dur, "config": config}),
    )?;
    r["letters"] = json!(glyphs.len());
    r["triangles"] = json!(ntri);
    r["track_id"] = json!(tid);
    Ok(r)
}

pub fn commands() -> Vec<Command> {
    vec![Command { name: "add_text3d", description: "Extrude text into a 3D mesh. Set depth, PBR material (color, rough, metal, optional side_color for the walls) and lights, seen through the project camera. Each letter is its own object, so per_char animates them in 3D (flip, rise, spin, drop; staggered); pos/rot/keys move the whole word (Scene3D keys {t, pos, rot, scale}).", mutates: true,
        schema: obj(vec![("text", s("the text")), ("track_id", s("track (default: a new one)")), ("start", n("seconds")), ("duration", n("seconds, default 4")), ("font", s("default Inter")), ("weight", n("variable-font weight, default 800")),
            ("size", n("type size px (default 16% of the short side)")), ("depth", n("extrusion depth px (default 22% of size)")), ("color", json!({"type":"array","items":{"type":"number"}})), ("side_color", json!({"type":"array","items":{"type":"number"},"description":"walls in another colour"})),
            ("rough", n("0..1, default 0.35")), ("metal", n("0..1, default 0")), ("per_char", json!({"type":"string","enum":["none","flip","rise","spin","drop"]})), ("stagger", n("seconds between letters, default 0.05")), ("anim_duration", n("seconds per letter, default 0.7")),
            ("pos", json!({"type":"array","items":{"type":"number"}})), ("rot", json!({"type":"array","items":{"type":"number"},"description":"degrees [x, y, z]"})), ("keys", json!({"type":"array","items":{"type":"object"},"description":"whole-word keys [{t, pos?, rot?, scale?}]"})),
            ("lights", json!({"type":"array","items":{"type":"object"}})), ("shadows", json!({"type":"boolean"})), ("letter_spacing", n("px"))], &["text"]),
        run }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tess::cross;
    #[test]
    fn a_square_with_a_hole_triangulates_to_the_ring_area() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let t = tessellate(&[outer, hole]).unwrap().faces;
        let a: f64 = t.iter().map(|q| cross(q[0], q[1], q[2]).abs() / 2.0).sum();
        assert!((a - 84.0).abs() < 1e-6, "area {a} (100 - 16)");
    }
    #[test]
    fn real_glyphs_triangulate_to_nonzero_raster_coverage() {
        for txt in ["A", "H", "o", "B", "g", "%"] {
            let mut fx = crate::model::TextFx::default();
            fx.weight = 800.0;
            let gl = crate::text::glyph_contours(
                txt,
                "Inter",
                200.,
                0.,
                800.,
                "center",
                1000.,
                600.,
                Some(&fx),
            )
            .unwrap();
            for (_, cs) in gl {
                let t = tessellate(&cs).unwrap();
                tess::assert_test_coverage(&cs, &t);
            }
        }
    }
    #[test]
    fn real_native_a_front_face_matches_independent_nonzero_outline_raster() {
        let mut ss = Session::new();
        crate::commands::dispatch_nested(
            &mut ss,
            "project_set",
            &json!({"width":480,"height":270,"fps":30,"render_quality":"current"}),
        )
        .unwrap();
        // The project renderer composites an opaque default backdrop even
        // without clips. Compare actual title RGB against that same blank
        // frame, not final-project alpha (which is 1 outside all glyphs).
        let blank =
            crate::render::render_frame(&ss.project, 1., &crate::render::Cache::new()).unwrap();
        let exact = "/usr/share/fonts/truetype/artifacts/inter/Inter_700Bold.ttf";
        let font = if std::path::Path::new(exact).is_file() {
            exact
        } else {
            "Inter"
        };
        let size = 156.;
        let r=run(&mut ss,&json!({"text":"A","font":font,"size":size,"weight":700.,"depth":0.,"start":0.,"duration":2.,"color":[1.,1.,1.]})).unwrap();
        assert_eq!(r["letters"], 1);
        let mut fx = crate::model::TextFx::default();
        fx.weight = 700.;
        let glyphs =
            crate::text::glyph_contours("A", font, size, 0., 700., "center", 480., 270., Some(&fx))
                .unwrap();
        let contours = &glyphs[0].1;
        let frame =
            crate::render::render_frame(&ss.project, 1., &crate::render::Cache::new()).unwrap();
        let (mut intended, mut missing, mut outside) = (0usize, 0usize, 0usize);
        for y in 0..frame.h {
            for x in 0..frame.w {
                let p = [x as f64 + 0.5 - 240., y as f64 + 0.5 - 135.];
                let want = tess::test_winding(contours, p) != 0;
                let i = (y * frame.w + x) * 4;
                let got = (0..3)
                    .map(|k| (frame.d[i + k] - blank.d[i + k]).abs())
                    .sum::<f32>()
                    > 0.08;
                intended += usize::from(want);
                missing += usize::from(want && !got);
                outside += usize::from(got && !want);
            }
        }
        assert!(intended > 1000);
        // Single-pixel sampling/AA differences allowed on boundary only.
        assert!(
            missing + outside < intended / 16,
            "intended {intended}, missing {missing}, outside {outside}"
        );
    }
    #[test]
    fn a_plain_polygon_triangulates_fully() {
        let l = vec![
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [1.0, 1.0],
            [1.0, 5.0],
            [0.0, 5.0],
        ];
        let t = tessellate(&[l]).unwrap().faces;
        let a: f64 = t.iter().map(|q| cross(q[0], q[1], q[2]).abs() / 2.0).sum();
        assert!((a - 8.0).abs() < 1e-6, "{a}");
        assert_eq!(t.len(), 4);
    }
}
