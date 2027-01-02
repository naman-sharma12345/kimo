//! Explicit original-native presentation interpretation for actual timeline delivery.
use super::kit::*;
fn set(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "asset_id")?;
    let enabled = a
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or("explicit enabled boolean is required")?;
    let source_color = a
        .get("source_color")
        .map(|v| {
            crate::render::original_vfr::SourceColor::parse(
                v.as_str()
                    .ok_or("source_color must be an explicit string")?,
            )
        })
        .transpose()?;
    let reformat = a
        .get("reformat")
        .map(|v| {
            serde_json::from_value::<crate::render::original_vfr::Reformat>(v.clone())
                .map_err(|e| format!("invalid explicit native aperture reformat: {e}"))
        })
        .transpose()?;
    let (p, r) =
        crate::render::original_vfr::set_conform(&ss.project, id, enabled, source_color, reformat)?;
    ss.project = p;
    ss.cache = crate::render::Cache::new();
    ss.fcache.clear();
    ss.audio_decode_cache.clear();
    Ok(r)
}
fn timewarp(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let (p, r) = crate::render::original_vfr::configure_timewarp(&ss.project, a)?;
    ss.project = p;
    ss.cache = crate::render::Cache::new();
    ss.fcache.clear();
    ss.audio_decode_cache.clear();
    Ok(r)
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"set_original_vfr_conform",mutates:true,
    description:"Interpret every picture clip of one original asset using its exact half-open native VFR presentation intervals in preview and final export. Enabling independently measures the immutable original's full SHA, exact decoded source PTS/exclusive final extent and every native YUV frame hash; no registered proxy needed or substituted. Requires bounded silent native explicitly tagged MOV/MP4, exact rational record project and forward top-level clips. Native-size by default; optional explicit managed reformat for mixed camera raster sizes. Unmanaged legacy source pixels preserved; optionally explicit current-quality scene-linear mode (linear_resample=true, input gamut0/transfer8 BT709, working Rec7090 or ACEScg3, SDR output gamut0/transfer1, no implicit retag, reference HLG/PQ/OCIO or display mapping): reviewed native left-sited limited-range YUV420P decoded directly to signed unbounded FLOAT32 using normalized Lanczos3, no unsigned intermediate. Managed-only explicit 10-bit yuv420p10le or yuv422p10le binds native little-endian 10-bit word hashes under version 2; 4:2:2 preserves native vertical chroma rows, all low code bits retained, no HDR acquisition inference. Explicit source_color=bt2020_hlg_scene additionally reviews native 10-bit BT2020nc/BT2020/arib-std-b67 per-picture color tags in version 3; inverse scene OETF only, signed reconstruction extension, no display OOTF or source reference-white scaling. Default source_color=bt709_sdr preserves older behavior. Managed reformat explicitly defines canvas [width,height], source_rect and destination_rect [left,top,width,height] integer edge coordinates, exact matching square-pixel aspect and bounded source/destination apertures. pixel_area integrates exact normalized linear source footprints for unity/shrink; lanczos3_magnify is explicit bounded >1 to 4x source-aperture-centred normalized reconstruction. Hard transparent exterior, no implicit fit, source word hashes/clock unchanged. Every clip referencing the asset uses this reviewed geometry; re-review atomically with explicit reformat and identical original evidence. Managed-only creative profile: static integer x/y pixel offsets within one canvas extent (hard canvas crop), static opacity, and at most one native linear_grade with explicit matching gamut, bounded exposure/RGB gains/scalar offset and unity contrast/saturation. Set project auto_motion_blur=0 first; no masks, layer refs or other transforms. Managed-only constant forward speeds use canonical reduced rationals 1/4..4 (denominator <=1001), exact source half-open holds, no interpolation; record extent <=1000000 frames. Exact split_clip and absolute trim_clip preserve fractional native ticks, compound source-head edits refuse. Rejects stale content, ambiguous clocks, unsupported transforms, speed curves, reverse, nested or unflattened multicam. Disable explicitly to restore legacy picture conform while retaining the original-media pin. Atomic undoable project edit; no files written.",
    schema:obj(vec![("asset_id",s("original stable media-pool asset id; policy applies to every clip using this original")),("enabled",json!({"type":"boolean","description":"true reviews and enables; false explicitly removes policy (keeps full original pin)"})),("source_color",json!({"type":"string","enum":["bt709_sdr","bt2020_hlg_scene"],"description":"Explicit source signal on enable; omitted legacy BT709 SDR. HLG is scene-relative BT2020, no display OOTF."})),("reformat",json!({"type":"object","additionalProperties":false,"required":["canvas","source_rect","destination_rect","filter"],"properties":{"canvas":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":4096},"description":"Exact record canvas [width,height]."},"source_rect":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"integer","minimum":0,"maximum":4096},"description":"Source aperture [left,top,width,height], integer edges."},"destination_rect":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"integer","minimum":0,"maximum":4096},"description":"Record aperture [left,top,width,height], integer edges; same aspect as source."},"filter":{"type":"string","enum":["pixel_area","lanczos3_magnify"],"description":"Area integration for shrink/unity or explicit normalized Lanczos3 for >1..4x magnification."}},"description":"Optional explicit scene-linear mixed-camera aperture; complete and no guessed fit."}))],&["asset_id","enabled"]),run:set},
    Command{name:"set_original_vfr_timewarp",mutates:true,
        description:"Author an explicit exact piecewise-rational source-tick curve on an enrolled managed silent original-native VFR picture clip. Keys are integer clip-local record_frame and source_tick_num over one shared globally reduced tick_den. First record key 0, last key at the clip exclusive record extent; interpolate exact rational native source tick, select its original half-open PTS interval, never blend or synthesize. Supports forward, held, reverse and changing slopes (absolute rate <=16x); no generic retime, audio, nested source or layer references. Max 4096 keys/1000000 record frames, tick_den<=1000000. Exact split preserves full curve and integer retained window; duration trim adjusts its window, generic source-in trim refuses. Existing native aperture/managed grade still compose. Explicit disable requires native_in_tick choosing plain legacy original-native source phase; never silently resets. Locked tracks, unreviewed source, stale native words, invalid clocks and source identity changes fail closed. No files written.",
        schema:obj(vec![
            ("clip_id",s("reviewed top-level original-native VFR picture clip")),
            ("enabled",json!({"type":"boolean","description":"true reviews keys, false explicitly clears with native_in_tick"})),
            ("tick_den",json!({"type":"integer","minimum":1,"maximum":1000000,"description":"Common globally reduced denominator of native source ticks on enable."})),
            ("keys",json!({"type":"array","minItems":2,"maxItems":4096,"items":{"type":"object","additionalProperties":false,"required":["record_frame","source_tick_num"],"properties":{"record_frame":{"type":"integer","minimum":0,"maximum":1000000},"source_tick_num":{"anyOf":[{"type":"integer","minimum":0,"maximum":100000000},{"type":"string","pattern":"^(0|[1-9][0-9]{0,15})$"}],"description":"Exact native tick numerator; use canonical unsigned decimal string for large values up to 9007199254740991."}}},"description":"Ascending record-frame key positions, source tick numerators may increase, hold or decrease; terminal exclusive key required."})),
            ("native_in_tick",json!({"anyOf":[{"type":"integer","minimum":0,"maximum":100000000},{"type":"string","pattern":"^(0|[1-9][0-9]{0,15})$"}],"description":"Explicit integer native source tick ONLY on disable; use canonical unsigned decimal string for large values."}))
        ],&["clip_id","enabled"]),run:timewarp}]
}
