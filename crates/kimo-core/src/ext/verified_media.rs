//! Explicit, exact-content original-media identity and atomic relink. No
//! heuristic candidate search or replacement, no source writes/deletions.
use super::kit::*;
use crate::{
    media_pins::{self, Pin},
    model::{Asset, Project},
    proxy::Fingerprint,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
const MAX_BATCH: usize = 128;
fn chosen(a: &Value, key: &str) -> Result<Vec<String>, String> {
    let arr = a
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} requires an explicit array of asset IDs"))?;
    if arr.is_empty() || arr.len() > MAX_BATCH {
        return Err(format!("{key} needs 1..{MAX_BATCH} asset IDs"));
    }
    let mut seen = BTreeSet::new();
    for v in arr {
        let id = v
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid asset ID")?;
        if !seen.insert(id.to_owned()) {
            return Err("duplicate asset ID in media pin operation".into());
        }
    }
    Ok(seen.into_iter().collect())
}
fn asset<'a>(p: &'a Project, id: &str) -> Result<&'a Asset, String> {
    p.assets
        .get(id)
        .filter(|a| a.id == id)
        .ok_or_else(|| format!("unknown or malformed original asset '{id}'"))
}
fn record<'a>(p: &'a Project, path: &str) -> Option<&'a crate::deps::DepRecord> {
    p.deps.as_ref().and_then(|d| d.get(path))
}
fn full_record(a: &Asset, path: &Path, pin: &Pin) -> crate::deps::DepRecord {
    crate::deps::DepRecord {
        kind: serde_json::to_value(crate::deps::asset_kind(&a.path))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "media".into()),
        rel_path: a.path.clone(),
        abs_hint: path.to_string_lossy().into_owned(),
        size: pin.bytes,
        sha256: pin.sha256.clone(),
        hash_mode: "full".into(),
        mtime: 0,
        status: "ok".into(),
    }
}
fn compare_prior(
    p: &Project,
    a: &Asset,
    path: &Path,
    fp: &Fingerprint,
) -> Result<&'static str, String> {
    let mut evidence = "current_online_original";
    if let Some(d) = record(p, &a.path) {
        if d.size != 0 && d.size != fp.stamp.bytes {
            return Err(format!(
                "recorded original '{}' byte size differs; do not re-pin changed footage",
                a.id
            ));
        }
        if !d.sha256.is_empty() {
            match d.hash_mode.as_str(){
                "full"=>{
                    if d.sha256!=fp.sha256{return Err(format!("recorded full identity of '{}' differs; do not re-pin changed footage",a.id))}
                    evidence="prior_full_dependency_verified";
                }
                "head_tail"=>{
                    // Match the historical partial evidence using a fresh
                    // read, never deps::hash_file's stat-keyed cache. A match
                    // proves those edge bytes only, not historical full bytes.
                    if fp.stamp.bytes<=crate::deps::HEAD_TAIL_ABOVE{return Err("malformed historical head-tail media record".into())}
                    let mut file=std::fs::File::open(path).map_err(|e|e.to_string())?;
                    let mut h=crate::deps::Sha256::new();h.update(&fp.stamp.bytes.to_le_bytes());
                    let mut b=vec![0;1<<20];file.read_exact(&mut b).map_err(|e|e.to_string())?;h.update(&b);
                    file.seek(SeekFrom::End(-(1<<20))).map_err(|e|e.to_string())?;file.read_exact(&mut b).map_err(|e|e.to_string())?;h.update(&b);
                    if h.finish_hex()!=d.sha256||crate::proxy::stamp(path)?!=fp.stamp{return Err(format!("historical head-tail evidence for '{}' differs; do not re-pin changed footage",a.id))}
                    evidence="prior_edges_only_verified_full_pin_observed_now";
                }
                _=>return Err(format!("original '{}' has an unrecognized historical hash mode; refusing to overwrite identity",a.id)),
            }
        }
    }
    if let Some(q) = p.proxies.entries.get(&a.id) {
        if q.source.sha256 != fp.sha256 || q.source.stamp.bytes != fp.stamp.bytes {
            return Err(format!("registered proxy proves a different original for '{}'; relink the verified source first",a.id));
        }
        evidence = "prior_proxy_source_full_identity_verified";
    }
    if let Some(pin) = p.editorial.pinned_media.get(&a.id) {
        media_pins::check_fingerprint(pin, fp, &a.id)?;
        evidence = "existing_full_pin_verified";
    }
    Ok(evidence)
}
/// Install identity of the actual immutable original checkout observed by
/// a native picture interpretation tool, without reopening the mutable
/// caller pathname for inspection. The caller must separately verify the
/// current authored original again before committing the candidate project.
pub(crate) fn pin_reviewed_snapshot(
    p: &mut Project,
    id: &str,
    original: &Path,
    member: &Path,
    fp: &Fingerprint,
) -> Result<(), String> {
    media_pins::validate(p)?;
    let a = asset(p, id)?.clone();
    if !crate::ext::verified_op1a_source::inspect_reviewed_member(p,&a,member)? && !crate::ext::aaf_tools::verified_external_edit::inspect_reviewed_member(p,&a,member)? && !crate::ext::verified_dng::inspect_reviewed_member(p, &a, member)? && !crate::ext::verified_dpx::inspect_reviewed_member(p, &a, member)? { media_pins::inspect(&a, member)?; }
    compare_prior(p, &a, member, fp)?;
    let pin = media_pins::make_pin(&a, fp)?;
    if let Some(existing) = p.editorial.pinned_media.get(id) {
        if existing != &pin {
            return Err("existing reviewed original pin differs".into());
        }
    } else {
        p.editorial.pinned_media.insert(id.to_owned(), pin.clone());
        p.deps
            .get_or_insert_with(BTreeMap::new)
            .insert(a.path.clone(), full_record(&a, original, &pin));
    }
    media_pins::validate(p)
}
fn native_identity(p:&Project,id:&str)->Result<Option<(PathBuf,Fingerprint)>,String>{
    if crate::ext::verified_op1a_source::registered_asset(p,id){crate::ext::verified_op1a_source::original_identity(p,id)}else if crate::ext::aaf_tools::verified_external_edit::registered_asset(p,id){crate::ext::aaf_tools::verified_external_edit::original_identity(p,id)}else{crate::ext::verified_dng::original_identity(p,id)}
}
fn native_fingerprint(p:&Project,a:&Asset,path:&Path)->Result<Option<Fingerprint>,String>{
    if crate::ext::verified_op1a_source::registered_asset(p,&a.id){crate::ext::verified_op1a_source::fingerprint_path(p,a,path)}else if crate::ext::aaf_tools::verified_external_edit::registered_asset(p,&a.id){crate::ext::aaf_tools::verified_external_edit::fingerprint_path(p,a,path)}else{crate::ext::verified_dng::fingerprint_path(p,a,path)}
}
fn reset_media(s: &mut Session) {
    s.cache = crate::render::Cache::new();
    s.fcache.clear();
    s.audio_decode_cache.clear();
}
fn pin(s: &mut Session, a: &Value) -> Result<Value, String> {
    media_pins::validate(&s.project)?;
    let ids = chosen(a, "asset_ids")?;
    let mut candidate = s.project.clone();
    let mut rows = vec![];
    let mut checked = Vec::new();
    let mut changed = 0;
    for id in ids {
        crate::guard::check();
        let a = asset(&s.project, &id)?;
        let (path,fp)=if let Some(pair)=native_identity(&s.project,&id)?{pair}else{let path=media_pins::resolved_original(&s.project,a)?;let fp=crate::proxy::fingerprint(&path)?;(path,fp)};
        if !crate::ext::verified_op1a_source::inspect_reviewed_member(&s.project,a,&path)? && !crate::ext::aaf_tools::verified_external_edit::inspect_reviewed_member(&s.project,a,&path)? && !crate::ext::verified_dng::inspect_reviewed_member(&s.project, a, &path)? && !crate::ext::verified_dpx::inspect_reviewed_member(&s.project, a, &path)? { media_pins::inspect(a, &path)?; }
        let origin = compare_prior(&s.project, a, &path, &fp)?;
        let pin = if crate::ext::aaf_tools::verified_external_edit::is_document_asset(&s.project,&id){
            media_pins::make_reviewed_aaf_document_pin(a,&fp)?
        }else{media_pins::make_pin(a, &fp)?};
        if let Some(existing) = candidate.editorial.pinned_media.get(&id) {
            if existing != &pin {
                return Err(format!("existing pin of '{id}' differs; no implicit repin"));
            }
        } else {
            candidate
                .editorial
                .pinned_media
                .insert(id.clone(), pin.clone());
            candidate
                .deps
                .get_or_insert_with(BTreeMap::new)
                .insert(a.path.clone(), full_record(a, &path, &pin));
            changed += 1;
        }
        rows.push(json!({"asset_id":id,"path":a.path,"bytes":pin.bytes,"sha256":pin.sha256,"identity_evidence":origin}));
        checked.push((id, path, fp));
    }
    media_pins::validate(&candidate)?;
    for (id,path,fp) in &checked {
        let now=if let Some((_,fp))=native_identity(&s.project,id)?{fp}else{crate::proxy::fingerprint(path)?};
        if now.sha256 != fp.sha256 || now.stamp != fp.stamp {
            return Err("original changed while establishing pins; no pins written".into());
        }
    }
    if changed > 0 {
        s.project = candidate;
        reset_media(s);
    }
    Ok(
        json!({"pinned":changed,"items":rows,"project_changed":changed>0,"no_history":changed==0,"note":"Full pin establishes currently observed local file bytes. A prior edge-only hash is not proof of historical whole-file identity. Pinned media always uses the verified original for picture preview and export."}),
    )
}
fn verify(s: &mut Session, a: &Value) -> Result<Value, String> {
    media_pins::validate(&s.project)?;
    let ids = if a.get("asset_ids").is_some() {
        chosen(a, "asset_ids")?
    } else {
        s.project.editorial.pinned_media.keys().cloned().collect()
    };
    let mut rows = Vec::new();
    let mut ok = 0;
    let mut off = 0;
    let mut changed = 0;
    for id in ids {
        crate::guard::check();
        let a = asset(&s.project, &id)?;
        let pin = s
            .project
            .editorial
            .pinned_media
            .get(&id)
            .ok_or_else(|| format!("asset '{id}' has no explicit original pin"))?;
        let native=native_identity(&s.project,&id);
        match native.as_ref().map_err(Clone::clone).and_then(|v|match v{Some((path,_))=>Ok(path.clone()),None=>media_pins::resolved_original(&s.project,a)}) {
            Err(e) => {
                off += 1;
                rows.push(json!({"asset_id":id,"path":a.path,"status":"offline","expected_sha256":pin.sha256,"error":e}));
            }
            Ok(path) => {
                let fp=match native{Ok(Some((_,fp)))=>Ok(fp),Ok(None)=>crate::proxy::fingerprint(&path),Err(e)=>Err(e)};
                match fp {
                    Ok(fp) if fp.sha256 == pin.sha256 && fp.stamp.bytes == pin.bytes => {
                        ok += 1;
                        rows.push(json!({"asset_id":id,"path":a.path,"status":"verified","sha256":fp.sha256,"bytes":fp.stamp.bytes}));
                    }
                    Ok(fp) => {
                        changed += 1;
                        rows.push(json!({"asset_id":id,"path":a.path,"status":"changed","expected_sha256":pin.sha256,"actual_sha256":fp.sha256,"bytes":fp.stamp.bytes}));
                    }
                    Err(e) => {
                        off += 1;
                        rows.push(json!({"asset_id":id,"path":a.path,"status":"unreadable","expected_sha256":pin.sha256,"error":e}));
                    }
                }
            }
        }
    }
    Ok(
        json!({"verified":ok,"offline_or_unreadable":off,"changed":changed,"items":rows,"project_changed":false}),
    )
}
fn unpin(s: &mut Session, a: &Value) -> Result<Value, String> {
    let ids = chosen(a, "asset_ids")?;
    let mut candidate = s.project.clone();
    for id in &ids {
        if candidate.editorial.pinned_media.remove(id).is_none() {
            return Err(format!("asset '{id}' has no original pin"));
        }
    }
    media_pins::validate(&candidate)?;
    s.project = candidate;
    reset_media(s);
    Ok(
        json!({"unpinned":ids,"retained_prior_full_dependency_records":true,"project_changed":true,"note":"Only explicit pin metadata was removed. Media files and historical full dependency evidence remain; future ordinary workflow no longer has this pin's verified-original-only rendering guarantee."}),
    )
}
#[derive(Clone)]
struct Row {
    id: String,
    new_path: PathBuf,
    pin: Pin,
    fp: Fingerprint,
    adopted: bool,
}
struct Plan {
    token: String,
    rows: Vec<Row>,
    report: Value,
}
fn candidate_extension(text:&str,aaf_document:bool)->Result<String,String>{
    if aaf_document{media_pins::reviewed_aaf_document_extension(text)}else{media_pins::extension(text)}
}
fn native_candidate(text: &str,aaf_document:bool) -> Result<PathBuf, String> {
    if text.len() > 4096 || text.contains('\0') {
        return Err("invalid candidate path".into());
    }
    candidate_extension(text,aaf_document)?;
    let p = Path::new(text);
    if text.to_ascii_lowercase().ends_with(".dng") { let m=std::fs::symlink_metadata(p).map_err(|e|e.to_string())?; if !m.is_file()||m.file_type().is_symlink(){return Err("verified DNG relink requires a regular nonsymlink source".into())} #[cfg(windows)] {use std::os::windows::fs::MetadataExt;if m.file_attributes()&0x400!=0{return Err("verified DNG relink refuses reparse source".into())}} }
    if !p.is_absolute() {
        return Err("verified relink requires explicit absolute native file paths".into());
    }
    let q = p
        .canonicalize()
        .map_err(|e| format!("candidate '{}' unavailable: {e}", p.display()))?;
    if !q.is_file() {
        return Err("verified relink candidate is not a regular file".into());
    }
    let shown = q.to_str().ok_or("candidate path is not valid UTF-8")?;
    if candidate_extension(shown,aaf_document)? != candidate_extension(text,aaf_document)? {
        return Err("candidate symlink changes original media interpretation".into());
    }
    Ok(q)
}
fn expected(p: &Project, a: &Asset, allow: bool) -> Result<(Pin, bool), String> {
    if let Some(pin) = p.editorial.pinned_media.get(&a.id) {
        return Ok((pin.clone(), false));
    }
    if !allow {
        return Err(format!("asset '{}' has no explicit original pin; pin it while online or explicitly adopt its prior full dependency identity",a.id));
    }
    let d=record(p,&a.path).filter(|d|d.hash_mode=="full"&&d.size>0&&d.sha256.len()==64&&d.sha256.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))
        .ok_or_else(||format!("asset '{}' has no trustworthy recorded full-file SHA-256; filename/size, proxy-only or head-tail evidence cannot be adopted",a.id))?;
    if p.proxies
        .entries
        .get(&a.id)
        .is_some_and(|q| q.source.sha256 != d.sha256 || q.source.stamp.bytes != d.size)
    {
        return Err("recorded source and proxy original identities disagree".into());
    }
    Ok((
        Pin {
            sha256: d.sha256.clone(),
            bytes: d.size,
            extension: media_pins::extension(&a.path)?,
            width: a.width,
            height: a.height,
            duration: a.duration,
            fps: a.fps,
        },
        true,
    ))
}
fn plan(p: &Project, a: &Value) -> Result<Plan, String> {
    media_pins::validate(p)?;
    let paths = a
        .get("paths")
        .and_then(Value::as_object)
        .ok_or("paths requires an explicit asset-ID to original-path object")?;
    if paths.is_empty() || paths.len() > MAX_BATCH {
        return Err(format!(
            "paths needs 1..{MAX_BATCH} original asset mappings"
        ));
    }
    let allow = match a.get("adopt_recorded_full_hash") {
        None => false,
        Some(v) => v
            .as_bool()
            .ok_or("adopt_recorded_full_hash must be boolean")?,
    };
    let mut rows = Vec::new();
    let mut reports = Vec::new();
    let mut commitments = Vec::new();
    for (id, text) in paths {
        crate::guard::check();
        let old = asset(p, id)?;
        let (pin, adopted) = expected(p, old, allow)?;
        let supplied=text.as_str().ok_or("candidate path must be a string")?;
        let pre=if crate::ext::verified_op1a_source::registered_asset(p,id)||crate::ext::aaf_tools::verified_external_edit::registered_asset(p,id){let fp=native_fingerprint(p,old,Path::new(supplied))?.ok_or("reviewed source binding missing")?;media_pins::check_fingerprint(&pin,&fp,id)?;Some(fp)}else{None};
        let aaf_document=crate::ext::aaf_tools::verified_external_edit::is_document_asset(p,id);
        let candidate = native_candidate(supplied,aaf_document)?;
        let shown = candidate
            .to_str()
            .ok_or("candidate path is not valid UTF-8")?;
        if candidate_extension(shown,aaf_document)? != pin.extension {
            return Err(format!(
                "candidate extension differs from pinned original '{}'",
                id
            ));
        }
        // Check size first, then whole-file SHA uncached. Never fall back to
        // name or size even when no alternative candidate exists.
        let st = crate::proxy::stamp(&candidate)?;
        if st.bytes != pin.bytes {
            return Err(format!(
                "candidate byte size differs for '{id}'; not original"
            ));
        }
        let fp=if let Some(fp)=native_fingerprint(p,old,&candidate)?{fp}else{if matches!(pin.extension.as_str(),"dng"|"kimoyuv10"){return Err("native DNG/OP1a relink requires existing reviewed source binding".into())}crate::proxy::fingerprint(&candidate)?};
        media_pins::check_fingerprint(&pin, &fp, id)?;
        if pre.as_ref().is_some_and(|v|v.sha256!=fp.sha256||v.stamp!=fp.stamp){return Err("OP1a candidate changed through native path resolution".into())}
        if !crate::ext::verified_op1a_source::inspect_reviewed_member(p,old,&candidate)? && !crate::ext::aaf_tools::verified_external_edit::inspect_reviewed_member(p,old,&candidate)? && !crate::ext::verified_dng::inspect_reviewed_member(p,old,&candidate)? && !crate::ext::verified_dpx::inspect_reviewed_member(p, old, &candidate)? { media_pins::inspect(old, &candidate)?; }
        if let Some(d) = record(p, shown) {
            if d.size != 0 && d.size != pin.bytes
                || (!d.sha256.is_empty() && (d.hash_mode != "full" || d.sha256 != pin.sha256))
            {
                return Err(format!("existing dependency identity at relink target '{shown}' conflicts with verified source '{id}'"));
            }
        }
        for (other_id, other_pin) in &p.editorial.pinned_media {
            if other_id == id {
                continue;
            }
            let other = &p.assets[other_id];
            if Path::new(&p.resolve(&other.path))
                .canonicalize()
                .ok()
                .as_ref()
                == Some(&candidate)
                && (other_pin.sha256 != pin.sha256 || other_pin.bytes != pin.bytes)
            {
                return Err(format!("candidate path is already referenced by a different pinned original '{other_id}'"));
            }
        }
        if crate::proxy::stamp(&candidate)? != fp.stamp {
            return Err("candidate changed while verifying exact original".into());
        }
        let proxy = p.proxies.entries.get(id);
        reports.push(json!({"asset_id":id,"old_path":old.path,"new_path":shown,"sha256":pin.sha256,"bytes":pin.bytes,
            "source_geometry":{"width":pin.width,"height":pin.height,"duration":pin.duration,"fps":pin.fps},
            "identity_origin":if adopted{"prior_full_dependency_record"}else{"explicit_original_pin"},
            "path_changed":old.path!=shown,"registered_proxy_detached":proxy.is_some()&&old.path!=shown}));
        commitments.push(json!({"asset":old,"pin":pin,"candidate_path":shown,"candidate_stamp":fp.stamp,"adopted":adopted,
            "prior_dependency":record(p,&old.path),"target_dependency":record(p,shown),"proxy":proxy}));
        rows.push(Row {
            id: id.clone(),
            new_path: candidate,
            pin,
            fp,
            adopted,
        });
    }
    let token = crate::deps::sha256_hex(
        &serde_json::to_vec(
            &json!({"version":1,"rows":commitments,"adopt_recorded_full_hash":allow}),
        )
        .map_err(|e| e.to_string())?,
    );
    Ok(Plan {
        token: token.clone(),
        rows,
        report: json!({"plan_id":token,"items":reports,"verified_count":paths.len(),"project_changed":false,"note":"Only exact full original bytes and unchanged imported geometry/clock are eligible. No candidate search or implicit replacement. All mappings are revalidated before one atomic path-only edit."}),
    })
}
fn preview(s: &mut Session, a: &Value) -> Result<Value, String> {
    Ok(plan(&s.project, a)?.report)
}
fn apply(s: &mut Session, a: &Value) -> Result<Value, String> {
    let wanted = str_arg(a, "plan_id")?;
    if wanted.len() != 64 || !wanted.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("plan_id must be the SHA-256 returned by plan_verified_media_relink".into());
    }
    let planned = plan(&s.project, a)?;
    if planned.token != wanted {
        return Err(
            "verified media relink plan is stale; replan current candidate and asset identity"
                .into(),
        );
    }
    let mut candidate = s.project.clone();
    let mut changed = 0;
    let mut detached = vec![];
    for row in &planned.rows {
        let dest = candidate
            .assets
            .get_mut(&row.id)
            .ok_or("asset missing during relink")?;
        let path = row.new_path.to_str().ok_or("non-UTF8 verified path")?;
        if dest.path != path {
            dest.path = path.into();
            if let Some(q) = candidate.proxies.entries.remove(&row.id) {
                detached.push(json!({"asset_id":row.id,"retained_proxy_file":q.path}));
            }
            changed += 1;
        }
        if row.adopted {
            candidate
                .editorial
                .pinned_media
                .insert(row.id.clone(), row.pin.clone());
        }
        // Preserve previous full dependency records; other live and history
        // references may still carry their old path spellings. The relocated
        // asset gets its matching full record at the new absolute path.
        candidate.deps.get_or_insert_with(BTreeMap::new).insert(
            dest.path.clone(),
            full_record(dest, &row.new_path, &row.pin),
        );
    }
    media_pins::validate(&candidate)?;
    for row in &planned.rows {
        let now=if let Some(fp)=native_fingerprint(&candidate,&candidate.assets[&row.id],&row.new_path)?{fp}else{crate::proxy::fingerprint(&row.new_path)?};
        if now.sha256 != row.fp.sha256 || now.stamp != row.fp.stamp {
            return Err(
                "verified candidate changed before atomic media relink; no paths modified".into(),
            );
        }
    }
    let adopted = planned.rows.iter().filter(|r| r.adopted).count();
    let did = changed > 0 || adopted > 0;
    if did {
        s.project = candidate;
        reset_media(s);
    }
    let mut result = planned.report;
    result["project_changed"] = json!(did);
    result["relinked"] = json!(changed);
    result["adopted_full_pins"] = json!(adopted);
    result["detached_proxies"] = json!(detached);
    result["no_history"] = json!(!did);
    Ok(result)
}
fn map_schema() -> Value {
    json!({"type":"object","description":"explicit asset_id to absolute native original candidate file path; no search","additionalProperties":{"type":"string"}})
}
pub fn commands() -> Vec<Command> {
    let opts = vec![
        ("paths", map_schema()),
        (
            "adopt_recorded_full_hash",
            json!({"type":"boolean","description":"default false; explicitly establish a pin from existing trustworthy full-file dependency SHA-256 when old original is offline; never partial/name/size"}),
        ),
    ];
    let mut confirm = opts.clone();
    confirm.push((
        "plan_id",
        s("plan SHA-256 with exactly the same mapping/options"),
    ));
    let ids = json!({"type":"array","items":{"type":"string"},"description":"explicit media-pool original asset IDs"});
    vec![
        Command{name:"pin_original_media",description:"Record uncached full SHA-256 and source geometry for explicit online original media assets. No file writes; refuse conflicting prior identities, preserve stable asset IDs and opt into verified-original rendering.",mutates:true,schema:obj(vec![("asset_ids",ids.clone())],&["asset_ids"]),run:pin},
        Command{name:"verify_original_media",description:"Report full uncached SHA-256 verification, changed or offline status for pinned originals. Read-only; omitted asset_ids verifies all pins, not just mounted timeline clips.",mutates:false,schema:obj(vec![("asset_ids",ids.clone())],&[]),run:verify},
        Command{name:"unpin_original_media",description:"Explicitly remove selected strict original-media pins while retaining full historical dependency records and media files. Ends the verified-original-only rendering restriction for those IDs.",mutates:true,schema:obj(vec![("asset_ids",ids)],&["asset_ids"]),run:unpin},
        Command{name:"plan_verified_media_relink",description:"Plan exact SHA-256 verified original relink from explicit asset-ID to path mappings. Refuse same-name/size decoys, preserve source clocks and report proxies to detach. Read-only.",mutates:false,schema:obj(opts,&["paths"]),run:preview},
        Command{name:"apply_verified_media_relink",description:"Apply a confirmed byte-identical original relink plan atomically, preserving media-pool IDs and source clocks. Rehash all candidates, reject stale identity, detach obsolete proxy records without deleting files, one undo.",mutates:true,schema:obj(confirm,&["paths","plan_id"]),run:apply}
    ]
}
