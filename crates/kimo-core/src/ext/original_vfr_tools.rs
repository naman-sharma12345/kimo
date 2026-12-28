//! Explicit original-native presentation interpretation for actual timeline delivery.
use super::kit::*;
fn set(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "asset_id")?;
    let enabled = a
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or("explicit enabled boolean is required")?;
    let (p, r) = crate::render::original_vfr::set_conform(&ss.project, id, enabled)?;
    ss.project = p;
    ss.cache = crate::render::Cache::new();
    ss.fcache.clear();
    ss.audio_decode_cache.clear();
    Ok(r)
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"set_original_vfr_conform",mutates:true,
    description:"Explicitly interpret all timeline picture clips using one original asset by its verified native half-open VFR presentation intervals, including actual final render/export and ordinary preview. Enabling independently measures the immutable original's full SHA, exact decoded source PTS/exclusive final extent and every native YUV frame hash; no registered proxy needed or substituted. Requires bounded silent native tagged SDR MOV/MP4, native-size unmanaged exact rational record project and plain forward top-level clips. Exact record/source trim lattice supports fractional native-tick splits; refuses stale content, ambiguous clocks, unsupported transforms, retimes, nested or unflattened multicam. Disable explicitly to restore legacy picture conform while retaining the original-media pin. Atomic undoable project edit; no files written.",
    schema:obj(vec![("asset_id",s("original stable media-pool asset id; policy applies to every clip using this original")),("enabled",json!({"type":"boolean","description":"true reviews and enables; false explicitly removes policy (keeps full original pin)"}))],&["asset_id","enabled"]),run:set}]
}
