//! Presets expand to editable graphs. Existing projects keep the graphs
//! they saved. The moving fields have their own clocks and stable seeds.
use serde_json::{json, Value};

pub const NAMES: [&str; 9] = [
    "ember_drift",
    "chrome_bloom",
    "glitch_surge",
    "dream_haze",
    "frost_veil",
    "magic_sparkle",
    "vhs_decay",
    "aurora_wash",
    "solar_flare",
];

pub fn describe(name: &str) -> Option<&'static str> {
    Some(match name {
        "ember_drift" => "Rising coals at different depths, warm reflected light and amber bloom.",
        "chrome_bloom" => "Cool metallic highlights with a travelling strip of reflected light.",
        "glitch_surge" => {
            "Offset coarse and fine digital tears with a short RGB afterimage every 0.6 seconds."
        }
        "dream_haze" => {
            "Soft pink highlight diffusion and a moving veil of light with floating dust."
        }
        "frost_veil" => "Cold edge light with windblown snow and defocused foreground flakes.",
        "magic_sparkle" => {
            "Gold and violet glints along the sides with independent twinkle and soft bloom."
        }
        "vhs_decay" => {
            "Warm, softened tape with drifting tracking noise, chroma bleed and rolling scanlines."
        }
        "aurora_wash" => "Folded green and violet curtains of light with slowly drifting motes.",
        "solar_flare" => {
            "Moving gold light source with radial rays, horizontal streak and lens reflection."
        }
        _ => return None,
    })
}

pub fn pulse_period(name: &str) -> Option<f64> {
    (name == "glitch_surge").then_some(0.6)
}
pub fn min_fade(name: &str) -> Option<f64> {
    (name == "chrome_bloom").then_some(0.45)
}

const SRC: &str = "__frame__";

fn node(id: &str, kind: &str, src: &str, params: Value) -> Value {
    json!({"id":id,"type":kind,"inputs":{"source":src},"params":params})
}
fn effect(id: &str, kind: &str, src: &str, mut params: Value) -> Value {
    params["effect_kind"] = json!(kind);
    node(id, "effect", src, params)
}

fn pulse(peak: f64, release: f64, amount: f64) -> Value {
    json!({"base":0.,"keys":[
        {"t":0.,"v":0.,"ease":"in"},
        {"t":peak,"v":amount,"ease":"out"},
        {"t":release,"v":0.,"ease":"linear"},
        {"t":0.6,"v":0.,"ease":"linear"}
    ],"expr":[{"op":"loop_out","mode":"cycle"}]})
}

