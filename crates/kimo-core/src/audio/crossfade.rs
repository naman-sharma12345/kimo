//! Non-destructive per-edge, correlation-aware audio envelope. Frozen
//! correlation is a measured source-window parameter, never guessed during
//! render. Both edge weights use the same denominator at each overlap tick.
use super::wave_window::WaveFile;
use crate::model::{Audio, Clip, FadeLaw, Project, Source, Track};

pub(crate) fn valid(law: &FadeLaw) -> bool {
    match law {
        FadeLaw::CorrelationPower { correlation } => {
            correlation.is_finite() && (0. ..=1.).contains(correlation)
        }
        _ => true,
    }
}
pub(crate) fn gain(law: &FadeLaw, u: f64) -> f64 {
    let u = u.clamp(0., 1.);
    if u == 0. {
        return 0.;
    }
    if u == 1. {
        return 1.;
    }
    match law {
        FadeLaw::Linear => u,
        FadeLaw::EqualPower => (u * std::f64::consts::FRAC_PI_2).sin(),
        FadeLaw::CorrelationPower { correlation } => {
            let (a, b) = (u * std::f64::consts::FRAC_PI_2).sin_cos();
            // Equal RMS constant expected power for measured correlation
            // rho. rho=0 gives equal power; rho=1 preserves coherent sum.
            // Never boost anti-correlated material to hide cancellation.
            a / (1. + 2. * correlation * a * b).sqrt()
        }
    }
}
fn audio_has(a: &Audio) -> bool {
    a.fade_in_law.is_some() || a.fade_out_law.is_some()
}
fn clip_has(c: &Clip) -> bool {
    audio_has(&c.audio)
        || matches!(&c.source,Source::Precomp{tracks,..} if tracks_have_edge_laws(tracks))
}
pub(crate) fn tracks_have_edge_laws(tracks: &[Track]) -> bool {
    tracks.iter().flat_map(|t| &t.clips).any(|c| clip_has(c))
}
fn validate_clip(c: &Clip) -> Result<(), String> {
    for law in [&c.audio.fade_in_law, &c.audio.fade_out_law]
        .into_iter()
        .flatten()
    {
        if !valid(law) {
            return Err(format!(
                "clip '{}': audio fade correlation must be finite in 0..1",
                c.id
            ));
        }
    }
    if let Source::Precomp { tracks, .. } = &c.source {
        validate_tracks(tracks)?;
    }
    Ok(())
}
pub(crate) fn validate_tracks(tracks: &[Track]) -> Result<(), String> {
    for c in tracks.iter().flat_map(|t| &t.clips) {
        validate_clip(c)?;
    }
    Ok(())
}
pub(crate) fn project_has_edge_laws(p: &Project) -> bool {
    fn declared(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::String(s) => matches!(
                s.as_str(),
                "apply_audio_crossfade" | "clear_audio_crossfade"
            ),
            serde_json::Value::Object(o) => o.iter().any(|(k, v)| {
                (matches!(k.as_str(), "fade_in_law" | "fade_out_law") && !v.is_null())
                    || declared(v)
            }),
            serde_json::Value::Array(a) => a.iter().any(declared),
            _ => false,
        }
    }
    tracks_have_edge_laws(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have_edge_laws(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have_edge_laws(&s.tracks))
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(clip_has))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declared)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declared)
        })
        || p.hooks.values().flatten().any(|h| declared(&h.args))
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    validate_tracks(&p.tracks)?;
    for s in p.editorial.sequences.values() {
        validate_tracks(&s.tracks)?;
    }
    for s in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
        .flat_map(|v| v.sources.values())
    {
        validate_tracks(&s.tracks)?;
    }
    for m in p.editorial.multicams.values() {
        for c in &m.angles {
            validate_clip(c)?;
        }
    }
    Ok(())
}
/// Legacy editorial interchange models carry simple gain and cuts, not
/// this native paired waveform overlap/law or authored surround routing.
/// Refuse active typed transitions before writing any destination bytes;
/// for a plain cut interchange, make the separate mix loss machine-readable.
pub(crate) fn legacy_interchange_audio_losses(
    p: &Project,
    notes: &mut Vec<String>,
) -> Result<serde_json::Value, String> {
    if super::native_pcm::project_has(p) {
        return Err("legacy interchange cannot preserve the certified native PCM source phase; use the exact embedded sound-post handoff or print the mix".into());
    }
    fn active(ts: &[Track]) -> Option<&str> {
        for c in ts.iter().flat_map(|t| &t.clips) {
            let a = &c.audio;
            if (a.fade_in_law.is_some() && (a.fade_in > 0. || a.lead != 0.))
                || (a.fade_out_law.is_some() && (a.fade_out > 0. || a.tail != 0.))
            {
                return Some(&c.id);
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                if let Some(id) = active(tracks) {
                    return Some(id);
                }
            }
        }
        None
    }
    if let Some(id) = active(&p.tracks) {
        return Err(format!("legacy timeline interchange cannot carry active typed audio crossfade on clip '{id}'; print/bake the audio or clear the transition before interchange"));
    }
    if p.surround_mix.is_some() {
        let note = "Authored discrete surround routing and processing are omitted from this edit interchange; export the native master or stems separately.";
        notes.push(note.into());
        Ok(serde_json::json!([{"kind":"authored_surround_mix","omitted":true,"reason":note}]))
    } else {
        Ok(serde_json::json!([]))
    }
}
fn corr(x: f64, y: f64, dot: f64) -> Option<f64> {
    (x > 0. && y > 0.).then(|| (dot / (x.sqrt() * y.sqrt())).clamp(-1., 1.))
}
pub(crate) struct Measure {
    pub(crate) correlation: Option<f64>,
    pub(crate) per_channel: Vec<Option<f64>>,
    pub(crate) rms_left: f64,
    pub(crate) rms_right: f64,
    pub(crate) negative: bool,
}
pub(crate) fn measure(
    l: &mut WaveFile,
    r: &mut WaveFile,
    n: u64,
    gl: f64,
    gr: f64,
) -> Result<Measure, String> {
    if !(1..=96000).contains(&n)
        || !gl.is_finite()
        || !gr.is_finite()
        || gl < 0.
        || gr < 0.
        || gl > 16.
        || gr > 16.
    {
        return Err("invalid crossfade measurement window or static gain".into());
    }
    if l.channels != r.channels {
        return Err("crossfade source channel layouts must match exactly".into());
    }
    let channels = l.channels;
    let (mut x, mut y, mut d) = ([0.0f64; 6], [0.0f64; 6], [0.0f64; 6]);
    for i in 0..n {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let a = l.frame()?;
        let b = r.frame()?;
        for ch in 0..channels {
            let a = a[ch] * gl;
            let b = b[ch] * gr;
            x[ch] += a * a;
            y[ch] += b * b;
            d[ch] += a * b;
        }
    }
    l.finish()?;
    r.finish()?;
    let sx = x.iter().sum::<f64>();
    let sy = y.iter().sum::<f64>();
    let rho = corr(sx, sy, d.iter().sum());
    let per_channel = (0..channels)
        .map(|ch| corr(x[ch], y[ch], d[ch]))
        .collect::<Vec<_>>();
    let negative = rho.is_some_and(|v| v < -0.5)
        || per_channel
            .iter()
            .enumerate()
            .any(|(ch, v)| x[ch] > sx * 1e-8 && y[ch] > sy * 1e-8 && v.is_some_and(|r| r < -0.65));
    Ok(Measure {
        correlation: rho,
        per_channel,
        rms_left: (sx / (n * channels as u64) as f64).sqrt(),
        rms_right: (sy / (n * channels as u64) as f64).sqrt(),
        negative,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_native_wave_handles_measure_coherent_and_anticorrelated_windows() {
        use super::super::wave_window::tests::{dir, fixture};
        let d = dir();
        let l = d.join("left.wav");
        let r = d.join("right.wav");
        let mut x = Vec::new();
        let mut y = Vec::new();
        for i in 0..100 {
            // The nonconstant windows have exact power and polarity.
            let a = if i % 2 == 0 { 0.25f32 } else { -0.25 };
            for v in [a, -a * 0.5] {
                x.extend(v.to_le_bytes());
                y.extend((-v).to_le_bytes());
            }
        }
        std::fs::write(&l, fixture(2, 3, 32, 3, 48000, &x, false)).unwrap();
        std::fs::write(&r, fixture(2, 3, 32, 3, 48000, &y, false)).unwrap();
        let mut a = WaveFile::open(&l).unwrap();
        let mut b = WaveFile::open(&l).unwrap();
        a.window(14, 20).unwrap();
        b.window(14, 20).unwrap();
        let m = measure(&mut a, &mut b, 20, 1., 0.5).unwrap();
        assert!((m.correlation.unwrap() - 1.).abs() < 1e-14);
        assert!((m.rms_left * 0.5 - m.rms_right).abs() < 1e-14);
        assert!(!m.negative);
        drop(b);
        let mut b = WaveFile::open(&r).unwrap();
        a.window(14, 20).unwrap();
        b.window(14, 20).unwrap();
        let m = measure(&mut a, &mut b, 20, 1., 1.).unwrap();
        assert!((m.correlation.unwrap() + 1.).abs() < 1e-14);
        assert!(m.negative);
        b.window(15, 20).unwrap();
        a.window(14, 20).unwrap();
        let m = measure(&mut a, &mut b, 20, 1., 1.).unwrap();
        assert!((m.correlation.unwrap() - 1.).abs() < 1e-14);
        drop(a);
        drop(b);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn correlation_law_matches_independent_expected_power_and_exact_coherent_gain() {
        for rho in [0., 0.15, 0.5, 0.9, 1.] {
            let law = FadeLaw::CorrelationPower { correlation: rho };
            for i in 0..=10000 {
                let u = i as f64 / 10000.;
                let (a, b) = (gain(&law, u), gain(&law, 1. - u));
                assert!((a * a + b * b + 2. * rho * a * b - 1.).abs() < 1e-13);
                if rho == 1. {
                    assert!((a + b - 1.).abs() < 1e-13);
                }
                if rho == 0. {
                    assert!((a - gain(&FadeLaw::EqualPower, u)).abs() < 1e-15);
                }
            }
        }
        assert_eq!(gain(&FadeLaw::Linear, -1.), 0.);
        assert_eq!(gain(&FadeLaw::Linear, 2.), 1.);
        assert!(!valid(&FadeLaw::CorrelationPower { correlation: -0.1 }));
    }
}
