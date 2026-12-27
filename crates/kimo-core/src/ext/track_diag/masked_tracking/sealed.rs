//! Sealed multi-plane acquisition. One read-only private verified native
//! stream, independent per-plane binary masks, LK states and held-out gates.
//! No partial track publication or false promotion of legacy measurements.
use super::*;
use std::collections::BTreeSet;

const MAX_BATCH_WORK: u64 = 1_400_000_000;

#[derive(Clone, serde::Serialize)]
pub(in crate::ext::track_diag) struct Evidence {
    pub(in crate::ext::track_diag) batch_id: String,
    pub(in crate::ext::track_diag) plane_id: String,
    pub(in crate::ext::track_diag) source_sha256: String,
    pub(in crate::ext::track_diag) profile: &'static str,
    pub(in crate::ext::track_diag) acquisition_sha256: String,
}
pub(in crate::ext::track_diag) fn command() -> Command {
    // Reuse the exact existing per-plane schema/ranges. Shared source/time
    // arguments belong only to the outer batch, with no implicit overrides.
    let mut plane = super::command().schema;
    let shared = ["clip_id", "expect_source_sha256", "start", "end"];
    for k in shared {
        plane["properties"].as_object_mut().unwrap().remove(k);
    }
    plane["properties"]["id"] = json!({"type":"string","minLength":1,"maxLength":64,"description":"unique reviewed plane role ID"});
    let required = plane["required"].as_array_mut().unwrap();
    required.retain(|v| !shared.iter().any(|k| v.as_str() == Some(*k)));
    required.push(json!("id"));
    let mut schema = obj(
        vec![
            (
                "clip_id",
                s("isolated raw native managed FFV1 Matroska shot"),
            ),
            (
                "expect_source_sha256",
                s("reviewed full SHA256 of actual original; optional existing pin must match"),
            ),
            ("start", json!({"type":"integer","minimum":0,"maximum":510})),
            (
                "end",
                json!({"type":"integer","minimum":1,"maximum":511,"description":"inclusive; 2..120 frames measured from one private native source"}),
            ),
            (
                "planes",
                json!({"type":"array","minItems":2,"maxItems":4,"items":plane}),
            ),
        ],
        &["clip_id", "expect_source_sha256", "start", "end", "planes"],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"track_features_masked_set",description:"Measure 2..4 independently authored planar ROIs from one private immutable SHA-verified FFV1 Matroska source stream (≤256MiB). Native full-resolution RGB/gray CFR on exact original registered clock; each plane has its own binary SHA masks, hidden-zero/AND-reduced pyramids, KLT work, permanent losses, independent train/held-out count and hull gates. Decode one common picture once, never share masks or track identities; all measured track IDs publish together only after complete source/snapshot/mask checks and every plane gate. Fit separately with fit_track_homography. Sealed acquisition proves consumed source byte identity, not physical feature truth. No project edits or legacy provenance upgrade.",mutates:false,schema,run}
}
fn role_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'-'))
}
fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}
struct PlaneState {
    id: String,
    req: Request,
    roi: [P; 4],
    area: f64,
    prev: Option<Pyramid>,
    p0: Vec<P>,
    current: Vec<P>,
    current_alive: Vec<bool>,
    tr: Vec<Vec<P>>,
    alive: Vec<Vec<bool>>,
    losses: Vec<LossEvent>,
    rows: Vec<Audit>,
    work: u64,
}
impl PlaneState {
    fn new(id: String, req: Request, roi: [P; 4], area: f64) -> Self {
        Self {
            id,
            req,
            roi,
            area,
            prev: None,
            p0: Vec::new(),
            current: Vec::new(),
            current_alive: Vec::new(),
            tr: Vec::new(),
            alive: Vec::new(),
            losses: Vec::new(),
            rows: Vec::new(),
            work: kernel::MAX_LK_WORK,
        }
    }
    fn sample(
        &mut self,
        i: usize,
        w: usize,
        h: usize,
        n: usize,
        b: &[u8],
        float: Option<&[f32]>,
        batch_work: &mut u64,
    ) -> Result<(), String> {
        let r = &self.req;
        let mask = read_mask(&r.masks[i - r.start].visibility, w, h)?;
        let cur = pyramid_from(mask, b, float, w, h, n, i, r.levels)?;
        if let Some(prev) = self.prev.take() {
            for j in 0..self.current.len() {
                if !self.current_alive[j] {
                    continue;
                }
                let old = self.work;
                // Bound aggregate work before the next actual KLT solve,
                // in addition to the unchanged independent per-plane cap.
                let mut admitted = self.work.min(*batch_work);
                let track = kernel::track(
                    &prev,
                    &cur,
                    self.current[j],
                    r.window,
                    r.fb_threshold_px,
                    &mut admitted,
                )?;
                let used = old.min(*batch_work) - admitted;
                self.work = self
                    .work
                    .checked_sub(used)
                    .ok_or("sealed plane work accounting")?;
                *batch_work = batch_work
                    .checked_sub(used)
                    .ok_or("sealed batch LK work exceeded")?;
                match track {
                    Ok(v) => self.current[j] = v,
                    Err(e) => {
                        self.current_alive[j] = false;
                        self.losses.push(LossEvent {
                            feature: j,
                            frame: i,
                            reason: e.label(),
                        });
                    }
                }
            }
        } else {
            self.p0 = kernel::detect(&cur, &self.roi, r.max_features, r.min_distance, r.window)?;
            if self.p0.len() < 8 {
                return Err(format!(
                    "sealed plane '{}' lacks eight fully visible first-frame features",
                    self.id
                ));
            }
            self.current = self.p0.clone();
            self.current_alive = vec![true; self.current.len()];
        }
        let row = audit(r, &self.p0, &self.current_alive, i, self.area, &cur);
        if !row.admitted {
            return Err(format!("sealed plane '{}' frame {} insufficient independent train/heldout counts or reference hull coverage (train {}, heldout {}, hull {:.6}/{:.6}); no batch tracks published",self.id,i,row.train,row.heldout,row.train_reference_hull_fraction,row.heldout_reference_hull_fraction));
        }
        self.rows.push(row);
        self.tr.push(self.current.clone());
        self.alive.push(self.current_alive.clone());
        self.prev = Some(cur);
        Ok(())
    }
    fn finish(
        self,
        binding: apply_fit::SourceBinding,
        seconds: f64,
        fps: f64,
        w: usize,
        h: usize,
        evidence: Evidence,
    ) -> Result<TrackSet, String> {
        let Self {
            req,
            roi,
            p0,
            tr,
            alive,
            losses,
            rows,
            ..
        } = self;
        let mask_digest =
            crate::deps::sha256_hex(&serde_json::to_vec(&req.masks).map_err(|e| e.to_string())?);
        let profile = Profile {
            masks: req.masks,
            mask_digest,
            rows,
            losses,
            min_train: req.min_train,
            min_heldout: req.min_heldout,
            min_train_hull_fraction: req.min_train_hull_fraction,
            min_heldout_hull_fraction: req.min_heldout_hull_fraction,
            max_heldout_p95_px: req.max_heldout_p95_px,
            sealed: Some(evidence),
        };
        profile.verify_masks(w, h)?;
        Ok(TrackSet {
            binding: Ok(binding),
            clip_id: req.clip_id,
            first: req.start,
            fps,
            w,
            h,
            roi,
            p0,
            tr,
            alive,
            hold_every: req.holdout_every,
            seconds,
            masked: Some(profile),
        })
    }
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let obj = a
        .as_object()
        .ok_or("sealed shot batch request must be an object")?;
    let shared = ["clip_id", "expect_source_sha256", "start", "end"];
    if obj.len() != 5 || !shared.iter().all(|k| obj.contains_key(*k)) || !obj.contains_key("planes")
    {
        return Err("sealed shot batch requires exactly clip_id, expect_source_sha256, start, end and planes".into());
    }
    let expected = a["expect_source_sha256"]
        .as_str()
        .filter(|s| sha_ok(s))
        .ok_or("sealed shot batch requires reviewed lowercase full original SHA256")?;
    let planes = a["planes"]
        .as_array()
        .filter(|a| (2..=4).contains(&a.len()))
        .ok_or("sealed shot batch requires 2..4 independently authored planes")?;
    let nplanes = planes.len();
    if ss.project.adaptive_denoise {
        return Err("sealed shot requires legacy adaptive_denoise disabled".into());
    }
    let mut states = Vec::with_capacity(nplanes);
    let mut ids = BTreeSet::new();
    let mut rois = Vec::new();
    let mut common: Option<Prepared> = None;
    let mut aggregate_mask_bytes = 0u64;
    for plane in planes {
        let mut v = plane
            .as_object()
            .ok_or("sealed plane must be an object")?
            .clone();
        let id = v
            .remove("id")
            .and_then(|s| s.as_str().map(str::to_owned))
            .filter(|s| role_ok(s))
            .ok_or("sealed plane needs a unique 1..64 ASCII role ID")?;
        if !ids.insert(id.clone()) {
            return Err("sealed plane IDs must be distinct".into());
        }
        for key in shared {
            if v.contains_key(key) {
                return Err("sealed plane cannot override common source or clock".into());
            }
            v.insert(key.into(), obj[key].clone());
        }
        let req = parse_request(&Value::Object(v))?;
        let prepared = prepare_request(ss, &req)?;
        if rois.iter().any(|r| r == &prepared.roi) {
            return Err("sealed planes need distinct reference ROIs".into());
        }
        rois.push(prepared.roi);
        let bytes = (prepared.n as u64)
            .checked_mul(16)
            .and_then(|v| v.checked_add(16))
            .and_then(|v| v.checked_mul(req.masks.len() as u64))
            .ok_or("sealed batch mask size overflow")?;
        aggregate_mask_bytes = aggregate_mask_bytes
            .checked_add(bytes)
            .filter(|v| *v <= MAX_MASK_BYTES)
            .ok_or("sealed batch aggregate mask byte budget exceeds 4GiB")?;
        let (roi, area) = (prepared.roi, prepared.area);
        if let Some(c) = &common {
            if c.clip.id != prepared.clip.id
                || c.original != prepared.original
                || c.w != prepared.w
                || c.h != prepared.h
            {
                return Err("sealed planes need one exact native shot binding".into());
            }
        } else {
            common = Some(prepared);
        }
        states.push(PlaneState::new(id, req, roi, area));
    }
    let prepared = common.ok_or("sealed shot missing source")?;
    let (w, h, n) = (prepared.w, prepared.h, prepared.n);
    let p = &ss.project;
    let (first, end) = (states[0].req.start, states[0].req.end);
    let count = end - first + 1;
    // All planes keep one prior pyramid, plus one newly built. Bound the
    // complete live decode+mask+gray+integral-pyramid working set BEFORE
    // opening a child or allocating any large data. In addition, all native
    // allocations/cancellation guards remain active at every operation.
    let working = n
        .checked_mul(
            16usize
                .checked_mul(nplanes + 1)
                .and_then(|v| v.checked_add(112))
                .ok_or("sealed batch workspace overflow")?,
        )
        .ok_or("sealed batch workspace overflow")?;
    let track_words = nplanes
        .checked_mul(count)
        .and_then(|v| v.checked_mul(400 * 24))
        .ok_or("sealed batch track bytes overflow")?;
    crate::resource_limits::reserve(
        working
            .checked_add(track_words)
            .and_then(|v| v.checked_add(96 << 20))
            .ok_or("sealed batch workspace overflow")?,
    )?;
    let mut reader =
        crate::render::sealed_shot::SealedShot::open(p, &prepared.clip, expected, first, end)?;
    let mut batch_work = MAX_BATCH_WORK;
    let mut decoded_frames = Vec::with_capacity(count);
    for i in first..=end {
        crate::guard::check();
        let fr = reader.next()?;
        let q = fr
            .get(i)
            .ok_or("sealed shot native registered quantized picture missing")?;
        let f = fr
            .get_float(i)
            .ok_or("sealed shot native FLOAT picture missing")?;
        let mut digest = crate::deps::Sha256::new();
        for (j, word) in f.iter().enumerate() {
            if j % 65536 == 0 {
                crate::guard::check();
            }
            digest.update(&word.to_bits().to_le_bytes());
        }
        decoded_frames.push(json!({"frame":i,"rgba_f32le_sha256":digest.finish_hex(),"rgba8_sha256":crate::deps::sha256_hex(q)}));
        for plane in &mut states {
            plane
                .sample(i, w, h, n, q, Some(f), &mut batch_work)
                .map_err(|e| format!("sealed plane '{}': {e}", plane.id))?;
        }
    }
    // Explicitly drop retained pyramids before full original/mask recheck.
    for plane in &mut states {
        plane.prev.take();
    }
    reader.finish(p, &prepared.clip)?;
    let binding = apply_fit::SourceBinding::capture_from_sealed(
        p,
        &prepared.clip,
        reader.original_path(),
        reader.fingerprint(),
    )?;
    let summary = apply_fit::SourceBinding::summary(&Ok(binding.clone()));
    let source_sha = reader.fingerprint().sha256.clone();
    let acquisition = crate::deps::sha256_hex(
        &serde_json::to_vec(
            &json!({"source_binding":summary,"request":a,"decoded_frames":decoded_frames}),
        )
        .map_err(|e| e.to_string())?,
    );
    let seconds = started.elapsed().as_secs_f64();
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let serial = NEXT
        .fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |v| v.checked_add(1),
        )
        .map_err(|_| "sealed acquisition ID overflow")?;
    let batch_id = format!("sealed:{}:{serial}:{nplanes}", std::process::id());
    // Full mask rechecks on each plane happen outside the global store lock.
    // No track IDs exist yet; malformed or stale source/mask is all-or-none.
    let mut ready = Vec::with_capacity(nplanes);
    for plane in states {
        let evidence = Evidence {
            batch_id: batch_id.clone(),
            plane_id: plane.id.clone(),
            source_sha256: source_sha.clone(),
            profile: "immutable_ffv1_sha256_shared_v1",
            acquisition_sha256: acquisition.clone(),
        };
        let role = plane.id.clone();
        let ts = plane.finish(binding.clone(), seconds, p.fps, w, h, evidence)?;
        ready.push((role, ts));
    }
    reader.verify_identity(p, &prepared.clip)?;
    drop(reader);
    // Reserve a publication range and construct every fallible result under
    // the single store lock. No reader can observe partially inserted tracks.
    let mut store = lock_t();
    let base = store
        .len()
        .checked_add(1)
        .ok_or("sealed track ID overflow")?;
    let mut results = Vec::with_capacity(nplanes);
    let mut track_sets = Vec::with_capacity(nplanes);
    for (j, (role, ts)) in ready.into_iter().enumerate() {
        let id = format!(
            "tracks{}",
            base.checked_add(j).ok_or("sealed track ID overflow")?
        );
        if store.contains_key(&id) {
            return Err("sealed track ID collision".into());
        }
        let visibility = ts
            .masked
            .as_ref()
            .ok_or("sealed track visibility absent")?
            .info();
        results.push(json!({"plane_id":role,"track_id":id,"clip_id":ts.clip_id,"first_frame":ts.first,"frames":ts.tr.len(),"features":ts.p0.len(),"alive_last":ts.alive.last().map(|row|row.iter().filter(|x|**x).count()),"source_binding":summary,"visibility":visibility}));
        track_sets.push((id, ts));
    }
    let out = json!({"published":true,"batch_id":batch_id,"source_read_profile":"immutable_ffv1_sha256_shared_v1","source_binding":summary,"acquisition_sha256":acquisition,"native_decode_launches":1,"decoded_frames":decoded_frames,"plane_count":nplanes,"planes":results,"aggregate_lk_work":MAX_BATCH_WORK-batch_work,"seconds":seconds,"caveat":CAVEAT_HELDOUT});
    crate::guard::check();
    for (id, ts) in track_sets {
        store.insert(id, ts);
    }
    Ok(out)
}
