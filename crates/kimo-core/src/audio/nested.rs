//! Until nested sequences share picture/audio time mapping, never quietly
//! deliver a partial mix. Actual stream presence is evidence; a .mov can be a
//! silent plate, and an extension or imported asset duration cannot tell.
use super::{conform, source_info, AudioError};
use crate::model::{effective_mute, Project, Source, Track};
use std::collections::HashSet;

/// Validate only tracks selected by the caller. Top-level mute/solo is always
/// evaluated in the real program, not the selected subset. Inside a precomp,
/// mute and solo are local to its own group of tracks.
pub(crate) fn reject_in<'a>(
    p: &Project,
    selected: impl IntoIterator<Item = &'a Track>,
) -> Result<(), AudioError> {
    fn walk(
        p: &Project,
        track: &Track,
        parent: Option<&str>,
        no_audio: &mut HashSet<String>,
    ) -> Result<(), AudioError> {
        for c in &track.clips {
            crate::guard::check();
            if c.audio.mute || c.duration <= 0.0 || conform::picture_hold(c) {
                continue;
            }
            match &c.source {
                Source::Precomp { tracks } => {
                    for child in tracks.iter().filter(|t| !effective_mute(tracks, t)) {
                        walk(p, child, Some(parent.unwrap_or(&c.id)), no_audio)?;
                    }
                }
                Source::Media { asset } if parent.is_some() => {
                    let group = parent.unwrap();
                    let a = p.assets.get(asset).ok_or_else(|| {
                        AudioError::InvalidInput(format!(
                            "nested composition {group}: clip {} refers to missing asset {asset}",
                            c.id
                        ))
                    })?;
                    let path = p.resolve(&a.path);
                    if no_audio.contains(&path) {
                        continue;
                    }
                    match source_info(&path) {
                        Err(AudioError::NoAudioTrack) => {no_audio.insert(path);}
                        Ok(_) => return Err(AudioError::InvalidInput(format!("nested composition {group} contains audio in clip {}; ungroup or print this stem before mixing audio",c.id))),
                        Err(e) => return Err(AudioError::DecodeFailed(format!("could not verify nested composition {group}, clip {}: {e}",c.id)))
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut no_audio = HashSet::new();
    for t in selected
        .into_iter()
        .filter(|t| !effective_mute(&p.tracks, t))
    {
        walk(p, t, None, &mut no_audio)?;
    }
    Ok(())
}
