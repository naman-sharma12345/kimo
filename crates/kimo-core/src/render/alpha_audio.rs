//! Opt-in sound for alpha movie delivery. Only the picture is sent through
//! stdin; the same ffmpeg process reads the floating stereo mix from private
//! scratch and writes the final mux. No AAC intermediates or 16-bit WAV round trip.
use crate::model::Project;
use std::{fs::OpenOptions, io::Write, ops::Range, path::Path, process::Command};

pub(super) fn attach(
    cmd: &mut Command, p: &Project, movie: &str, format: &str, samples: Range<usize>,
) -> Result<(), String> {
    let frames = samples.len();
    if frames == 0 { return Err("alpha movie has no audio sample frames in the selected range".into()); }
    if let Some(pcm) = crate::audio::mix_for_studio(p, samples)? {
        if pcm.len() != frames.checked_mul(2).ok_or("alpha movie sample count overflow")? {
            return Err("alpha movie mix does not match the requested stereo sample range".into());
        }
        // `movie` is already a private staged path for MOV/WebM. All failure,
        // cancellation and success exits remove this scratch with its stage.
        let raw = Path::new(movie).with_file_name("mix-stereo.f32le");
        let mut f = OpenOptions::new().write(true).create_new(true).open(&raw)
            .map_err(|e| format!("create alpha movie audio scratch: {e}"))?;
        let mut buf = Vec::with_capacity(64 * 1024);
        for chunk in pcm.chunks(16 * 1024) {
            crate::guard::check();
            buf.clear();
            for x in chunk {
                if !x.is_finite() { return Err("alpha movie audio contains a non-finite sample".into()); }
                buf.extend_from_slice(&x.to_le_bytes());
            }
            f.write_all(&buf).map_err(|e| format!("write alpha movie audio scratch: {e}"))?;
        }
        drop(f);
        cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"]).arg(raw);
    } else {
        // When sound is explicitly requested, even picture-only projects
        // receive a stereo silence track of exactly the selected sample span.
        cmd.args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"]);
    }
    cmd.args(["-map", "0:v:0", "-map", "1:a:0", "-af"])
        .arg(format!("atrim=end_sample={frames}"));
    match format {
        "prores4444" => { cmd.args(["-c:a", "pcm_s24le"]); }
        "webm" => { cmd.args(["-c:a", "libopus", "-b:a", "192k"]); }
        _ => return Err("embedded alpha audio needs a MOV or WebM movie".into()),
    }
    Ok(())
}
