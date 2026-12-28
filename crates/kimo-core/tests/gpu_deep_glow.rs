//! Dedicated process so changing KIMO_GPU_GLOW cannot affect other tests.
#![cfg(all(
    feature = "gpu2d",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
use kimo_core::{
    effects::{Frame, Params},
    glow::apply_deep,
    gpu2d,
    keyframe::Prop,
};

#[test]
fn real_effect_reuses_device_and_matches_cpu_on_hdr_alpha_and_odd_edges() {
    let probe = gpu2d::probe();
    if let Some(reason) = probe.fallback_reason {
        assert!(std::env::var_os("KIMO_REQUIRE_GPU").is_none(), "{reason}");
        eprintln!("No adapter: {reason}");
        return;
    }
    let (w, h) = (129, 73);
    let input: Vec<f32> = (0..w * h)
        .flat_map(|i| {
            [
                ((i * 11) % 51) as f32 * 0.1 - 1.,
                ((i * 7) % 37) as f32 * 0.07,
                0.5,
                (i % 16) as f32 / 15.,
            ]
        })
        .collect();
    for (i, (half, falloff, linear, radius)) in [
        (0., 0., 0., 4.),
        (1., 1., 0., 2.5),
        (0., 1., 1., 2.),
        (1., 0., 1., 5.),
        (0., 0., 0., 65.),
    ]
    .into_iter()
    .enumerate()
    {
        let pr: Params = [
            ("half_res", half),
            ("falloff", falloff),
            ("linear", linear),
            ("color_a_g", 0.35),
            ("color_b_r", 0.1),
            ("iterations", 3.),
            ("radius", radius),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), Prop::new(v)))
        .collect();
        let render = |gpu: bool| {
            std::env::set_var("KIMO_GPU_GLOW", if gpu { "1" } else { "0" });
            let mut f = Frame {
                w,
                h,
                d: input.clone(),
            };
            apply_deep(&pr, &mut f, 0.);
            f.d
        };
        let cpu = render(false);
        let gpu = render(true);
        let status = gpu2d::deep::status();
        assert_eq!(status["completed"], (i + 1).min(4), "{status}");
        assert_ne!(cpu, input);
        let mut max = 0.0_f32;
        for (&a, &b) in cpu.iter().zip(&gpu) {
            let diff = (a - b).abs();
            assert!(diff < 2e-5 * (1.0 + a.abs()), "sample {a} vs {b}, case {i}");
            max = max.max(diff);
        }
        if radius > 64. {
            assert_eq!(cpu, gpu);
        }
        println!("case {i}: max error {max}, status {status}");
    }
}
