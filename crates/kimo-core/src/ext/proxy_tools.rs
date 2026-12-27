//! Proxy lifecycle commands; originals remain the authoritative media references.
use super::kit::*;

fn flag(a: &Value, key: &str, default: bool) -> Result<bool, String> {
    match a.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("{key} must be a boolean")),
    }
}
fn rows(ss: &Session, deep: bool) -> Vec<Value> {
    ss.project
        .proxies
        .entries
        .keys()
        .map(|id| crate::proxy::status(&ss.project, id, deep))
        .collect()
}
pub fn commands() -> Vec<Command> {
    vec![
        Command { name:"proxy_generate", description:"Generate and register a disposable, intra-frame H.264 MP4 preview proxy for one imported video asset. Validates every source/output timestamp, frame count, rational rate, aspect ratio and SHA256. Opaque 8-bit SDR, square pixels, zero-start CFR only (1..240 fps, at most 216000 frames). Never overwrites files; parent directory must exist. Cancellable with bounded timeout. One undo step detaches the proxy but leaves its file. Enable with proxy_set_enabled. Exports, audio and analysis always use originals.", mutates:true,
            schema:obj(vec![("asset_id",s("imported video asset")),("path",s("new .mp4 output; existing parent directory")),("max_side",json!({"type":"integer","minimum":64,"maximum":4096,"description":"maximum proxy side; default 960; exact source aspect preserved"})),("timeout_seconds",json!({"type":"integer","minimum":1,"maximum":3600,"description":"subprocess deadline budget; default 300 seconds"}))],&["asset_id","path"]),
            run:|ss,a| { let id = str_arg(a,"asset_id")?.to_string();
                if crate::proxy::verified::has_binding(&ss.project,&id){return Err("explicit verified proxy binding exists; detach it before requesting an ordinary proxy".into());}
                let bound = a.get("max_side").map(|v| v.as_u64().ok_or("max_side must be a positive integer")).transpose()?.unwrap_or(960);
                let seconds = a.get("timeout_seconds").map(|v| v.as_u64().ok_or("timeout_seconds must be an integer")).transpose()?.unwrap_or(300);
                if !(1..=3600).contains(&seconds) || bound>4096 { return Err("invalid proxy bounds".into()); }
                let q = crate::proxy::generate(&ss.project,&id,str_arg(a,"path")?,bound as u32,std::time::Duration::from_secs(seconds.min(crate::guard::limits().export_timeout_s)))?;
                ss.project.proxies.entries.insert(id.clone(),q);
                Ok(json!({"proxy":crate::proxy::status(&ss.project,&id,false),"originals_on_export":true}))
            } },
        Command { name:"proxy_generate_verified", description:"Generate a verified lossless all-intra native-resolution preview proxy for one original CFR video. Compares every decoded native picture hash and timestamp, preserves explicit SDR color metadata, and binds full original/proxy SHA-256. Supported square-pixel YUV420P SDR exact source/project CFR only; VFR refused. Enabled preview rechecks both originals and proxy bytes, all final exports and analysis use originals.",mutates:true,
            schema:obj(vec![("asset_id",s("imported unpinned original movie")),("path",s("new .mp4 output; no overwrite")),("timeout_seconds",json!({"type":"integer","minimum":1,"maximum":3600}))],&["asset_id","path"]),
            run:|ss,a|{
                let id=str_arg(a,"asset_id")?.to_owned();
                let secs=a.get("timeout_seconds").map(|v|v.as_u64().ok_or("timeout_seconds must be an integer")).transpose()?.unwrap_or(300);
                if !(1..=3600).contains(&secs){return Err("verified proxy timeout must be 1..3600 seconds".into());}
                let q=crate::proxy::verified::generate(&ss.project,&id,str_arg(a,"path")?,std::time::Duration::from_secs(secs.min(crate::guard::limits().export_timeout_s)))?;
                ss.project.proxies.entries.insert(id.clone(),q);
                ss.cache=crate::render::Cache::new();ss.fcache.clear();
                Ok(json!({"proxy":crate::proxy::status(&ss.project,&id,true),"originals_on_export":true}))
            }},
        Command{name:"proxy_generate_verified_vfr",description:"Generate an explicit verified native VFR lossless intra preview proxy. Preserves exact original PTS intervals and per-ordinal decoded picture hashes; this binding is never used by project-rate timeline, export or analysis. Use proxy_preview_verified_vfr for exact source-tick or native ordinal viewing.",mutates:true,
            schema:obj(vec![("asset_id",s("unmanaged unpinned imported VFR native movie")),("path",s("new .mp4 destination, never overwrite")),("timeout_seconds",json!({"type":"integer","minimum":1,"maximum":3600}))],&["asset_id","path"]),
            run:|ss,a|{
                let id=str_arg(a,"asset_id")?.to_owned();
                let secs=a.get("timeout_seconds").map(|v|v.as_u64().ok_or("timeout_seconds must be an integer")).transpose()?.unwrap_or(300);
                if !(1..=3600).contains(&secs){return Err("VFR verified proxy timeout must be 1..3600".into());}
                let q=crate::proxy::verified::generate_vfr(&ss.project,&id,str_arg(a,"path")?,std::time::Duration::from_secs(secs.min(crate::guard::limits().export_timeout_s)))?;
                ss.project.proxies.entries.insert(id.clone(),q);ss.cache=crate::render::Cache::new();ss.fcache.clear();
                Ok(json!({"proxy":crate::proxy::status(&ss.project,&id,true),"originals_on_export":true,"explicit_native_preview_only":true}))
            }},
        Command{name:"proxy_preview_verified_vfr",description:"Read one proved native VFR proxy picture by exact original source tick or ordinal. Rechecks both full file identities and the selected decoded YUV hash; returns a native-size SDR PNG and half-open source PTS interval. Does not use the project-rate timeline or render cache.",mutates:false,
            schema:obj(vec![("asset_id",s("asset with explicit verified VFR binding")),("source_tick",json!({"description":"exact source tick as nonnegative integer or decimal string; exclusive final out refused","oneOf":[{"type":"integer","minimum":0},{"type":"string","pattern":"^[0-9]{1,13}$"}]})),("ordinal",json!({"type":"integer","minimum":0,"description":"zero-based original native picture ordinal"})),("path",s("new native-size .png output; no overwrite"))],&["asset_id","path"]),
            run:|ss,a|{
                let tick=a.get("source_tick").map(|v|v.as_i64().or_else(||v.as_str().filter(|s|!s.is_empty()&&s.len()<=13&&s.bytes().all(|b|b.is_ascii_digit()))?.parse().ok()).ok_or("source_tick must be an exact integer or decimal tick string")).transpose()?;
                let ordinal=a.get("ordinal").map(|v|v.as_u64().and_then(|i|usize::try_from(i).ok()).ok_or("ordinal must be nonnegative integer")).transpose()?;
                let result=crate::proxy::verified::preview_vfr(&ss.project,str_arg(a,"asset_id")?,tick,ordinal,str_arg(a,"path")?)?;
                ss.media.push(crate::commands::Media{path:result["path"].as_str().unwrap_or_default().into(),w:result["width"].as_u64().unwrap_or(0)as u32,h:result["height"].as_u64().unwrap_or(0)as u32,mime:"image/png"});Ok(result)
            }},
        Command{name:"proxy_preview_verified_vfr_clip",description:"Explicit native point-in-time source monitor for one plain top-level verified VFR picture clip at an exact zero-based project record frame. Maps the authored trim to a rational original source tick and true half-open original PTS ordinal; returns a new native-size SDR PNG, full-content-verified source picture and exact rational mapping receipt. Refuses retimes, transformed/managed clips or off-lattice/out-of-range trims. This is not a timeline composite and never substitutes ordinary preview, audio, analysis or final render.",mutates:false,
            schema:obj(vec![("clip_id",s("stable selected top-level media clip ID, not a time-based search")),("record_frame",json!({"type":"integer","minimum":0,"maximum":2147483647,"description":"zero-based absolute project picture-frame index; clip out is exclusive"})),("path",s("new native-size .png source monitor output; no overwrite"))],&["clip_id","record_frame","path"]),
            run:|ss,a|{
                let record=a.get("record_frame").and_then(Value::as_i64).filter(|n|(0..=i64::from(i32::MAX)).contains(n)).ok_or("record_frame must be an exact nonnegative bounded integer")?;
                let result=crate::proxy::verified::preview_vfr_clip(&ss.project,str_arg(a,"clip_id")?,record,str_arg(a,"path")?)?;
                ss.media.push(crate::commands::Media{path:result["path"].as_str().unwrap_or_default().into(),w:result["width"].as_u64().unwrap_or(0)as u32,h:result["height"].as_u64().unwrap_or(0)as u32,mime:"image/png"});Ok(result)
            }},
        Command{name:"proxy_preview_verified_vfr_track",description:"Explicit silent cut-track draft preview from registered verified native VFR proxies. Select one active monoraster, same-color plain picture track and a contiguous half-open absolute record range (1..240 frames). For every record frame maps exact rational source ticks to immutable original native PTS ordinals, deduplicates selected native pictures and verifies every output hash/record timestamp before publishing a new lossless all-intra MP4. No project compositor, ordinary playback proxy fallback, audio, analysis or final-delivery substitution. Refuses stale sources/proxies, gaps, overlaps, retimes, transforms, or incompatible color/raster.",mutates:false,
            schema:obj(vec![("track_id",s("selected active top-level cut-only picture track")),("record_in_frame",json!({"type":"integer","minimum":0,"maximum":2147483647})),("record_out_exclusive_frame",json!({"type":"integer","minimum":1,"maximum":2147483647})),("path",s("new .mp4 draft destination; no overwrite"))],&["track_id","record_in_frame","record_out_exclusive_frame","path"]),
            run:|ss,a|{
                let i=a.get("record_in_frame").and_then(Value::as_i64).ok_or("record_in_frame must be an exact integer")?;
                let o=a.get("record_out_exclusive_frame").and_then(Value::as_i64).ok_or("record_out_exclusive_frame must be an exact integer")?;
                crate::proxy::verified::preview_vfr_track(&ss.project,str_arg(a,"track_id")?,i,o,str_arg(a,"path")?)
            }},
        Command { name:"proxy_list", description:"List registered preview proxies with missing/changed source or proxy states, preview eligibility, dimensions, frame rate, counts and sizes. Ordinary proxies use fast size/mtime checks; verified bindings always recheck full SHA256. Read-only.", mutates:false,
            schema:obj(vec![],&[]),run:|ss,_| Ok(json!({"enabled":ss.project.proxies.enabled,"proxies":rows(ss,false),"originals_on_export":true,"audio_from_originals":true})) },
        Command { name:"proxy_jobs", description:"List the automatic background proxy jobs for this project's media. Heavy imports (about 4K and up, 10 minutes or longer, or long-GOP phone footage) queue an edit proxy for previews and a short-GOP analysis proxy, built in the background; each row has asset_ids, path, state (queued, checking, building, ready, skipped, unsupported, failed), progress 0..1, stage, reasons, edit_proxy, analysis_proxy, note and error. Ready edit proxies are used by render_frame PNG and preview_range automatically; exports, audio and analysis keep originals. Read-only; progress also streams as engine events of type proxy.", mutates:false,
            schema:obj(vec![],&[]),run:|ss,_| Ok(json!({"enabled":crate::auto_proxy::enabled(),"jobs":crate::auto_proxy::list(&ss.project),"originals_on_export":true})) },
        Command { name:"proxy_set_enabled", description:"Enable/disable proxy use in render_frame PNG and preview_range. Undoable project preference; unavailable/stale ordinary proxies fall back to originals, but selected verified proxies refuse stale identities. Managed-color projects bypass proxies. All export, audio, tracking and analysis paths keep originals.", mutates:true,
            schema:obj(vec![("enabled",json!({"type":"boolean","description":"use eligible proxies in editing previews"}))],&["enabled"]),run:|ss,a| { let enabled=a.get("enabled").and_then(Value::as_bool).ok_or("enabled must be a boolean")?; ss.project.proxies.enabled=enabled; Ok(json!({"enabled":enabled,"proxies":rows(ss,false)})) } },
        Command { name:"proxy_remove", description:"Detach one proxy from the project in one undoable step. Keeps the proxy file on disk and never changes/deletes original media. Undo can restore the binding.", mutates:true,
            schema:obj(vec![("asset_id",s("asset whose proxy should be detached"))],&["asset_id"]),run:|ss,a| { let id=str_arg(a,"asset_id")?; let q=ss.project.proxies.entries.remove(id).ok_or("no registered proxy for asset")?; Ok(json!({"asset_id":id,"detached":true,"retained_file":q.path})) } },
        Command { name:"proxy_validate", description:"Validate all registered proxies or one asset. Deep (default true) performs uncached SHA256 source/proxy verification, including changes preserving size and mtime; false uses fast stat fingerprints for ordinary proxies; verified profiles always recheck complete hashes. Read-only. Identical relocated copies can be rebound using proxy_relink.", mutates:false,
            schema:obj(vec![("asset_id",s("optional single asset")),("deep",json!({"type":"boolean","description":"full uncached hashes; default true"}))],&[]),run:|ss,a| { let deep=flag(a,"deep",true)?; let result=if a.get("asset_id").is_some() { vec![crate::proxy::status(&ss.project,str_arg(a,"asset_id")?,deep)] } else { rows(ss,deep) }; Ok(json!({"deep":deep,"proxies":result})) } },
        Command { name:"proxy_relink", description:"Recover a missing/moved proxy by binding a byte-identical copy. Rehashes both original and replacement against the recorded SHA256; rejects different media. Refreshes fingerprints after relocation/collection. Undoable; no files written/deleted.", mutates:true,
            schema:obj(vec![("asset_id",s("asset with a registered proxy")),("path",s("existing byte-identical proxy copy"))],&["asset_id","path"]),run:|ss,a| {
                let id=str_arg(a,"asset_id")?.to_string(); let p=&ss.project;
                let mut q=p.proxies.entries.get(&id).ok_or("no registered proxy for asset")?.clone();
                if q.verified_cfr.is_some()||q.verified_vfr.is_some(){
                    let path=std::path::PathBuf::from(p.resolve(str_arg(a,"path")?));
                    crate::proxy::verified::rebind(p,&id,&mut q,&path)?;
                    ss.project.proxies.entries.insert(id.clone(),q);
                    ss.cache=crate::render::Cache::new();ss.fcache.clear();
                    return Ok(json!({"proxy":crate::proxy::status(&ss.project,&id,true)}));
                }
                let asset=p.assets.get(&id).ok_or("no such asset")?;
                let source=crate::proxy::fingerprint(std::path::Path::new(&p.resolve(&asset.path)))?;
                let path=std::path::PathBuf::from(p.resolve(str_arg(a,"path")?)).canonicalize().map_err(|e| e.to_string())?;
                if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")) { return Err("proxy replacement must retain the .mp4 extension".into()); } let proxy=crate::proxy::fingerprint(&path)?;
                if source.sha256!=q.source.sha256 || proxy.sha256!=q.proxy.sha256 { return Err("proxy_relink requires byte-identical source and proxy media; regenerate for changed footage".into()); }
                q.source=source; q.proxy=proxy; q.path=path.to_string_lossy().into_owned(); ss.project.proxies.entries.insert(id.clone(),q);
                Ok(json!({"proxy":crate::proxy::status(&ss.project,&id,false)}))
            } },
    ]
}
