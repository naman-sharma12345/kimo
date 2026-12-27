//! Reviewed camera-axis foreground Z + binary coverage. This is primary
//! visibility only: no inferred depth, alpha/color conversion or ray caster.
use super::*;
use serde::Serialize;
const MAX_Z:f32=4e9;
#[derive(Debug)]
pub(crate) struct Map{
    w:usize,h:usize,pixels:Vec<[f32;4]>,
}
impl Map{
    /// Reuse the owned raw selected-channel EXR raster without an additional
    /// image allocation. Z was routed to RGB, M to component 3 as raw data.
    pub(crate) fn from_registered(w:usize,h:usize,pixels:Vec<[f32;4]>)->Result<Self,String>{
        if w==0||h==0||w.checked_mul(h)!=Some(pixels.len()){
            return Err("foreground holdout raster must exactly match source canvas".into())
        }
        for (i,p) in pixels.iter().enumerate(){
            if i%65536==0{crate::guard::check();}
            let z=p[0];let m=p[3];
            if p[1].to_bits()!=z.to_bits()||p[2].to_bits()!=z.to_bits(){
                return Err("foreground holdout Z channel route mismatch".into())
            }
            let valid=if m.to_bits()==0f32.to_bits(){z.to_bits()==0f32.to_bits()}
                else if m.to_bits()==1f32.to_bits(){z.is_finite()&&z>0.&&z<=MAX_Z}else{false};
            if !valid{return Err(format!("foreground holdout sample {i} needs binary +0/1 M and covered finite positive Z <=4e9 or exact uncovered +0 Z"))}
        }
        Ok(Self{w,h,pixels})
    }
    pub(super) fn validate(&self,w:usize,h:usize,opts:&CompositeOptions)->Result<(),String>{
        if self.w!=w||self.h!=h||opts.pixel_grid!=1{
            return Err("foreground holdout requires exact source raster and explicit single spatial sample (pixel_grid=1)".into())
        }
        let mandatory=Self::resident_bytes(w.checked_mul(h).ok_or("foreground holdout raster size overflow")?)?
            .checked_mul(2).ok_or("foreground holdout and opaque plate workspace overflow")?;
        let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
        if mandatory as u64>limit{return Err("limit_exceeded: mandatory foreground holdout and opaque plate exceed session memory budget".into())}
        Ok(())
    }
    pub(super) fn depth(&self,i:usize)->Option<f64>{
        let p=self.pixels[i];if p[3]==1.{Some(f64::from(p[0]))}else{None}
    }
    pub(crate) fn resident_bytes(pixels:usize)->Result<usize,String>{
        pixels.checked_mul(std::mem::size_of::<[f32;4]>()).ok_or("foreground holdout workspace overflow".into())
    }
    // Internal direct callers may supply an owned Vec with spare capacity.
    // Charge its actual retained allocation, not just the raster payload.
    pub(super) fn retained_bytes(&self)->Result<usize,String>{Self::resident_bytes(self.pixels.capacity())}
}
/// Shared intrinsic lower bound for the explicit integrated typed/probe/map
/// profile. Native registered decode owns one exact-size map; direct callers
/// also account any spare Vec capacity. Held input, one mutable tap, RGB64
/// accumulation and the exact unchanged-bit mask are the existing 57 B/pixel.
pub(crate) fn mandatory_environment_workspace(immutable:usize,pixels:usize,map_bytes:usize,held:bool)->Result<usize,String>{
    if map_bytes<Map::resident_bytes(pixels)?{return Err("foreground holdout resident storage below raster payload".into())}
    let plate=pixels.checked_mul(16).ok_or("environment holdout plate workspace overflow")?;
    let extra=if held{exposure::extra_workspace(pixels)?}else{0};
    immutable.checked_add(map_bytes).and_then(|n|n.checked_add(plate)).and_then(|n|n.checked_add(extra))
        .ok_or("immutable material, probe, foreground holdout and plate workspace overflow".into())
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct Stats{
    pub winning_holdout_subsamples:u64,
    pub suppressed_cg_subsamples:u64,
    pub suppressed_receiver_subsamples:u64,
}
/// Keep original nearest ordering; real foreground wins exact depth ties.
/// The candidate hit/receiver are the existing native ray test results,
/// not shortened rays or newly ordered BVH traversal.
pub(super) fn wins(t:f64,cg:Option<f64>,receiver:Option<f64>)->bool{
    cg.is_none_or(|z|t<=z)&&receiver.is_none_or(|z|t<=z)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn raw_holdout_contract_and_exact_order(){
        assert!(Map::from_registered(2,1,vec![[2.,2.,2.,1.],[0.;4]]).is_ok());
        for p in [[2.,2.,2.,0.],[0.,0.,0.,1.],[2.,2.,2.,0.5],[f32::INFINITY;4],[-1.,-1.,-1.,1.],[-0.,-0.,-0.,0.],[2.,1.,2.,1.]]{
            assert!(Map::from_registered(1,1,vec![p]).is_err());
        }
        assert!(wins(2.,Some(2.),Some(4.)));
        assert!(wins(4.,None,Some(4.)));
        assert!(!wins(3.,Some(2.),Some(4.)));
        assert!(!wins(5.,None,Some(4.)));
        assert!(wins(1.,None,None));
        assert_eq!(Map::resident_bytes(128).unwrap(),2048);
        assert!(Map::resident_bytes(usize::MAX).is_err());
    }
    #[test]
    fn actual_rotated_axis_projection_is_not_euclidean_distance(){
        let c=Camera{eye:[3.,-4.,1.],pan:31.,tilt:-22.,roll:13.,sensor_height:1.,focal_length:0.7,near:0.1};
        let r=CameraRays::new(&c,96,64).unwrap();
        for xy in [[0.5,0.5],[48.5,32.5],[95.5,63.5]]{
            let d=r.direction(xy[0],xy[1]);let t=r.ray_parameter_from_camera_z(d,7.).unwrap();
            let p=std::array::from_fn(|j|c.eye[j]+d[j]*t);
            let projected=c.project(p,96,64).unwrap().unwrap();
            assert!((projected[0]-xy[0]).abs()<1e-10&&(projected[1]-xy[1]).abs()<1e-10);
            assert!((projected[2]-7.).abs()<1e-12);
            if xy[0]<1.{assert!((t*d.iter().map(|x|x*x).sum::<f64>().sqrt()-7.).abs()>1.);}
        }
        let c=Camera{eye:[0.;3],pan:0.,tilt:0.,roll:0.,..c};
        let r=CameraRays::new(&c,96,64).unwrap();
        assert_eq!(r.ray_parameter_from_camera_z(r.direction(0.5,0.5),2.).unwrap().to_bits(),2f64.to_bits());
    }
}
