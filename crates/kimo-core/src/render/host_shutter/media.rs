//! Short exact native RGB16 source adapter. No implicit render decoder.
//! Full native movie verified in a private immutable spool, then each selected
//! actual raw ordinal is hash-checked again before it enters the strict Cache.
use super::{bad,Plan,Rate,Sample,Project,Clip,Source,Cache};
use crate::render::{Frames,temporal_media::Origin};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},fs::{self,File,OpenOptions},io::{Read,Write,Seek,SeekFrom},path::{Path,PathBuf},sync::Arc,time::{Duration,Instant}};

const MAX_MEDIA:usize=16;
const MAX_STAGED:u64=8<<30;

struct SourceData {
    movie:PathBuf,raw:PathBuf,
    hashes:Vec<String>,sha:String,
    frame_bytes:usize,
}
pub(crate) struct Media{
    p:Project,
    sources:BTreeMap<String,SourceData>,
    proofs:crate::media_pins::Proofs,
    root:PathBuf,
    complete:bool,
}
impl Drop for Media{
    fn drop(&mut self){if !self.complete{let _=fs::remove_dir_all(&self.root);}}
}
impl Media{
    pub(crate) fn prepare(p:&Project,plan:&Plan,stage:&Path)->Result<Option<Self>,String>{
        let ids:BTreeSet<String>=p.tracks.iter().flat_map(|t|t.clips.iter()).filter_map(|c|match &c.source{
            Source::Media{asset}=>Some(asset.clone()),_=>None
        }).collect();
        if ids.is_empty(){return Ok(None)}
        if ids.len()>MAX_MEDIA{return Err(bad("too many exact native media sources"))}
        crate::media_pins::validate(p)?;
        let root=stage.join(".host-shutter-inputs");
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&root).map_err(|e|bad(&e.to_string()))?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&root).map_err(|e|bad(&e.to_string()))?;
        // Caller Stage also owns cleanup on any error before construction.
        let mut this=Self{p:p.clone(),sources:BTreeMap::new(),proofs:BTreeMap::new(),root,complete:false};
        this.p.proxies.entries.clear();
        let raw_bytes=(p.width as usize).checked_mul(p.height as usize).and_then(|x|x.checked_mul(6))
            .ok_or_else(||bad("native RGB16 raster overflow"))?;
        let mut staged=0u64;
        for (i,id) in ids.iter().enumerate(){
            crate::guard::check();
            let original=p.assets.get(id).ok_or_else(||bad("source asset missing"))?;
            let pin=p.editorial.pinned_media.get(id).ok_or_else(||bad("native media needs explicit original SHA pin"))?;
            if pin.extension!="mov"||original.width!=p.width||original.height!=p.height||original.fps!=plan.project_rate.fps(){
                return Err(bad("native media must be exact-rate same-canvas RGB16 MOV with explicit color declaration"))
            }
            staged=staged.checked_add(pin.bytes).filter(|x|*x<=MAX_STAGED).ok_or_else(||bad("staged source bytes exceed 8 GiB"))?;
            let source=crate::media_pins::resolved_original(p,original)?;
            let movie=this.root.join(format!("source-{i:02}.mov"));
            let raw=this.root.join(format!("source-{i:02}.rgb48be"));
            let stored=movie.to_str().ok_or_else(||bad("non-UTF8 stage path"))?;
            this.p.set_ref(&format!("assets[{id}].path"),stored)?;
            let asset=this.p.assets.get(id).ok_or_else(||bad("staged asset missing"))?;
            if asset.path!=stored{return Err(bad("staged asset locator mismatch"))}
            let dep=crate::ext::verified_project_package::stage_pinned_original(&source,&movie,asset,pin)?;
            this.p.deps.get_or_insert_default().insert(stored.to_owned(),dep);
            let deadline=Instant::now().checked_add(Duration::from_secs(crate::guard::limits().timeout_s.min(600)))
                .ok_or_else(||bad("native source verification deadline overflow"))?;
            let hashes=crate::ext::conform_source_media::host_rgb16_movie(
                &movie,p.width,p.height,plan.project_rate.num,plan.project_rate.den,deadline)?;
            // The source pool duration is an imported decimal metadata
            // projection, not the authoritative native clock. Exact stream
            // duration and every ordinal were already checked on native ticks.
            let duration=hashes.len() as f64/plan.project_rate.fps();
            if !original.duration.is_finite()||(original.duration-duration).abs()>1e-6{
                return Err(bad("source pool duration disagrees with verified native duration"))
            }
            for c in p.tracks.iter().flat_map(|t|t.clips.iter()).filter(|c|matches!(&c.source,Source::Media{asset} if asset==id)){
                if plan.project_rate.edge(c.duration)?>hashes.len(){return Err(bad("clip source span exceeds exact native decoded pictures"))}
            }
            let spool_bytes=(raw_bytes as u64).checked_mul(hashes.len() as u64).ok_or_else(||bad("native spool overflow"))?;
            staged=staged.checked_add(spool_bytes).filter(|x|*x<=MAX_STAGED).ok_or_else(||bad("staged raw source bytes exceed 8 GiB"))?;
            let mut cmd=crate::ext::conform_source_media::host_rgb16_decode(&movie,hashes.len());
            let mut dec=crate::color::process::DecodeStream::new(&mut cmd,raw_bytes,hashes.len(),crate::color::process::decode_deadline(hashes.len()))?;
            let mut output=OpenOptions::new().write(true).create_new(true).open(&raw).map_err(|e|bad(&e.to_string()))?;
            for (ordinal,want) in hashes.iter().enumerate(){
                let b=dec.next()?.ok_or_else(||bad("native decode ended before verified ordinal"))?;
                if b.len()!=raw_bytes||crate::deps::sha256_hex(&b)!=*want{
                    return Err(bad(&format!("native raw ordinal {ordinal} differs from verified actual framehash")));
                }
                output.write_all(&b).map_err(|e|bad(&e.to_string()))?;
            }
            if dec.next()?.is_some(){return Err(bad("native decode exceeded verified count"))}
            dec.finish()?;
            output.sync_all().map_err(|e|bad(&e.to_string()))?;
            drop(output);
            crate::media_pins::prepare_asset(&this.p,id,&mut this.proofs)?;
            this.sources.insert(id.clone(),SourceData{movie,raw,hashes,sha:pin.sha256.clone(),frame_bytes:raw_bytes});
        }
        Ok(Some(this))
    }
    pub(crate) fn project(&self)->&Project{&self.p}
    pub(crate) fn metadata(&self)->Value{
        json!(self.sources.iter().map(|(id,s)|json!({"asset_id":id,"source_sha256":s.sha,
            "native_decoded_count":s.hashes.len(),"decoded_rgb48be_sha256":s.hashes,
            "color_domain":"caller-declared linear Rec709, full-range opaque RGB16",
            "source_codec":"PNG in verified zero-origin CFR MOV"})).collect::<Vec<_>>())
    }
    pub(crate) fn sample_metadata(&self,rate:Rate,s:Sample)->Result<Value,String>{
        let mut rows=Vec::new();
        for c in self.p.tracks.iter().flat_map(|t|t.clips.iter()){
            if let Source::Media{asset}=&c.source{
                let origin=rate.edge(c.start)?;
                let i=s.ordinal.checked_sub(origin).ok_or_else(||bad("sample before shot source"))?;
                let data=self.sources.get(asset).ok_or_else(||bad("missing native verified source"))?;
                rows.push(json!({"clip_id":c.id,"asset_id":asset,"source_ordinal":i,"decoded_rgb48be_sha256":data.hashes.get(i).ok_or_else(||bad("sample exceeds native verified source"))?}));
            }
        }
        Ok(json!(rows))
    }
    pub(super) fn cache(&self,plan:&Plan,s:Sample)->Result<Cache,String>{
        let p=&self.p;
        let mut cache=Cache::new();
        cache.size=(p.width,p.height,p.fps);
        cache.temporal_scope=true;
        cache.independent_rate_scope=true;
        cache.media_verified=self.proofs.clone();
        let mut selected:BTreeMap<(&str,usize),Arc<Frames>>=BTreeMap::new();
        for c in p.tracks.iter().flat_map(|t|t.clips.iter()){
            let Source::Media{asset}=&c.source else{continue};
            let data=self.sources.get(asset).ok_or_else(||bad("source not verified"))?;
            let i=s.ordinal.checked_sub(plan.project_rate.edge(c.start)?).ok_or_else(||bad("host sample outside source origin"))?;
            let want=data.hashes.get(i).ok_or_else(||bad("host sample outside verified native ordinal extent"))?;
            let direct=super::super::media_index(c,c.display_time_at_fps(super::super::clip_local_time(c,s.time),p.fps),p.fps);
            if direct!=i{return Err(bad("native renderer clock disagrees with admitted host ordinal"))}
            let key=(asset.as_str(),i);
            let fr=if let Some(f)=selected.get(&key){f.clone()}else{
                let pixels=(p.width as usize).checked_mul(p.height as usize).ok_or_else(||bad("source raster overflow"))?;
                let len=pixels.checked_mul(4).ok_or_else(||bad("source plane overflow"))?;
                let need=len.checked_mul(4).and_then(|x|x.checked_add(data.frame_bytes)).ok_or_else(||bad("native ordinal allocation overflow"))?;
                crate::resource_limits::reserve(need)?;
                let mut raw=vec![0u8;data.frame_bytes];
                let mut file=File::open(&data.raw).map_err(|e|bad(&e.to_string()))?;
                let offset=(i as u64).checked_mul(data.frame_bytes as u64).ok_or_else(||bad("native ordinal offset overflow"))?;
                file.seek(SeekFrom::Start(offset)).and_then(|_|file.read_exact(&mut raw)).map_err(|e|bad(&e.to_string()))?;
                if crate::deps::sha256_hex(&raw)!=*want{return Err(bad("private native RGB16 spool content mismatch"))}
                let mut d=vec![0f32;len];
                for (j,(rgb,rgba)) in raw.chunks_exact(6).zip(d.chunks_exact_mut(4)).enumerate(){
                    if j%65536==0{crate::guard::check()}
                    for k in 0..3{rgba[k]=u16::from_be_bytes([rgb[2*k],rgb[2*k+1]]) as f32/65535.;}
                    rgba[3]=1.;
                }
                // No implicit transfer/gamut transform here: existing managed
                // input stage performs explicit static declaration once.
                let f=Arc::new(Frames{still:false,working_linear:false,quantized:Default::default(),
                    linear_buf:Some(d),buf:Vec::new(),fs:len,first:i});
                if !f.covers(i,i){return Err(bad("native source frame coverage unavailable"))}
                selected.insert(key,f.clone());f
            };
            let path=data.movie.to_str().ok_or_else(||bad("non-UTF8 source snapshot path"))?;
            let origin=Origin::new(path,true).with_independent(true,c,p.fps);
            cache.frames.insert(c.id.clone(),(want.clone(),fr,origin));
            // Explicit exact check even for hidden graph donors. Ordinary
            // render_frame also enforces independent grid on actual source.
            super::super::require_exact_picture_window(p,c,super::super::clip_local_time(c,s.time),&cache)?;
        }
        Ok(cache)
    }
    pub(crate) fn remove_inputs(mut self)->Result<(),String>{
        for data in self.sources.values(){
            let f=crate::proxy::fingerprint(&data.movie)?;
            if f.sha256!=data.sha{return Err(bad("private source image changed before publication"))}
        }
        fs::remove_dir_all(&self.root).map_err(|e|bad(&e.to_string()))?;
        self.complete=true;
        Ok(())
    }
}
