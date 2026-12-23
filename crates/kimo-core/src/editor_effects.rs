//! Editing presets compiled to ordinary KIMO graph nodes. Shared by the
//! in-engine command and the portable installer for graph-capable releases.
use serde_json::{json, Value};

pub const NAMES: [&str; 10] = [
    "snap_zoom",
    "impact_hit",
    "focus_pull",
    "detail_loupe",
    "privacy_mosaic",
    "selective_color",
    "film_print",
    "product_glint",
    "luma_reveal",
    "ink_reveal",
];

const SRC: &str = "__frame__";
fn node(id: &str, kind: &str, inputs: Value, params: Value) -> Value {
    json!({"id":id,"type":kind,"inputs":inputs,"params":params})
}
fn op(id: &str, kind: &str, source: &str, params: Value) -> Value {
    node(id, kind, json!({"source":source}), params)
}
fn fx(id: &str, kind: &str, src: &str, mut p: Value) -> Value {
    p["effect_kind"] = json!(kind);
    op(id, "effect", src, p)
}
// Graph keyframes use the Prop easing names: "in" and "out" are already cubic.
// The transition-only spellings "in_cubic"/"out_cubic" cannot be parsed by Prop.
fn keys(points: &[(f64, f64, &str)]) -> Value {
    let keys: Vec<Value> = points
        .iter()
        .map(|&(t, v, ease)| json!({"t":t,"v":v,"ease":ease}))
        .collect();
    json!({"base":points[0].1,"keys":keys})
}
fn pair(a: &str, b: &str) -> Value {
    json!({"a":a,"b":b})
}
fn mask(id: &str, src: &str, mask: &str, channel: &str) -> Value {
    node(
        id,
        "mask_apply",
        json!({"source":src,"mask":mask}),
        json!({"channel":channel}),
    )
}
fn over(id: &str, a: &str, b: &str, opacity: Value) -> Value {
    node(
        id,
        "blend",
        pair(a, b),
        json!({"mode":"normal","opacity":opacity}),
    )
}
fn control(p: &Value, k: &str, default: f64, min: f64, max: f64) -> Result<f64, String> {
    match p.get(k) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x >= min && *x <= max)
            .ok_or_else(|| format!("{k} must be in {min}..{max}")),
    }
}

pub fn controls(name: &str) -> &'static [&'static str] {
    match name {
        "snap_zoom" => &["x", "y", "zoom"],
        "detail_loupe" => &["x", "y", "zoom", "radius", "to_x", "to_y"],
        "privacy_mosaic" => &["x", "y", "width", "height", "to_x", "to_y", "block"],
        "selective_color" => &["hue", "width"],
        "product_glint" => &["angle"],
        "ink_reveal" => &["seed"],
        _ => &[],
    }
}

