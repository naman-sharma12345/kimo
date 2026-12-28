//! Explicit original-native presentation interpretation for actual timeline delivery.
use super::kit::*;
fn set(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "asset_id")?;
    let enabled = a
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or("explicit enabled boolean is required")?;
    let source_color=a.get("source_color").map(|v|crate::render::original_vfr::SourceColor::parse(v.as_str().ok_or("source_color must be an explicit string")?)).transpose()?;
    let (p, r) = crate::render::original_vfr::set_conform(&ss.project, id, enabled,source_color)?;
    ss.project = p;
    ss.cache = crate::render::Cache::new();
    ss.fcache.clear();
    ss.audio_decode_cache.clear();
    Ok(r)
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"set_original_vfr_conform",mutates:true,
    description:"Interpret every picture clip of one original asset using its exact half-open native VFR presentation intervals in preview and final export. Enabling independently measures the immutable original's full SHA, exact decoded source PTS/exclusive final extent and every native YUV frame hash; no registered proxy needed or substituted. Requires bounded silent native explicitly tagged MOV/MP4, native-size exact rational record project and forward top-level clips. Unmanaged legacy source pixels preserved; optionally explicit current-quality scene-linear mode (linear_resample=true, input gamut0/transfer8 BT709, working Rec7090 or ACEScg3, SDR output gamut0/transfer1, no implicit retag, reference HLG/PQ/OCIO or display mapping): reviewed native left-sited limited-range YUV420P decoded directly to signed unbounded FLOAT32 using normalized Lanczos3, no unsigned intermediate. Managed-only explicit 10-bit yuv420p10le or yuv422p10le binds native little-endian 10-bit word hashes under version 2; 4:2:2 preserves native vertical chroma rows, all low code bits retained, no HDR acquisition inference. Explicit source_color=bt2020_hlg_scene additionally reviews native 10-bit BT2020nc/BT2020/arib-std-b67 per-picture color tags in version 3; inverse scene OETF only, signed reconstruction extension, no display OOTF or source reference-white scaling. Default source_color=bt709_sdr preserves older behavior. Managed-only creative profile: static integer x/y pixel offsets within one canvas extent (hard canvas crop), static opacity, and at most one native linear_grade with explicit matching gamut, bounded exposure/RGB gains/scalar offset and unity contrast/saturation. Set project auto_motion_blur=0 first; no masks, layer refs or other transforms. Managed-only constant forward speeds use canonical reduced rationals 1/4..4 (denominator <=1001), exact source half-open holds, no interpolation; record extent <=1000000 frames. Exact split_clip and absolute trim_clip preserve fractional native ticks, compound source-head edits refuse. Rejects stale content, ambiguous clocks, unsupported transforms, speed curves, reverse, nested or unflattened multicam. Disable explicitly to restore legacy picture conform while retaining the original-media pin. Atomic undoable project edit; no files written.",
    schema:obj(vec![("asset_id",s("original stable media-pool asset id; policy applies to every clip using this original")),("enabled",json!({"type":"boolean","description":"true reviews and enables; false explicitly removes policy (keeps full original pin)"})),("source_color",json!({"type":"string","enum":["bt709_sdr","bt2020_hlg_scene"],"description":"Explicit source signal on enable; omitted legacy BT709 SDR. HLG is scene-relative BT2020, no display OOTF."}))],&["asset_id","enabled"]),run:set}]
}
