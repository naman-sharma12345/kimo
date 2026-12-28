//! Plan cuts in original time before touching the project; one public edit, one undo.
use super::*;
use crate::commands::Session;

pub(super) fn remove(ss: &mut Session, args: &Value) -> Result<Value, String> {
    let tid = sa(args, "track_id")?;
    let ti = ss.project.tracks.iter().position(|t| t.id == tid).ok_or("no such track")?;
    unlocked(&ss.project, ti)?;
    let dry_run = match args.get("dry_run") {
        Some(v) => v.as_bool().ok_or("dry_run must be boolean")?,
        None => false,
    };
    let requested = args.get("ranges").and_then(Value::as_array).ok_or("ranges must be an array")?;
    if requested.len() > 4096 { return Err("at most 4096 silence ranges per edit".into()); }

    // A request extending past the last clip only removes real timeline time.
    // A request wholly beyond the track is a no-op, including its undo history.
    let track_end = ss.project.tracks[ti].clips.iter().map(|c| c.start + c.duration).fold(0., f64::max);
    let mut ranges = Vec::with_capacity(requested.len());
    for (i, item) in requested.iter().enumerate() {
        let bounds = item.as_array().filter(|p| p.len() == 2)
            .ok_or_else(|| format!("ranges[{i}] must be a [start, end] pair"))?;
        let (Some(start), Some(end)) = (bounds[0].as_f64(), bounds[1].as_f64()) else {
            return Err(format!("ranges[{i}] needs numeric start and end"));
        };
        if !start.is_finite() || !end.is_finite() || start < 0. || end <= start {
            return Err(format!("ranges[{i}] requires finite 0 <= start < end"));
        }
        if start < track_end { ranges.push((start, end.min(track_end))); }
    }
    ranges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut().filter(|last| last.1 >= start) {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    let mut removed_seconds = 0.;
    let mut cut_times = Vec::with_capacity(merged.len());
    for &(start, end) in &merged {
        cut_times.push((start - removed_seconds).max(0.));
        removed_seconds += end - start;
    }

    let unchanged = dry_run || merged.is_empty();
    let mut crossfaded = 0;
    if !unchanged {
        // Working latest-to-earliest keeps every bound in the input time base.
        // The outer dispatch already owns the undo/rollback snapshot.
        for &(start, end) in merged.iter().rev() {
            crate::guard::check();
            super::slices::lift(&mut ss.project, &[ti], start, end, true)?;
        }
        crossfaded = crate::ext::director_tools::declick_where(
            &mut ss.project, tid, crate::ext::director_tools::DECLICK_MS / 1000., |t| {
                let i = cut_times.partition_point(|cut| *cut < t - EPS);
                cut_times.get(i).is_some_and(|cut| (*cut - t).abs() <= EPS)
            },
        );
    }
    let clips: Vec<Value> = ss.project.tracks[ti].clips.iter()
        .map(|c| json!({"clip_id":c.id,"start":c.start,"end":c.start+c.duration})).collect();
    Ok(json!({"requested":requested.len(),"removed":merged.len(),"ranges":merged,
        "removed_seconds":removed_seconds,"splice_times":cut_times,"dry_run":dry_run,
        "no_history":unchanged,"clips":clips,"crossfaded_cuts":crossfaded}))
}
