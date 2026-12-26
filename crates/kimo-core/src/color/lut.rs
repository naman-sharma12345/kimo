//! Bounded .cube import. Linear 1D shapers and tetrahedral 3D lattices.
#[path = "cube_import.rs"]
mod cube_import;
use cube_import::CubeTransform;
use crate::effects::{p, Frame, Params};
use std::collections::BTreeMap;
#[derive(Clone)]pub struct Lut{pub n:usize,pub data:Vec<[f32;3]>,pub min:[f32;3],pub max:[f32;3]}
impl Lut{
    pub fn parse(text:&str)->Result<Self,String>{
        match CubeTransform::parse(text)? {
            CubeTransform::Lattice(lut) => Ok(lut),
            _ => Err("expected a standalone 3D LUT for a baked lattice".into()),
        }
    }
    pub fn sample(&self,c:[f32;3])->[f32;3]{
        let mut i=[0;3];let mut f=[0.;3];for j in 0..3{let x=((c[j]-self.min[j])/(self.max[j]-self.min[j])).clamp(0.,1.)*(self.n-1) as f32;i[j]=(x as usize).min(self.n-2);f[j]=x-i[j] as f32}
        let at=|v:[usize;3]|self.data[(v[2]*self.n+v[1])*self.n+v[0]];
        // Sort fractions to select one of the six tetrahedra along the main diagonal.
        let mut axes=[0,1,2];axes.sort_by(|a,b|f[*b].total_cmp(&f[*a]));let mut a=i;a[axes[0]]+=1;let mut b=a;b[axes[1]]+=1;let d=i.map(|v|v+1);
        let(v0,v1,v2,v3)=(at(i),at(a),at(b),at(d));std::array::from_fn(|j|v0[j]+f[axes[0]]*(v1[j]-v0[j])+f[axes[1]]*(v2[j]-v1[j])+f[axes[2]]*(v3[j]-v2[j]))
    }
}
pub fn apply(pr:&Params,strings:&BTreeMap<String,String>,f:&mut Frame,t:f64)->Result<(),String>{
    super::frame::validate(f)?;
    if let Some(path)=strings.get("path"){
        if let Some(l)=crate::sequence::pins::lut(path).or_else(||crate::sequence::pins::lut(&crate::deps::resolve_str(path))){
            if strings.contains_key("cube_text"){return Err("LUT requires path OR cube_text, not both".into())}
            let amount=p(pr,"intensity",1.,t);
            if !amount.is_finite(){return Err("invalid LUT intensity".into())}
            return l.apply(f,amount.clamp(0.,1.) as f64)
        }
    }
    use std::sync::{Mutex,OnceLock,Arc};static CACHE:OnceLock<Mutex<BTreeMap<String,Arc<CubeTransform>>>>=OnceLock::new();
    let l=if let Some(text)=strings.get("cube_text"){
        if strings.contains_key("path"){return Err("LUT requires path OR cube_text, not both".into())}
        // Generated/persisted data is source evidence, no file dependency or timestamp cache.
        Arc::new(CubeTransform::parse(text)?)
    }else{let path_owned=crate::deps::resolve_str(strings.get("path").ok_or("lut needs strings.path or cube_text")?);let path=&path_owned;let meta=std::fs::metadata(path).map_err(|e|e.to_string())?;if !meta.is_file()||meta.len()>32*1024*1024{return Err("LUT requires regular file <=32MiB".into())}
        let key=format!("{path}:{}:{:?}",meta.len(),meta.modified().ok());let cache=CACHE.get_or_init(Default::default);// Never hold the process-wide mutex while doing I/O or cancellable parsing.
        let hit = cache.lock().map_err(|_| "LUT cache poisoned")?.get(&key).cloned();
        if let Some(l) = hit { l } else {
            let l = Arc::new(CubeTransform::parse(&read_bounded(path)?)?);
            let mut entries = cache.lock().map_err(|_| "LUT cache poisoned")?;
            if entries.len() >= 8 { entries.clear(); }
            entries.entry(key).or_insert(l).clone()
        }
    };
    let amount=p(pr,"intensity",1.,t);if !amount.is_finite(){return Err("invalid LUT intensity".into())}let amount=amount.clamp(0.,1.);
    apply_sampled(&l,f,amount)
}

/// Immutable, content-pinned LUT for a complete output operation. No stat-only cache or per-frame file lookup.
pub(crate) struct PinnedLut(CubeTransform);
impl PinnedLut {
    pub(crate) fn from_bytes(bytes:&[u8])->Result<Self,String>{
        let text=std::str::from_utf8(bytes).map_err(|e|e.to_string())?;
        Ok(Self(CubeTransform::parse(text)?))
    }
    pub(crate) fn read(path:&str)->Result<(Self,String),String>{let m=std::fs::metadata(path).map_err(|e|e.to_string())?;if !m.is_file()||m.len()>32*1024*1024{return Err("LUT requires regular file <=32MiB".into())}let text=read_bounded(path)?;let hash=crate::deps::sha256_hex(text.as_bytes());Ok((Self(CubeTransform::parse(&text)?),hash))}
    pub(crate) fn apply(&self,f:&mut Frame,amount:f64)->Result<(),String>{super::frame::validate(f)?;apply_sampled(&self.0,f,amount as f32)}
}
fn apply_sampled(l:&CubeTransform,f:&mut Frame,amount:f32)->Result<(),String>{
    let failed=std::sync::atomic::AtomicBool::new(false);
    let ptr=crate::par::SyncPtr(f.d.as_mut_ptr());
    crate::par::ranges(f.w*f.h,32768,|a,b|{let ptr=ptr;for i in a..b{if i%65536==0{crate::guard::check()}let px=unsafe{std::slice::from_raw_parts_mut(ptr.0.add(i*4),4)};
let out=l.sample([px[0],px[1],px[2]]);for j in 0..3{let v=px[j] as f64*(1.-amount as f64)+out[j] as f64*amount as f64;if !v.is_finite()||v.abs()>f32::MAX as f64{failed.store(true,std::sync::atomic::Ordering::Relaxed);continue}px[j]=v as f32}}});
    if failed.load(std::sync::atomic::Ordering::Relaxed){return Err("LUT interpolation overflow".into())}
    Ok(())
}

fn read_bounded(path:&str)->Result<String,String>{use std::io::Read;let mut bytes=Vec::new();std::fs::File::open(path).map_err(|e|e.to_string())?.take(32*1024*1024+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;if bytes.len()>32*1024*1024{return Err("LUT exceeds32MiB while reading".into())}String::from_utf8(bytes).map_err(|e|e.to_string())}
