//! Explicit finishing after the configured Rec.709/sRGB output transform.
//! This is not a camera IDT, an ACES display view, or an HDR delivery look.
use crate::{deps, effects::{Frame, Params}, keyframe::Prop, model::Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub working_gamut: usize,
    pub output_gamut: usize,
    pub output_transfer: usize,
    pub reference_white: f64,
    pub tone_map: bool,
    pub gamut_compress: bool,
}
impl Binding {
    pub fn current(q: &super::pipeline::Pipeline) -> Result<Self, String> {
        q.validate()?;
        if !q.enabled || q.output_gamut != 0 || q.output_transfer != 1 {
            return Err("display finishing requires enabled working-linear project and configured Rec709/sRGB (gamut 0, transfer 1) delivery".into());
        }
        Ok(Self { working_gamut: q.working_gamut, output_gamut: q.output_gamut,
            output_transfer: q.output_transfer, reference_white: q.reference_white,
            tone_map: q.tone_map, gamut_compress: q.gamut_compress })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Lut { path: String, sha256: String, intensity: f64 },
    Cdl { params: BTreeMap<String, f64> },
    FilmFinish { params: BTreeMap<String, f64> },
}
impl Step {
    pub fn path(&self) -> Option<&str> {
        match self { Self::Lut { path, .. } => Some(path), _ => None }
    }
    pub fn path_mut(&mut self) -> Option<&mut String> {
        match self { Self::Lut { path, .. } => Some(path), _ => None }
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RequestStep {
    Lut { path: String, #[serde(default = "one")] intensity: f64 },
    Cdl { #[serde(default)] params: BTreeMap<String, f64> },
    FilmFinish { #[serde(default)] params: BTreeMap<String, f64> },
}
fn one() -> f64 { 1.0 }
const MAX_STEPS: usize = 8;
const MAX_LUTS: usize = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub binding: Binding,
    pub steps: Vec<Step>,
}

fn lut_path(p: &Project, path: &str) -> String {
    deps::resolve_path(p.base_dir.as_deref(), path).path.to_string_lossy().into_owned()
}

fn check_intensity(x: f64) -> Result<(), String> {
    if x.is_finite() && (0.0..=1.0).contains(&x) { Ok(()) }
    else { Err("delivery LUT intensity must be finite in 0..1".into()) }
}
fn check_count(n: usize, luts: usize) -> Result<(), String> {
    if n == 0 || n > MAX_STEPS || luts > MAX_LUTS {
        Err("display finish requires 1..8 steps and at most two LUTs".into())
    } else { Ok(()) }
}
fn into_params(src: &BTreeMap<String, f64>, kind: &str) -> Result<Params, String> {
    let entries = match kind {
        "cdl" => super::cdl::catalog(),
        "film_finish" => super::finish::catalog(),
        _ => return Err("unsupported display finish effect".into()),
    };
    let allowed = entries[0].2;
    let mut out = Params::new();
    for (k, v) in src {
        if !v.is_finite() || !allowed.iter().any(|(name, _, _)| *name == k) {
            return Err(format!("unknown/nonfinite {kind} parameter {k}"));
        }
        out.insert(k.clone(), Prop::new(*v));
    }
    // Existing validators check each domain before modifying this small scratch frame.
    let mut f = Frame { w: 1, h: 1, d: vec![0.25, 0.5, 0.75, 1.] };
    apply_builtin(kind, &out, &mut f, 0)?;
    Ok(out)
}
fn apply_builtin(kind: &str, pr: &Params, f: &mut Frame, seed: u64) -> Result<(), String> {
    match kind {
        "cdl" => super::cdl::apply(pr, f, 0.0),
        "film_finish" => super::finish::apply(pr, f, 0.0, seed),
        _ => Err("unsupported delivery effect".into()),
    }
}

impl Profile {
    pub fn from_request(p: &Project, steps: Vec<RequestStep>) -> Result<Self, String> {
        let binding = Binding::current(&p.color_pipeline)?;
        reject_legacy_tonemap(p)?;
        check_count(steps.len(), steps.iter().filter(|s| matches!(s, RequestStep::Lut { .. })).count())?;
        let steps = steps.into_iter().map(|s| match s {
            RequestStep::Lut { path, intensity } => {
                check_intensity(intensity)?;
                let (_, sha256) = super::lut::PinnedLut::read(&lut_path(p, &path))?;
                Ok(Step::Lut { path, sha256, intensity })
            }
            RequestStep::Cdl { params } => { into_params(&params, "cdl")?; Ok(Step::Cdl { params }) }
            RequestStep::FilmFinish { params } => { into_params(&params, "film_finish")?; Ok(Step::FilmFinish { params }) }
        }).collect::<Result<Vec<_>,String>>()?;
        Ok(Self { binding, steps })
    }
    pub fn check_binding(&self, q: &super::pipeline::Pipeline) -> Result<(), String> {
        if Binding::current(q)? != self.binding {
            return Err("stale display finish binding: clear and rebind after changing the configured output transform".into());
        }
        Ok(())
    }
    /// Read and validate pinned files exactly once before a render/export.
    /// The same immutable parsed LUT serves every worker; file replacement during the operation cannot alter later frames.
    pub fn prepare(&self, p: &Project) -> Result<Prepared, String> {
        self.check_binding(&p.color_pipeline)?;
        reject_legacy_tonemap(p)?;
        check_count(self.steps.len(), self.steps.iter().filter(|s| matches!(s, Step::Lut { .. })).count())?;
        let steps = self.steps.iter().map(|s| match s {
            Step::Lut { path, sha256, intensity } => {
                check_intensity(*intensity)?;
                let (table, observed) = super::lut::PinnedLut::read(&lut_path(p, path))?;
                if &observed != sha256 {
                    return Err(format!("display finish LUT changed: {path}; clear/rebind explicitly"));
                }
                Ok(PreparedStep::Lut(table, *intensity))
            }
            Step::Cdl { params } => Ok(PreparedStep::Builtin("cdl", into_params(params, "cdl")?)),
            Step::FilmFinish { params } => Ok(PreparedStep::Builtin("film_finish", into_params(params, "film_finish")?)),
        }).collect::<Result<Vec<_>,String>>()?;
        Ok(Prepared { steps })
    }
}
enum PreparedStep {
    Lut(super::lut::PinnedLut, f64),
    Builtin(&'static str, Params),
}
pub struct Prepared { steps: Vec<PreparedStep> }
impl Prepared {
    pub fn for_project(p: &Project) -> Result<Option<Self>, String> {
        p.display_finish.as_ref().map(|x| x.prepare(p)).transpose()
    }
    pub fn apply(&self, f: &mut Frame, seed: u64) -> Result<(), String> {
        super::frame::validate(f)?;
        for s in &self.steps {
            crate::guard::check();
            match s {
                PreparedStep::Lut(l, intensity) => l.apply(f, *intensity)?,
                PreparedStep::Builtin(kind, params) => apply_builtin(kind, params, f, seed)?,
            }
        }
        super::frame::validate(f)
    }
}
/// The configured display transformation is applied exactly once; the profile
/// runs strictly after that transform and before any integer quantization.
pub fn output(p: &Project, f: &mut Frame, seed: u64, prepared: Option<&Prepared>) -> Result<(), String> {
    if p.display_finish.is_some() != prepared.is_some() {
        return Err("display finishing not prepared".into());
    }
    super::pipeline::output_unfinished(p, f)?;
    if let Some(x) = prepared { x.apply(f, seed)?; }
    Ok(())
}
/// The legacy auto-edit HDR tone map transforms decoder RGB to BT709
/// before managed input decoding. It cannot safely coexist with explicit
/// managed finishing, or a declared PQ/HLG input could be transformed twice.
fn reject_legacy_tonemap(p: &Project) -> Result<(), String> {
    if p.color_pipeline.enabled && p.hdr_tonemap {
        return Err("managed display finishing/evidence requires hdr_tonemap=false; declare the actual media input gamut/transfer and configure the managed output map instead of the legacy decoder tone-map".into());
    }
    Ok(())
}

/// Opaque display evidence follows the configured SDR transform, including
/// a pinned finish if present. Working scopes and alpha diagnostics have
/// their own declared domains; there is no implicit HDR-to-SDR guess.
pub fn evidence_domain(p: &Project) -> &'static str {
    let q=&p.color_pipeline;
    if !q.enabled && p.display_finish.is_none() { "legacy_display_srgb" }
    else if !q.enabled || p.hdr_tonemap || q.output_gamut!=0 || ![1,8].contains(&q.output_transfer) { "unsupported_opaque_display_preview" }
    else if p.display_finish.is_some() && q.output_transfer==1 { "configured_rec709_srgb_finished" }
    else if p.display_finish.is_some() { "unsupported_opaque_display_preview" }
    else if q.output_transfer==1 { "configured_rec709_srgb" }
    else { "configured_rec709_bt709" }
}
pub fn prepare_evidence(p: &Project) -> Result<Option<Prepared>, String> {
    // Check pinned files BEFORE any cached draft can satisfy the request.
    if p.color_pipeline.enabled {
        if p.color_pipeline.output_gamut!=0 || ![1,8].contains(&p.color_pipeline.output_transfer) {
            return Err("8-bit display evidence requires configured Rec709 sRGB/BT709 SDR output; use analyze_color or render_high_bit_still for other encodings".into());
        }
        reject_legacy_tonemap(p)?;
    }
    Prepared::for_project(p)
}
pub fn evidence_output(p:&Project,f:&mut Frame,t:f64,prepared:Option<&Prepared>)->Result<(),String>{
    output(p,f,(t*p.fps).round() as u64,prepared)
}
pub fn reject_unsupported(p: &Project, route: &str) -> Result<(), String> {
    if p.display_finish.is_some() { return Err(format!("{route} does not support configured display finishing; use render_frame, render_high_bit_still, export or export_high_bit, or clear the profile")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("kimo-display-finish-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn lut(&self) -> PathBuf {
            let path=self.0.join("finish.cube");
            let mut text=String::from("LUT_1D_SIZE 3\nLUT_1D_INPUT_RANGE 0 1\nLUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1\n0 0 0\n0.18 0.24 0.36\n1 1 1\n");
            for b in 0..2 {for g in 0..2 {for r in 0..2 {
                text+=&format!("{} {} {}\n",0.08+0.74*r as f64+0.1*b as f64,0.02+0.8*g as f64,0.12+0.68*b as f64);
            }}}
            std::fs::write(&path,text).unwrap();path
        }
    }
    impl Drop for Fixture {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn project() -> Project { let mut p=Project::fresh();p.color_pipeline.enabled=true;p.color_pipeline.working_gamut=0;p }
    fn frame() -> Frame { Frame{w:4,h:1,d:vec![0.03,0.18,0.5,1.,0.8,1.1,-0.01,0.5,0.0,0.2,0.98,1.,2.,0.5,0.02,0.75]} }
    fn srgb(x:f64)->f64{let a=x.abs();x.signum()*if a<=0.0031308{12.92*a}else{1.055*a.powf(1./2.4)-0.055}}
    fn shaper(x:f64,k:f64)->f64{let x=x.clamp(0.,1.);if x<=0.5{2.*x*k}else{k+2.*(x-0.5)*(1.-k)}}
    fn expected(rgb:&[f32])->[f64;3] {
        let z=[shaper(srgb(rgb[0] as f64),0.18),shaper(srgb(rgb[1] as f64),0.24),shaper(srgb(rgb[2] as f64),0.36)];
        [0.08+0.74*z[0]+0.1*z[2],0.02+0.8*z[1],0.12+0.68*z[2]]
    }

    #[test]
    fn display_finish_after_one_transform_matches_independent_oracle() {
        let d=Fixture::new();let path=d.lut();let mut p=project();
        p.display_finish=Some(Profile::from_request(&p,vec![RequestStep::Lut{path:path.to_string_lossy().into_owned(),intensity:1.}]).unwrap());
        let prep=Prepared::for_project(&p).unwrap().unwrap();
        let input=frame();let mut got=Frame{w:input.w,h:input.h,d:input.d.clone()};
        output(&p,&mut got,27,Some(&prep)).unwrap();
        for (before,after) in input.d.chunks_exact(4).zip(got.d.chunks_exact(4)){
            let want=expected(before);
            for j in 0..3{assert!((after[j] as f64-want[j]).abs()<3e-6,"post output: {:?} / {:?}",after,want)}
            assert_eq!(before[3],after[3]);
        }
        let mut wrong=Frame{w:input.w,h:input.h,d:input.d.clone()};
        prep.apply(&mut wrong,27).unwrap();super::super::pipeline::output_unfinished(&p,&mut wrong).unwrap();
        assert!(wrong.d.iter().zip(&got.d).any(|(a,b)|(a-b).abs()>0.04),"noncommuting fixture must distinguish pre-view application");
        let mut double=Frame{w:got.w,h:got.h,d:got.d.clone()};super::super::pipeline::output_unfinished(&p,&mut double).unwrap();
        assert!(double.d.iter().zip(&got.d).any(|(a,b)|(a-b).abs()>0.04));
        let err=super::super::pipeline::output(&p,&mut frame()).unwrap_err();
        assert!(err.contains("does not support"));
    }

    #[test]
    fn display_finish_pin_survives_relative_collect_but_rejects_replacement() {
        let d=Fixture::new();let path=d.lut();let mut p=project();
        p.display_finish=Some(Profile::from_request(&p,vec![RequestStep::Lut{path:path.to_string_lossy().into_owned(),intensity:1.}]).unwrap());
        let prep=Prepared::for_project(&p).unwrap().unwrap();
        let mut a=frame();output(&p,&mut a,5,Some(&prep)).unwrap();
        let json=serde_json::to_vec(&p).unwrap();let mut q:Project=serde_json::from_slice(&json).unwrap();
        q.base_dir=Some(d.0.clone());
        assert_eq!(q.external_refs()[0].field,"display_finish.steps[0].path");
        q.set_ref("display_finish.steps[0].path","finish.cube").unwrap();
        let another=Prepared::for_project(&q).unwrap().unwrap();
        let mut b=frame();output(&q,&mut b,5,Some(&another)).unwrap();assert_eq!(a.d,b.d);
        let text=std::fs::read_to_string(&path).unwrap();let changed=text.replacen("0.18 0.24 0.36","0.19 0.24 0.36",1);
        assert_eq!(text.len(),changed.len());std::fs::write(path,changed).unwrap();
        assert!(Prepared::for_project(&q).is_err());
        // Already prepared immutable table continues deterministically for the in-flight export.
        let mut c=frame();output(&p,&mut c,5,Some(&prep)).unwrap();assert_eq!(a.d,c.d);
        q.color_pipeline.gamut_compress=true;
        assert!(q.display_finish.as_ref().unwrap().check_binding(&q.color_pipeline).is_err());
    }

    #[test]
    fn display_finish_absent_is_exact_and_grain_uses_absolute_seed() {
        let mut p=project();let mut expected=frame();let mut got=frame();
        super::super::pipeline::output(&p,&mut expected).unwrap();output(&p,&mut got,33,None).unwrap();assert_eq!(expected.d,got.d);
        assert!(!serde_json::to_string(&p).unwrap().contains("display_finish"));
        p.display_finish=Some(Profile::from_request(&p,vec![RequestStep::FilmFinish{params:BTreeMap::from([
            ("grain".into(),0.035),("bloom".into(),0.),("halation".into(),0.),("vignette".into(),0.)])}]).unwrap());
        let prep=Prepared::for_project(&p).unwrap().unwrap();
        let f=||Frame{w:64,h:48,d:(0..64*48).flat_map(|_|[0.18,0.22,0.15,1.]).collect()};
        let(mut a,mut b,mut c)=(f(),f(),f());
        output(&p,&mut a,42,Some(&prep)).unwrap();output(&p,&mut b,42,Some(&prep)).unwrap();output(&p,&mut c,43,Some(&prep)).unwrap();
        assert_eq!(a.d,b.d);assert_ne!(a.d,c.d);
    }

    #[test]
    fn display_finish_rejects_undeclared_domains_and_invalid_steps() {
        let mut legacy=project();legacy.hdr_tonemap=true;
        assert!(Profile::from_request(&legacy,vec![RequestStep::Cdl{params:BTreeMap::new()}]).is_err());
        assert!(prepare_evidence(&legacy).is_err());
        let mut p=project();p.color_pipeline.output_transfer=6;p.color_pipeline.output_gamut=1;
        assert!(Profile::from_request(&p,vec![RequestStep::Cdl{params:BTreeMap::new()}]).is_err());
        let p=project();
        assert!(Profile::from_request(&p,vec![]).is_err());
        for params in [BTreeMap::from([("wrapper_transfer".into(),1.)]),BTreeMap::from([("power_r".into(),0.)]),BTreeMap::from([("saturation".into(),f64::NAN)])] {
            assert!(Profile::from_request(&p,vec![RequestStep::Cdl{params}]).is_err());
        }
        assert!(Profile::from_request(&p,vec![RequestStep::FilmFinish{params:BTreeMap::from([("grain".into(),1.)])}]).is_err());
    }
}
