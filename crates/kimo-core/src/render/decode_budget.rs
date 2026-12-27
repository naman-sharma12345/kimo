//! Keep the ordinary 256 MiB decode-window cap. A high-bit or large
//! multi-layer frame may itself need more than that; reserve only its minimum
//! working set, not every frame of the clip or the length of the feature.
use crate::model::{Clip, Project, Source};
use std::collections::HashSet;
use std::sync::atomic::Ordering::Relaxed;

const MIB: usize = 1024 * 1024;

pub(super) fn effective_heap() -> usize {
    crate::guard::limits().mem_bytes.min(crate::guard::BUDGET.load(Relaxed))
}

pub(super) fn ordinary_budget() -> usize {
    (effective_heap() / 3).min(256 * MIB).max(MIB)
}

/// Ordinary render calls can reserve at most one-third of heap for decoded
/// pictures. Export's prefetch overlaps two distinct windows, so each
/// expanded window may take at most one-sixth; combined expansion leaves
/// at least two-thirds for source conversion/compositing/encoding scratch.
/// The historical small-window limit is preserved when it already fits.
pub(super) fn budget_for_need(default: usize, heap: usize, export: bool, minimum: usize) -> usize {
    let ceiling = heap / if export { 6 } else { 3 };
    default.max(minimum.min(ceiling))
}

fn unique_picture<'a>(p: &Project, c: &'a Clip) -> Option<(&'a str, String)> {
    let Source::Media { asset } = &c.source else { return None; };
    if c.props.get("audio_only").is_some_and(|pr| pr.at(0.) >= 0.5) { return None; }
    let a = p.assets.get(asset)?;
    if a.width == 0 || a.height == 0 { return None; } // no picture storage
    let path = p.resolve(&a.path);
    // Same still source with the same decode controls has one shared cache
    // buffer, even if it appears in several tracks or at different times.
    // Video windows can differ by time, so conservatively keep those separate.
    let key = if super::is_still_path(&path) || path.ends_with(".kimopx") {
        format!("still|{asset}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}",
            c.in_point, c.duration, c.speed, c.speed_curve, c.analytic_speed_curve.as_ref().map(|a|a.signature()), c.props.get("fit"),
            c.props.get("input_gamut"), c.props.get("input_transfer"),
            c.time_remap.as_ref().map(|r| (&r.curve, r.offset)),
            crate::reframe::sig(c))
    } else {
        format!("video|{}", c.id)
    };
    Some((asset, key))
}

/// The managed TIFF decoder always reads native float data before resizing,
/// even when the ordinary project setting linear_resample is off.
pub(super) fn single_decode_request(
    canvas: usize, managed: bool, linear_resample: bool, path: &str,
    source_width: u32, source_height: u32,
) -> usize {
    let path = path.to_ascii_lowercase();
    // Native EXR always decodes exact float RGB(A), even in legacy mode.
    // Include a normal tiled block working set; the actual source header
    // and block dimensions are independently bounded before allocation.
    if path.ends_with(".exr") {
        let source=(source_width as usize).saturating_mul(source_height as usize).saturating_mul(4);
        return source.saturating_mul(8).saturating_add(canvas.saturating_mul(5)).saturating_add(16*MIB);
    }
    let native = managed && (linear_resample ||
        [".pfm", ".tif", ".tiff"].iter().any(|ext| path.ends_with(ext)));
    let native_rgba = if native {
        (source_width as usize).saturating_mul(source_height as usize).saturating_mul(4)
    } else { 0 };
    canvas.max(native_rgba).saturating_mul(if managed { 8 } else { 1 })
}

pub(super) fn active_budget(
    p: &Project, flat: &[Clip], active: &HashSet<String>, export: bool,
) -> (usize, usize) {
    let mut seen = HashSet::new();
    let mut resident = 0usize;
    let mut largest_request = 0usize;
    let canvas = (p.width as usize).saturating_mul(p.height as usize).saturating_mul(4);
    for c in flat.iter().filter(|c| active.contains(&c.id)) {
        let Some((asset, key)) = unique_picture(p, c) else { continue; };
        if !seen.insert(key) { continue; }
        let a = &p.assets[asset];
        let managed = p.color_pipeline.enabled;
        let float_still = a.path.ends_with(".kimopx");
        // Frames::linear_buf stores 4 bytes per channel, and its lazy
        // quantized copy can occupy another byte. The cache's resident check
        // accounts for this same five-byte reservation.
        let stored = canvas.saturating_mul(if managed || float_still { 5 } else { 1 });
        resident = resident.saturating_add(stored);
        // Match the decoder's single-frame admission estimate, including
        // native inputs larger than the output. The decoder independently
        // checks its real transient allocations before reading pixels.
        let request = single_decode_request(canvas, managed, p.color_pipeline.linear_resample,
            &a.path, a.width, a.height);
        largest_request = largest_request.max(request);
    }
    let minimum = resident.max(largest_request);
    (budget_for_need(ordinary_budget(), effective_heap(), export, minimum), seen.len().max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_tiff_native_dimensions_are_required_without_linear_resample() {
        let canvas = 1920 * 1080 * 4;
        let dci = 4096 * 2160 * 32;
        for path in ["plate.tiff", "plate.TIF"] {
            assert_eq!(single_decode_request(canvas, true, false, path, 4096, 2160), dci);
        }
        assert_eq!(single_decode_request(canvas, false, false, "plate.TIF", 4096,2160), canvas);
        assert_eq!(single_decode_request(canvas, true, false, "plate.png", 4096,2160), canvas * 8);
        assert_eq!(single_decode_request(canvas, true, true, "plate.png", 4096,2160), dci);
        assert!(dci > 256 * MIB);
        assert_eq!(budget_for_need(256 * MIB, 4096 * MIB, true, dci), dci);
    }

    #[test]
    fn native_exr_includes_float_source_block_and_fit_even_in_legacy_mode() {
        let canvas=1920*1080*4;
        let source=4096*2160*4;
        let need=source*8+canvas*5+16*MIB;
        assert_eq!(single_decode_request(canvas,true,false,"plate.EXR",4096,2160),need);
        assert_eq!(single_decode_request(canvas,false,false,"plate.exr",4096,2160),need);
    }
    #[test]
    fn uhd_managed_minimum_expands_but_overlapping_windows_stay_bounded() {
        let rgba = 3840 * 2160 * 4;
        let minimum = (2 * rgba * 5).max(rgba * 8);
        assert!(minimum > 256 * MIB);
        let budget = budget_for_need(256 * MIB, 4096 * MIB, true, minimum);
        assert_eq!(budget, minimum);
        assert!(2 * budget < 4096 * MIB / 3);
        assert_eq!(budget_for_need(170 * MIB, 512 * MIB, true, minimum), 170 * MIB);
        assert_eq!(budget_for_need(256 * MIB, 4096 * MIB, false, usize::MAX), 4096 * MIB / 3);
        assert_eq!(budget_for_need(256 * MIB, 4096 * MIB, true, usize::MAX), 4096 * MIB / 6);
        // Ordinary frames and normal timeline lengths keep the old cache cap.
        assert_eq!(budget_for_need(256 * MIB, 4096 * MIB, true, 16 * MIB), 256 * MIB);
    }
}