/// Build add_vfx_graph arguments. The animation clock runs once and holds
/// its endpoint. A short move on a long shot keeps its intended speed.
pub fn build(a: &Value, duration: f64, height: u32) -> Result<Value, String> {
    let name = a["preset"].as_str().ok_or("missing preset")?;
    let start = control(a, "start_time", 0., 0., duration)?;
    let end = control(a, "end_time", duration, start, duration)?;
    if end <= start {
        return Err("end_time must be after start_time".into());
    }
    let c = &a["controls"];
    if !c.is_null() {
        for k in c.as_object().ok_or("controls must be an object")?.keys() {
            if !controls(name).contains(&k.as_str()) {
                return Err(format!("unknown {name} control '{k}'"));
            }
        }
    }
    let amount = control(a, "intensity", 1., 0., 1.)?;
    let get = |k, d, lo, hi| control(c, k, d, lo, hi);
    let x = get("x", 0.5, 0., 1.)?;
    let y = get("y", 0.5, 0., 1.)?;
    let move_to = |p, q| keys(&[(0., p, "in_out"), (1., q, "linear")]);
    let cx = move_to(x, get("to_x", x, 0., 1.)?);
    let cy = move_to(y, get("to_y", y, 0., 1.)?);
    let px = height.max(1) as f64 / 1080.;
    let sec = match name {
        "snap_zoom" => 0.62,
        "impact_hit" => 0.55,
        "focus_pull" => 1.1,
        "product_glint" => 1.35,
        "luma_reveal" => 1.05,
        "ink_reveal" => 1.4,
        _ => end - start,
    };
    let span = if a.get("end_time").is_some() {
        end - start
    } else {
        sec.min(end - start)
    };
    // Stock grain evolves at real speed, independently of clip duration.
    let last = if name == "film_print" { span } else { 1. };
    let clock = keys(&[(start, 0., "linear"), (start + span, last, "linear")]);
    // Scale camera motion itself. A crossfade between two magnifications
    // would leave a ghost image at every intermediate intensity.
    let mut mix = amount;
    let nodes = match name {
        "snap_zoom" => {
            let dz = (get("zoom", 1.42, 1., 4.)? - 1.) * amount;
            let z = keys(&[
                (0., 1., "in"),
                (0.21, 1. + 0.24 * dz, "out"),
                (0.53, 1. + 1.065 * dz, "in_out"),
                (0.8, 1. + 0.988 * dz, "out"),
                (1., 1. + dz, "linear"),
            ]);
            mix = if amount == 0. { 0. } else { 1. };
            vec![
                op(
                    "punch",
                    "affine",
                    SRC,
                    json!({"pivot_x":x,"pivot_y":y,"scale_x":z,"scale_y":z,"edge":"mirror"}),
                ),
                op(
                    "shutter",
                    "exposure",
                    "punch",
                    json!({"samples":5,"duration":0.023_f64.min(span*0.14),"curve":"triangle"}),
                ),
            ]
        }
        "impact_hit" => {
            let recoil = |v: [f64; 7], base: f64| {
                let times = [0., 0.09, 0.23, 0.39, 0.59, 0.79, 1.];
                keys(&std::array::from_fn::<_, 7, _>(|j| {
                    (
                        times[j],
                        base + amount * v[j],
                        if j < 2 { "out" } else { "in_out" },
                    )
                }))
            };
            let z = recoil([0., 0.158, 0.077, 0.092, 0.032, 0.013, 0.], 1.);
            let dx = recoil([0., -35., 21., -15., 7., -2., 0.].map(|v| v * px), 0.);
            let dy = recoil([0., 17., -13., 4., -2., 1., 0.].map(|v| v * px), 0.);
            let rot = recoil([0., -2.25, 1.16, -0.55, 0.28, -0.06, 0.], 0.);
            mix = if amount == 0. { 0. } else { 1. };
            vec![
                op(
                    "recoil",
                    "affine",
                    SRC,
                    json!({"x":dx,"y":dy,"rotation":rot,"scale_x":z,"scale_y":z,"edge":"mirror"}),
                ),
                op(
                    "shutter",
                    "exposure",
                    "recoil",
                    json!({"samples":5,"duration":0.016_f64.min(span*0.1),"curve":"gaussian"}),
                ),
            ]
        }
        "focus_pull" => {
            mix = if amount == 0. { 0. } else { 1. };
            let pull = |v| {
                keys(&[
                    (0., v, "linear"),
                    (0.12, v, "in_out"),
                    (0.7, 0., "in_out"),
                    (0.81, v * 0.085, "in_out"),
                    (1., 0., "linear"),
                ])
            };
            let z = keys(&[
                (0., 1. + 0.058 * amount, "in_out"),
                (0.71, 1., "out"),
                (0.81, 1. + 0.004 * amount, "in_out"),
                (1., 1., "linear"),
            ]);
            vec![
                op(
                    "breathing",
                    "affine",
                    SRC,
                    json!({"scale_x":z,"scale_y":z,"edge":"mirror"}),
                ),
                op(
                    "highlight_spread",
                    "bloom",
                    "breathing",
                    json!({"threshold":0.32,"knee":0.18,"scatter":0.78,"levels":5,"intensity":pull(1.25*amount)}),
                ),
                fx(
                    "focus",
                    "blur",
                    "highlight_spread",
                    json!({"radius":pull(43.*amount)}),
                ),
            ]
        }
        "detail_loupe" => {
            let radius = get("radius", 0.225, 0.035, 0.5)?;
            let zoom = get("zoom", 1.85, 1., 5.)?;
            let entry = |v| {
                keys(&[
                    (0., 0., "out"),
                    (0.19, v * 1.04, "in_out"),
                    (0.32, v, "linear"),
                ])
            };
            let circle = |id, r, color: Value| {
                node(
                    id,
                    "shape",
                    json!({}),
                    json!({"shape":"circle","cx":cx,"cy":cy,"radius":entry(r),"feather":0.002,"color":color}),
                )
            };
            vec![
                op(
                    "dim",
                    "grade",
                    SRC,
                    json!({"exposure":-0.92,"saturation":0.66,"mix":entry(0.95)}),
                ),
                op(
                    "detail",
                    "affine",
                    SRC,
                    json!({"scale_x":zoom,"scale_y":zoom,"pivot_x":cx,"pivot_y":cy,"edge":"mirror"}),
                ),
                circle("border", radius + 0.006, json!([1., 1., 1.])),
                circle("inside", radius, json!([1., 1., 1.])),
                mask("glass", "detail", "inside", "alpha"),
                over("rim", "dim", "border", entry(0.88)),
                over("result", "rim", "glass", entry(1.)),
            ]
        }
        "privacy_mosaic" => {
            let w = get("width", 0.21, 0.01, 1.)?;
            let h = get("height", 0.38, 0.01, 1.)?;
            let size = (get("block", 42., 4., 280.)? * px).round().max(2.);
            vec![
                node(
                    "region",
                    "shape",
                    json!({}),
                    json!({"shape":"rect","cx":cx,"cy":cy,"w":w,"h":h,"feather":0.006}),
                ),
                fx("prefilter", "blur", SRC, json!({"radius":18.})),
                fx("blocks", "pixelate", "prefilter", json!({"size":size})),
                mask("patch", "blocks", "region", "alpha"),
                over("result", SRC, "patch", json!(1.)),
            ]
        }

        "selective_color" => {
            let hue = get("hue", 26., 0., 360.)?;
            let width = get("width", 25., 0., 180.)?;
            vec![
                op(
                    "key",
                    "qualifier",
                    SRC,
                    json!({"hue":hue,"width":width,"feather":14.,"sat_min":0.14,"sat_soft":0.1,"blur":(2.5*px).min(10.)}),
                ),
                op(
                    "silver",
                    "grade",
                    SRC,
                    json!({"saturation":0.,"contrast":1.06,"lift":[0.011,0.012,0.016],"exposure":-0.24}),
                ),
                op(
                    "accent",
                    "grade",
                    SRC,
                    json!({"saturation":1.16,"exposure":0.08}),
                ),
                node(
                    "isolate",
                    "mix",
                    json!({"a":"silver","b":"accent","map":"key"}),
                    json!({"progress":0.5,"invert":1.,"channel":"red","softness":1.}),
                ),
            ]
        }
        "film_print" => vec![
            op(
                "negative",
                "grade",
                SRC,
                json!({"lift":[0.012,0.017,0.023],"gamma":[1.06,1.025,0.985],"gain_rgb":[1.04,0.985,0.89],"contrast":1.08,"pivot":0.105,"saturation":0.86,"exposure":-0.29}),
            ),
            fx(
                "halation",
                "halation",
                "negative",
                json!({"radius":(18.*px).max(2.),"threshold":0.70,"amount":0.31,"r":1.,"g":0.24,"b":0.07}),
            ),
            op(
                "diffusion",
                "bloom",
                "halation",
                json!({"threshold":0.42,"knee":0.2,"scatter":0.77,"intensity":0.13,"tint":[1.,0.91,0.74]}),
            ),
            fx("stock", "grain", "diffusion", json!({"amount":0.034})),
        ],
        "product_glint" => {
            let angle = get("angle", 21., -180., 180.)?;
            let sweep = |id, src, width, intensity| {
                fx(
                    id,
                    "light_sweep",
                    src,
                    json!({"angle":angle,"position":move_to(0.,1.),"width":width,
                    "intensity":intensity,"color_r":1.,"color_g":0.92,"color_b":0.74,"edge_intensity":0.45}),
                )
            };
            vec![
                op(
                    "reflection_mask",
                    "qualifier",
                    SRC,
                    json!({"luma_min":0.14,"luma_soft":0.12,"blur":(3.*px).min(8.)}),
                ),
                sweep("softbox", SRC, 0.23, 0.38),
                sweep("catchlight", "softbox", 0.046, 0.48),
                node(
                    "reflection",
                    "mix",
                    json!({"a":SRC,"b":"catchlight","map":"reflection_mask"}),
                    json!({"channel":"red","progress":0.50,"softness":1.,"invert":1.}),
                ),
                op(
                    "scatter",
                    "bloom",
                    "reflection",
                    json!({"threshold":0.69,"scatter":0.82,"intensity":keys(&[(0.,0.,"in_out"),(0.52,0.46,"in_out"),(1.,0.,"linear")])}),
                ),
            ]
        }
        "luma_reveal" => vec![
            node("clear", "solid", json!({}), json!({"color":[0.,0.,0.,0.]})),
            fx("matte", "blur", SRC, json!({"radius":9.})),
            node(
                "lights_first",
                "mix",
                json!({"a":"clear","b":SRC,"map":"matte"}),
                json!({"progress":move_to(0.,1.),"softness":0.18,"invert":1.}),
            ),
            op(
                "bloom",
                "bloom",
                "lights_first",
                json!({"threshold":0.33,"intensity":keys(&[(0.,0.,"out"),(0.36,1.32,"in_out"),(1.,0.,"linear")]),"scatter":0.82,"levels":6}),
            ),
        ],
        "ink_reveal" => {
            let seed = get("seed", 42., 0., u32::MAX as f64)?;
            if seed.fract() != 0. {
                return Err("seed must be a whole number".into());
            }
            let advance = |lead| {
                keys(&[
                    (0., 0., "linear"),
                    (0.5, 0.5 + lead, "linear"),
                    (1., 1., "linear"),
                ])
            };
            vec![
                node(
                    "direction",
                    "gradient",
                    json!({}),
                    json!({"angle_deg":-18.}),
                ),
                node(
                    "fibres",
                    "field",
                    json!({}),
                    json!({"kind":"clouds","scale":3.5,"octaves":5,"roughness":0.68,"warp":0.19,"phase":0.1,"contrast":1.6,"seed":seed}),
                ),
                node(
                    "paper",
                    "mix",
                    pair("direction", "fibres"),
                    json!({"progress":0.34}),
                ),
                node("clear", "solid", json!({}), json!({"color":[0.,0.,0.,0.]})),
                op(
                    "underprint",
                    "grade",
                    SRC,
                    json!({"saturation":0.,"gain":0.3,"lift":[0.66,0.54,0.39]}),
                ),
                node(
                    "edge",
                    "mix",
                    json!({"a":"clear","b":"underprint","map":"paper"}),
                    json!({"progress":advance(0.021),"softness":0.022}),
                ),
                node(
                    "ink",
                    "mix",
                    json!({"a":"edge","b":SRC,"map":"paper"}),
                    json!({"progress":advance(0.),"softness":0.012}),
                ),
            ]
        }
        _ => return Err(format!("unknown editor effect {name}")),
    };
    let output = &nodes.last().unwrap()["id"];
    Ok(
        json!({"clip_id":a["clip_id"],"start_time":start,"end_time":end,"mix":mix,
        "fade":0.,"graph_time":clock,"graph":{"nodes":nodes,"output":output}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_retime_motion_without_stretching_the_default() {
        for name in NAMES {
            let mut req = json!({"clip_id":"v","preset":name,"intensity":0.,"start_time":1.});
            let args = build(&req, 9., 720).unwrap();
            assert_eq!(args["mix"], 0.);
            assert_eq!(args["graph_time"]["keys"][0]["t"], 1.);
            assert!(args["graph_time"]["keys"][1]["t"].as_f64().unwrap() <= 9.);
            req["end_time"] = json!(4.);
            assert_eq!(
                build(&req, 9., 720).unwrap()["graph_time"]["keys"][1]["t"],
                4.
            );
            req["end_time"] = json!(1.);
            assert!(build(&req, 9., 720).is_err());
        }
    }
    #[test]
    fn invalid_controls_fail_before_application() {
        for c in [
            json!({"x":1.1}),
            json!({"zoom":0.}),
            json!({"raduis":0.2}),
            json!({"radius":"wide"}),
        ] {
            assert!(build(&json!({"preset":"detail_loupe","controls":c}), 2., 720).is_err());
        }
    }
    #[test]
    fn mosaic_tracks_the_given_endpoints_and_scales_blocks() {
        let req = json!({"preset":"privacy_mosaic","controls":{"x":0.33,"to_x":0.88,"block":60}});
        let args = build(&req, 2., 540).unwrap();
        let nodes = &args["graph"]["nodes"];
        assert_eq!(nodes[0]["params"]["cx"]["keys"][0]["v"], 0.33);
        assert_eq!(nodes[0]["params"]["cx"]["keys"][1]["v"], 0.88);
        assert_eq!(nodes[2]["params"]["size"], 30.);
    }
}