pub fn graph_for(name: &str, intensity: f64) -> Result<Value, String> {
    let i = intensity.clamp(0., 1.);
    if !NAMES.contains(&name) {
        return Err(format!(
            "unknown vfx look '{name}'; looks: {}",
            NAMES.join(", ")
        ));
    }
    let mut nodes = Vec::new();
    if name == "glitch_surge" {
        nodes.push(effect("bigblocks","glitch_blocks",SRC,json!({"amount":pulse(0.054,0.146,92.*i),"slices":9,"rate":9,"slice_threshold":0.33,"green_offset":8.*i})));
        nodes.push(effect("fineblocks","glitch_blocks","bigblocks",json!({"amount":pulse(0.087,0.183,37.*i),"slices":41,"rate":21,"slice_threshold":0.47,"green_offset":3.*i})));
        nodes.push(effect(
            "split",
            "rgb_split",
            "fineblocks",
            json!({"amount":pulse(0.103,0.236,19.*i)}),
        ));
        nodes.push(effect(
            "out",
            "scanlines",
            "split",
            json!({"amount":0.08*i,"spacing":3.}),
        ));
    } else if name == "vhs_decay" {
        nodes.push(effect("soft", "blur", SRC, json!({"radius":1.45*i})));
        nodes.push(effect(
            "tape",
            "vhs",
            "soft",
            json!({"wobble":4.*i,"bleed":6.*i,"noise":0.065*i,"bands":0.55*i}),
        ));
        nodes.push(node(
            "warm",
            "grade",
            "tape",
            json!({"gain_rgb":[1.05,0.97,0.87],"saturation":0.78,"contrast":0.90,"mix":i}),
        ));
        nodes.push(node(
            "out",
            "atmosphere",
            "warm",
            json!({"kind":"tape","amount":i}),
        ));
    } else {
        // Grade the stock first, light the scene, then diffuse the brightest
        // parts of both the original frame and the light sources together.
        let (kind, tint, gain, sat, bloom, threshold, seed) = match name {
            "ember_drift" => (
                "embers",
                [1., 0.51, 0.18],
                [1.11, 0.91, 0.82],
                1.08,
                0.40,
                0.49,
                11,
            ),
            "chrome_bloom" => (
                "chrome",
                [0.59, 0.78, 1.],
                [0.65, 0.96, 1.50],
                0.51,
                0.29,
                0.58,
                17,
            ),
            "dream_haze" => (
                "haze",
                [1., 0.71, 0.82],
                [1.04, 0.96, 1.04],
                0.77,
                0.52,
                0.38,
                29,
            ),
            "frost_veil" => (
                "snow",
                [0.42, 0.81, 1.],
                [0.65, 0.94, 1.32],
                0.73,
                0.32,
                0.48,
                31,
            ),
            "magic_sparkle" => (
                "sparkle",
                [1., 0.78, 0.95],
                [1.04, 0.94, 1.12],
                1.08,
                0.48,
                0.43,
                47,
            ),
            "aurora_wash" => (
                "aurora",
                [0.38, 1., 0.92],
                [0.76, 0.90, 1.02],
                0.94,
                0.24,
                0.52,
                61,
            ),
            "solar_flare" => (
                "sun",
                [1., 0.69, 0.31],
                [1.07, 0.96, 0.84],
                1.03,
                0.26,
                0.69,
                71,
            ),
            _ => unreachable!(),
        };
        let amount = if kind == "chrome" { i.powf(0.52) } else { i };
        nodes.push(node(
            "stock",
            "grade",
            SRC,
            json!({"gain_rgb":gain,"saturation":sat,"mix":amount}),
        ));
        nodes.push(node(
            "light",
            "atmosphere",
            "stock",
            json!({"kind":kind,"amount":i,"seed":seed}),
        ));
        nodes.push(node("out","bloom","light",json!({"intensity":bloom*i,"tint":tint,"knee":0.31,"scatter":0.79,"threshold":threshold,"levels":7})));
    }
    // Bypass all filtering at zero, including any integer-radius effects.
    let output = if i == 0. {
        nodes.push(
            json!({"id":"bypass","type":"mix","inputs":{"a":SRC,"b":SRC},"params":{"progress":0.}}),
        );
        "bypass"
    } else {
        "out"
    };
    Ok(json!({"nodes":nodes,"output":output}))
}

pub(crate) fn preset_graph(name: &str, i: f64) -> Result<Value, String> {
    let oscillate = |base: f64, amp: f64, freq: f64| json!({"base":base*i,"expr":[{"op":"sin","amp":amp*i,"freq":freq}]});
    let nodes = match name {
        "dreamy" => vec![
            effect(
                "diffusion",
                "glow",
                SRC,
                json!({"amount":oscillate(0.39,0.11,0.32),"radius":17.,"threshold":0.61}),
            ),
            effect(
                "warm",
                "halation",
                "diffusion",
                json!({"amount":oscillate(0.48,0.16,0.23),"radius":22.,"threshold":0.68}),
            ),
            effect(
                "fringe",
                "chromatic_aberration",
                "warm",
                json!({"amount":oscillate(2.6,1.2,0.28)}),
            ),
            effect("out", "vignette", "fringe", json!({"amount":0.33*i})),
        ],
        "glitch" => vec![
            effect(
                "sort",
                "pixel_sort",
                SRC,
                json!({"threshold":0.68-0.31*i,"max_run":oscillate(184.,92.,0.76)}),
            ),
            effect(
                "tear",
                "glitch_blocks",
                "sort",
                json!({"amount":pulse(0.095,0.38,82.*i),"slices":17.,"rate":14.}),
            ),
            effect(
                "fringe",
                "chromatic_aberration",
                "tear",
                json!({"amount":pulse(0.14,0.43,12.*i)}),
            ),
            effect(
                "out",
                "vhs",
                "fringe",
                json!({"wobble":oscillate(2.9,1.8,0.9),"bleed":4.*i,"noise":0.11*i,"bands":0.8*i}),
            ),
        ],
        _ => return graph_for(name, i),
    };
    if i == 0. {
        return Ok(json!({"nodes":[node("out","grade",SRC,json!({"mix":0.}))],"output":"out"}));
    }
    Ok(json!({"nodes":nodes,"output":"out"}))
}
