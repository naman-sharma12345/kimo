use super::mesh::Mesh;
use serde::{Serialize,Deserialize};
#[derive(Clone,Debug,Serialize,Deserialize)]pub struct Ray {pub origin:[f64;3],pub direction:[f64;3],pub t_min:f64,pub t_max:f64}
#[derive(Clone,Debug,Serialize)]pub struct Hit {pub triangle:usize,pub t:f64,pub barycentric:[f64;3]}
#[derive(Clone,Debug,Serialize)]pub struct BvhNode {pub bounds:[[f64;3];2],pub children:Option<[usize;2]>,pub triangles:Vec<usize>}
#[derive(Clone,Debug,Serialize)]pub struct Bvh {pub nodes:Vec<BvhNode>}
fn sub(a:[f64;3],b:[f64;3])->[f64;3]{std::array::from_fn(|i|a[i]-b[i])}
fn dot(a:[f64;3],b:[f64;3])->f64{a.iter().zip(b).map(|(a,b)|a*b).sum()}
fn cross(a:[f64;3],b:[f64;3])->[f64;3]{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn triangle(mesh:&Mesh,id:usize,r:&Ray)->Option<Hit>{let idx=mesh.indices[id];let a=mesh.positions[idx[0] as usize];let e1=sub(mesh.positions[idx[1] as usize],a);let e2=sub(mesh.positions[idx[2] as usize],a);let p=cross(r.direction,e2);let det=dot(e1,p);if det.abs()<1e-15{return None;}let q=sub(r.origin,a);let u=dot(q,p)/det;if !(0.0..=1.0).contains(&u){return None;}let v=dot(r.direction,cross(q,e1))/det;if v<0.0||u+v>1.0{return None;}let t=dot(e2,cross(q,e1))/det;if !t.is_finite()||t<r.t_min||t>r.t_max{return None;}Some(Hit{triangle:id,t,barycentric:[1.0-u-v,u,v]})}
fn slab(bounds:[[f64;3];2],r:&Ray,limit:f64)->bool{let mut near=r.t_min;let mut far=r.t_max.min(limit);for j in 0..3{if r.direction[j]==0.0{if r.origin[j]<bounds[0][j]||r.origin[j]>bounds[1][j]{return false;}continue;}let a=(bounds[0][j]-r.origin[j])/r.direction[j];let b=(bounds[1][j]-r.origin[j])/r.direction[j];near=near.max(a.min(b));far=far.min(a.max(b));if near>far{return false;}}true}
fn valid_ray(r:&Ray)->Result<(),String>{if r.origin.iter().chain(r.direction.iter()).chain([r.t_min,r.t_max].iter()).any(|v|!v.is_finite()||v.abs()>1e12)||r.direction.iter().all(|v|*v==0.0)||r.t_min<0.0||r.t_max<r.t_min{return Err("finite bounded nonzero ray and0<=t_min<=t_max required".into());}Ok(())}
impl Bvh {
 pub fn build(mesh:&Mesh)->Result<Self,String>{mesh.validate()?;let mut out=Self{nodes:Vec::new()};
  fn build(out:&mut Bvh,m:&Mesh,mut ids:Vec<usize>)->usize{crate::guard::check();let mut b=[[f64::INFINITY;3],[f64::NEG_INFINITY;3]];for id in &ids{for i in m.indices[*id]{let p=m.positions[i as usize];for j in 0..3{b[0][j]=b[0][j].min(p[j]);b[1][j]=b[1][j].max(p[j]);}}}let index=out.nodes.len();out.nodes.push(BvhNode{bounds:b,children:None,triangles:Vec::new()});if ids.len()<=4{out.nodes[index].triangles=ids;return index;}let axis=(0..3).max_by(|a,c|(b[1][*a]-b[0][*a]).total_cmp(&(b[1][*c]-b[0][*c]))).unwrap();let center=|id:usize|m.indices[id].iter().map(|i|m.positions[*i as usize][axis]).sum::<f64>()/3.0;ids.sort_by(|a,b|center(*a).total_cmp(&center(*b)).then(a.cmp(b)));let other=ids.split_off(ids.len()/2);let a=build(out,m,ids);let b=build(out,m,other);out.nodes[index].children=Some([a,b]);index}
  build(&mut out,mesh,(0..mesh.indices.len()).collect());Ok(out)
 }
 pub fn raycast(&self,mesh:&Mesh,r:&Ray)->Result<Option<Hit>,String>{mesh.validate()?;valid_ray(r)?;let mut best:Option<Hit>=None;let mut stack=vec![0usize];while let Some(i)=stack.pop(){crate::guard::check();let n=self.nodes.get(i).ok_or("invalid BVH node")?;if !slab(n.bounds,r,best.as_ref().map(|h|h.t).unwrap_or(r.t_max)){continue;}if let Some(children)=n.children{stack.extend(children);}for id in &n.triangles{if *id>=mesh.indices.len(){return Err("BVH mesh mismatch".into());}if let Some(h)=triangle(mesh,*id,r){if best.as_ref().map(|b|h.t<b.t||h.t==b.t&&h.triangle<b.triangle).unwrap_or(true){best=Some(h);}}}}Ok(best)}
}
/// Prepared immutable triangle geometry and BVH for repeated exact segment visibility.
/// Unlike the public debug raycast, no full mesh revalidation per ray, and no direction jitter.
/// Sheared ray-space edge tests share identical arithmetic for adjacent triangle edges.
pub(super) struct Occluders { mesh:Mesh, bvh:Bvh }
impl Occluders {
 pub(super) fn build(mesh:Mesh)->Result<Self,String>{let bvh=Bvh::build(&mesh)?;Ok(Self{mesh,bvh})}
 pub(super) fn triangles(&self)->usize{self.mesh.indices.len()}
 /// The immutable tree visits/charges each node and each leaf triangle
 /// at most once in a single query (including all rejected candidates).
 pub(super) fn max_query_work(&self)->u64{
  self.bvh.nodes.len() as u64+self.mesh.indices.len() as u64
 }
 pub(super) fn triangle_points(&self,id:usize)->[[f64;3];3]{self.mesh.indices[id].map(|i|self.mesh.positions[i as usize])}
 pub(super) fn blocked(&self,r:&Ray,work:&mut u64)->Result<bool,String>{self.blocked_except(r,work,None)}
 pub(super) fn blocked_except(&self,r:&Ray,work:&mut u64,skip:Option<usize>)->Result<bool,String>{Ok(self.query(r,work,true,|id|Some(id)!=skip,|_|Ok(true))?.is_some())}
 pub(super) fn closest(&self,r:&Ray,work:&mut u64,accept:impl Fn(usize)->bool)->Result<Option<Hit>,String>{self.query(r,work,false,accept,|_|Ok(true))}
 /// An authored geometric cutout is decided only after the actual watertight
 /// barycentric intersection. Rejecting a hit never advances t_min, prunes
 /// further geometry or prevents an accepted coplanar candidate winning.
 pub(super) fn closest_hit(&self,r:&Ray,work:&mut u64,accept:impl Fn(usize)->bool,hit:impl FnMut(&Hit)->Result<bool,String>)->Result<Option<Hit>,String>{self.query(r,work,false,accept,hit)}
 pub(super) fn blocked_hit_except(&self,r:&Ray,work:&mut u64,skip:Option<usize>,hit:impl FnMut(&Hit)->Result<bool,String>)->Result<bool,String>{Ok(self.query(r,work,true,|id|Some(id)!=skip,hit)?.is_some())}
 fn query(&self,r:&Ray,work:&mut u64,any:bool,accept:impl Fn(usize)->bool,mut accept_hit:impl FnMut(&Hit)->Result<bool,String>)->Result<Option<Hit>,String>{
  valid_ray(r)?;
  // No basis work for rays reaching zero accepted triangles.
  let mut kernel=RayKernel::new(r);
  fn charge(work:&mut u64)->Result<(),String>{*work=work.checked_sub(1).ok_or("limit_exceeded: native opaque ray traversal work budget")?;if *work%4096==0{crate::guard::check();}Ok(())}
  // Median-split tree over <=1M triangles has depth <=20. Fixed stack avoids
  // allocations per ray. Traversal budget charges empty branches and triangle tests.
  let mut stack=[0usize;32];let mut count=1;let mut best:Option<Hit>=None;
  while count>0{count-=1;let i=stack[count];charge(work)?;let n=&self.bvh.nodes[i];if !slab(n.bounds,r,best.as_ref().map(|h|h.t).unwrap_or(r.t_max)){continue;}
   if let Some([a,b])=n.children{if count+2>stack.len(){return Err("internal: native opaque ray BVH depth exceeded".into());}stack[count]=a;stack[count+1]=b;count+=2;}
   for &id in &n.triangles{charge(work)?;if !accept(id){continue;}if let Some((t,barycentric))=kernel.intersect(self.triangle_points(id)){
    let h=Hit{triangle:id,t,barycentric};if !accept_hit(&h)?{continue;}if any{return Ok(Some(h));}
    if best.as_ref().map(|b|t<b.t||(t==b.t&&id<b.triangle)).unwrap_or(true){best=Some(h);}
   }}
  }Ok(best)
 }
 // Pre-change traversal and intersection, compiled only for bitwise oracle.
 #[cfg(test)]
 fn query_original(&self,r:&Ray,work:&mut u64,any:bool,accept:impl Fn(usize)->bool)->Result<Option<Hit>,String>{
  valid_ray(r)?;
  fn charge(work:&mut u64)->Result<(),String>{*work=work.checked_sub(1).ok_or("limit_exceeded: native opaque ray traversal work budget")?;if *work%4096==0{crate::guard::check();}Ok(())}
  // Median-split tree over <=1M triangles has depth <=20. Fixed stack avoids
  // allocations per ray. Traversal budget charges empty branches and triangle tests.
  let mut stack=[0usize;32];let mut count=1;let mut best:Option<Hit>=None;
  while count>0{count-=1;let i=stack[count];charge(work)?;let n=&self.bvh.nodes[i];if !slab(n.bounds,r,best.as_ref().map(|h|h.t).unwrap_or(r.t_max)){continue;}
   if let Some([a,b])=n.children{if count+2>stack.len(){return Err("internal: native opaque ray BVH depth exceeded".into());}stack[count]=a;stack[count+1]=b;count+=2;}
   for &id in &n.triangles{charge(work)?;if !accept(id){continue;}if let Some((t,barycentric))=watertight_segment_original(self.triangle_points(id),r){
    let h=Hit{triangle:id,t,barycentric};if any{return Ok(Some(h));}
    if best.as_ref().map(|b|t<b.t||(t==b.t&&id<b.triangle)).unwrap_or(true){best=Some(h);}
   }}
  }Ok(best)
 }
}
/// The dominant ray axis, handedness, and two shear coefficients depend
/// only on the ray direction. Reuse exactly these values across all tested
/// triangles, without replacing per-vertex division by multiplication by a
/// reciprocal (that changes rounding on closed shared edges).
#[derive(Clone,Copy)]
struct RayShear{ kx:usize,ky:usize,kz:usize,sx:f64,sy:f64 }
impl RayShear{
 fn prepare(r:&Ray)->Self{
  let kz=(0..3).max_by(|&a,&b|r.direction[a].abs().total_cmp(&r.direction[b].abs())).unwrap();
  let(mut kx,mut ky)=((kz+1)%3,(kz+2)%3);if r.direction[kz]<0.{std::mem::swap(&mut kx,&mut ky);}
  let sx=r.direction[kx]/r.direction[kz];let sy=r.direction[ky]/r.direction[kz];
  Self{kx,ky,kz,sx,sy}
 }
}
struct RayKernel<'a>{ray:&'a Ray,shear:Option<RayShear>}
impl<'a> RayKernel<'a>{
 fn new(ray:&'a Ray)->Self{Self{ray,shear:None}}
 /// Same original watertight segment arithmetic; the only hoist is the
 /// direction-only basis. No heap allocation or work-budget reclassification.
 fn intersect(&mut self,p:[[f64;3];3])->Option<(f64,[f64;3])>{
  let r=self.ray;
  let RayShear{kx,ky,kz,sx,sy}=*self.shear.get_or_insert_with(||RayShear::prepare(r));
  let q=p.map(|v|{let a=sub(v,r.origin);[a[kx]-sx*a[kz],a[ky]-sy*a[kz],a[kz]/r.direction[kz]]});
  let e=[q[1][0]*q[2][1]-q[1][1]*q[2][0],q[2][0]*q[0][1]-q[2][1]*q[0][0],q[0][0]*q[1][1]-q[0][1]*q[1][0]];
  if e.iter().any(|v|*v<0.)&&e.iter().any(|v|*v>0.){return None;}
  let det=e.iter().sum::<f64>();if det==0.||!det.is_finite(){return None;}
  let t=(e[0]*q[0][2]+e[1]*q[1][2]+e[2]*q[2][2])/det;
  if t.is_finite()&&t>=r.t_min&&t<=r.t_max{Some((t,e.map(|v|v/det)))}else{None}
 }
}
/// Shear along the dominant ray axis (Woop/Benthin/Wald ray-space formulation).
/// The edge equations are two-sided, use no scene-scale-dependent determinant epsilon,
/// and accept shared boundaries. Input mesh/ray validated by the caller.
pub(super) fn watertight_segment(p:[[f64;3];3],r:&Ray)->Option<(f64,[f64;3])>{RayKernel::new(r).intersect(p)}
/// Exact pre-hoist oracle; intentionally does not call RayShear or RayKernel.
#[cfg(test)]
fn watertight_segment_original(p:[[f64;3];3],r:&Ray)->Option<(f64,[f64;3])>{
 let kz=(0..3).max_by(|&a,&b|r.direction[a].abs().total_cmp(&r.direction[b].abs())).unwrap();
 let(mut kx,mut ky)=((kz+1)%3,(kz+2)%3);if r.direction[kz]<0.{std::mem::swap(&mut kx,&mut ky);}
 let sx=r.direction[kx]/r.direction[kz];let sy=r.direction[ky]/r.direction[kz];
 let q=p.map(|v|{let a=sub(v,r.origin);[a[kx]-sx*a[kz],a[ky]-sy*a[kz],a[kz]/r.direction[kz]]});
 let e=[q[1][0]*q[2][1]-q[1][1]*q[2][0],q[2][0]*q[0][1]-q[2][1]*q[0][0],q[0][0]*q[1][1]-q[0][1]*q[1][0]];
 if e.iter().any(|v|*v<0.)&&e.iter().any(|v|*v>0.){return None;}
 let det=e.iter().sum::<f64>();if det==0.||!det.is_finite(){return None;}
 let t=(e[0]*q[0][2]+e[1]*q[1][2]+e[2]*q[2][2])/det;
 if t.is_finite()&&t>=r.t_min&&t<=r.t_max{Some((t,e.map(|v|v/det)))}else{None}
}
pub fn brute_force(mesh:&Mesh,r:&Ray)->Result<Option<Hit>,String>{mesh.validate()?;valid_ray(r)?;let mut best:Option<Hit>=None;for i in 0..mesh.indices.len(){if let Some(h)=triangle(mesh,i,r){if best.as_ref().map(|b|h.t<b.t).unwrap_or(true){best=Some(h);}}}Ok(best)}
/// Plane convention dot(n,p)+d>=0 is inside. Boundary boxes retained.
pub fn intersects_frustum(bounds:[[f64;3];2],planes:[[f64;4];6])->Result<bool,String>{if bounds.iter().flatten().chain(planes.iter().flatten()).any(|v|!v.is_finite())||(0..3).any(|i|bounds[0][i]>bounds[1][i]){return Err("finite ordered bounds and planes required".into());}for p in planes{if p[..3].iter().all(|v|*v==0.0){return Err("frustum plane normal nonzero required".into());}let far:[f64;3]=std::array::from_fn(|j|if p[j]>=0.0{bounds[1][j]}else{bounds[0][j]});if p[0]*far[0]+p[1]*far[1]+p[2]*far[2]+p[3]<0.0{return Ok(false);}}Ok(true)}


#[cfg(test)]
mod tests{
 use super::*;
 use crate::threed::primitives::{generate,Primitive};
 fn close(a:f64,b:f64)->bool{(a-b).abs()<=1e-12*b.abs().max(1.0)}
 // MT_* are an independent Python transcription of the standard Moller-Trumbore
 // ray-triangle intersection (same algebra as `triangle` above), pinned at 1e-12.
 pub const MT_TRI:[[f64;3];3]=[[0.00000000000000000e+00,0.00000000000000000e+00,0.00000000000000000e+00],[2.00000000000000000e+00,0.00000000000000000e+00,0.00000000000000000e+00],[0.00000000000000000e+00,2.00000000000000000e+00,0.00000000000000000e+00]];
 pub const MT_RAYS:[([f64;3],[f64;3]);6]=[([5.00000000000000000e-01,5.00000000000000000e-01,1.00000000000000000e+00],[0.00000000000000000e+00,0.00000000000000000e+00,-1.00000000000000000e+00]),([5.00000000000000000e-01,5.00000000000000000e-01,-1.00000000000000000e+00],[0.00000000000000000e+00,0.00000000000000000e+00,1.00000000000000000e+00]),([1.50000000000000000e+00,4.00000000000000022e-01,2.00000000000000000e+00],[0.00000000000000000e+00,0.00000000000000000e+00,-2.00000000000000000e+00]),([3.00000000000000000e+00,5.00000000000000000e-01,1.00000000000000000e+00],[0.00000000000000000e+00,0.00000000000000000e+00,-1.00000000000000000e+00]),([5.00000000000000000e-01,5.00000000000000000e-01,1.00000000000000000e+00],[1.00000000000000000e+00,0.00000000000000000e+00,0.00000000000000000e+00]),([5.00000000000000000e-01,5.00000000000000000e-01,1.00000000000000000e+00],[0.00000000000000000e+00,0.00000000000000000e+00,1.00000000000000000e+00])];
 pub const MT_EXPECTED:[Option<(f64,[f64;3])>;6]=[
 Some((1.00000000000000000e+00,[5.00000000000000000e-01,2.50000000000000000e-01,2.50000000000000000e-01])),
 Some((1.00000000000000000e+00,[5.00000000000000000e-01,2.50000000000000000e-01,2.50000000000000000e-01])),
 Some((1.00000000000000000e+00,[4.99999999999999889e-02,7.50000000000000000e-01,2.00000000000000011e-01])),
 None,
 None,
 None,
 ];
 fn unit_triangle_mesh()->Mesh{Mesh{positions:MT_TRI.to_vec(),indices:vec![[0,1,2]]}}
 struct Xor(u64);
 impl Xor{fn next(&mut self)->u64{self.0^=self.0<<13;self.0^=self.0>>7;self.0^=self.0<<17;self.0}fn f(&mut self)->f64{(self.next()>>11)as f64/(1u64<<53)as f64}}

 #[test]fn moller_trumbore_matches_python_oracle(){let m=unit_triangle_mesh();for (ri,(o,d)) in MT_RAYS.iter().enumerate(){let r=Ray{origin:*o,direction:*d,t_min:0.,t_max:1e12};let got=brute_force(&m,&r).unwrap();match(got,MT_EXPECTED[ri]){(None,None)=>{},(Some(h),Some((t,b)))=>{assert!(close(h.t,t),"ray {ri} t {} want {t}",h.t);for j in 0..3{assert!(close(h.barycentric[j],b[j]),"ray {ri} bary[{j}]");}},(g,e)=>panic!("ray {ri}: got {g:?} want {e:?}")}}}
 #[test]fn bvh_raycast_parity_with_brute_force_and_hit_point_consistent(){let g=generate(&Primitive::Sphere{radius:1.,longitude_slices:16,latitude_slices:8}).unwrap();let m=g.mesh();let bvh=Bvh::build(&m).unwrap();let mut rng=Xor(0x1234_5678_9abc_def1);
  for i in 0..300{let o=[(rng.f()-0.5)*6.,(rng.f()-0.5)*6.,(rng.f()-0.5)*6.];let d=[rng.f()-0.5,rng.f()-0.5,rng.f()-0.5];let r=Ray{origin:o,direction:d,t_min:0.,t_max:1e12};
   let a=bvh.raycast(&m,&r).unwrap();let b=brute_force(&m,&r).unwrap();match(&a,&b){(None,None)=>{},(Some(x),Some(y))=>{assert!((x.t-y.t).abs()<1e-9,"ray {i}: bvh t {} vs brute {}",x.t,y.t);
    let idx=m.indices[x.triangle];let p:Vec<f64>=(0..3).map(|j|(0..3).map(|k|x.barycentric[k]*m.positions[idx[k]as usize][j]).sum()).collect();for j in 0..3{assert!((p[j]-(o[j]+x.t*d[j])).abs()<1e-9,"ray {i}: barycentric hit point equals origin+t*dir axis {j}");}},_=>panic!("ray {i}: bvh {a:?} vs brute {b:?}")}}}
 #[test]fn bvh_structure_leaf_bounds_and_coverage(){let g=generate(&Primitive::Sphere{radius:1.,longitude_slices:16,latitude_slices:8}).unwrap();let m=g.mesh();let bvh=Bvh::build(&m).unwrap();
  let mut seen=vec![0usize;m.indices.len()];for n in &bvh.nodes{for id in &n.triangles{seen[*id]+=1;assert!(n.triangles.len()<=4,"leaf holds at most 4 triangles");for i in m.indices[*id]{for j in 0..3{let p=m.positions[i as usize][j];assert!(p>=n.bounds[0][j]-1e-12&&p<=n.bounds[1][j]+1e-12,"node bounds contain its triangles");}}}}
  assert!(seen.iter().all(|c|*c==1),"every triangle in exactly one leaf");
  let mb=m.bounds().unwrap();for j in 0..3{assert!(close(bvh.nodes[0].bounds[0][j],mb[0][j])&&close(bvh.nodes[0].bounds[1][j],mb[1][j]),"root bounds equal mesh bounds axis {j}");}}
 #[test]fn valid_ray_typed_errors(){let m=unit_triangle_mesh();let ray=|o,d,t0,t1|Ray{origin:o,direction:d,t_min:t0,t_max:t1};
  assert_eq!(brute_force(&m,&ray([0.;3],[0.;3],0.,1.)).unwrap_err(),"finite bounded nonzero ray and0<=t_min<=t_max required");
  assert_eq!(brute_force(&m,&ray([0.;3],[0.,0.,1.],2.,1.)).unwrap_err(),"finite bounded nonzero ray and0<=t_min<=t_max required");
  assert_eq!(brute_force(&m,&ray([0.;3],[0.,0.,1.],-1.,1.)).unwrap_err(),"finite bounded nonzero ray and0<=t_min<=t_max required");
  assert_eq!(brute_force(&m,&ray([0.,f64::NAN,0.],[0.,0.,1.],0.,1.)).unwrap_err(),"finite bounded nonzero ray and0<=t_min<=t_max required");}
 #[test]fn frustum_planes_box_cases_and_typed_errors(){let p=[[-1.,0.,0.,1.],[1.,0.,0.,1.],[0.,-1.,0.,1.],[0.,1.,0.,1.],[0.,0.,-1.,1.],[0.,0.,1.,1.]];
  assert!(intersects_frustum([[-0.5,-0.5,-0.5],[0.5,0.5,0.5]],p).unwrap(),"box fully inside");
  assert!(intersects_frustum([[1.,1.,1.],[2.,2.,2.]],p).unwrap(),"corner-touching boundary box retained");
  assert!(!intersects_frustum([[1.0001,-0.5,-0.5],[2.,0.5,0.5]],p).unwrap(),"box beyond +x face rejected");
  assert!(!intersects_frustum([[-2.,-0.5,-0.5],[-1.0001,0.5,0.5]],p).unwrap(),"box beyond -x face rejected");
  assert!(!intersects_frustum([[-0.5,1.0001,-0.5],[0.5,2.,0.5]],p).unwrap(),"box beyond +y face rejected");
  assert!(!intersects_frustum([[-0.5,-0.5,1.0001],[0.5,0.5,2.]],p).unwrap(),"box beyond +z face rejected");
  let mut bad=p;bad[0]=[0.,0.,0.,1.];assert_eq!(intersects_frustum([[0.;3],[1.;3]],bad).unwrap_err(),"frustum plane normal nonzero required");
  assert_eq!(intersects_frustum([[1.;3],[0.;3]],p).unwrap_err(),"finite ordered bounds and planes required");
  let mut nan=[[0.;3],[1.;3]];nan[0][1]=f64::NAN;assert_eq!(intersects_frustum(nan,p).unwrap_err(),"finite ordered bounds and planes required");}
}

#[cfg(test)]
mod shadow_segments {
 use super::*;
 #[test]
 fn nearest_watertight_barycentrics_are_hit_identity_and_depth(){
  let m=Mesh{positions:vec![[0.,0.,2.],[2.,0.,2.],[0.,2.,2.],[0.,0.,1.],[2.,0.,1.],[0.,2.,1.]],indices:vec![[0,1,2],[3,4,5],[3,4,5]]};
  let g=Occluders::build(m).unwrap();
  let ray=Ray{origin:[0.4,0.6,0.],direction:[0.,0.,2.],t_min:0.,t_max:3.};
  let mut work=1000;
  let h=g.closest(&ray,&mut work,|_|true).unwrap().unwrap();
  assert_eq!(h.triangle,1);assert_eq!(h.t,0.5);
  for (a,b) in h.barycentric.into_iter().zip([0.5,0.2,0.3]){assert!((a-b).abs()<1e-14);}
  let h=g.closest(&ray,&mut work,|i|i==0).unwrap().unwrap();assert_eq!(h.triangle,0);assert_eq!(h.t,1.);
  let mut clipped=ray.clone();clipped.t_min=0.6;
  assert_eq!(g.closest(&clipped,&mut work,|_|true).unwrap().unwrap().triangle,0);
  assert!(g.blocked_except(&ray,&mut work,Some(1)).unwrap()); // duplicate remains a real caster
 }
 #[test]
 fn post_hit_cutout_does_not_prune_deeper_or_coplanar_candidates(){
  let m=Mesh{positions:vec![[0.,0.,1.],[2.,0.,1.],[0.,2.,1.],[0.,0.,2.],[2.,0.,2.],[0.,2.,2.]],indices:vec![[0,1,2],[0,1,2],[3,4,5]]};
  let g=Occluders::build(m).unwrap();
  let r=Ray{origin:[0.4,0.6,0.],direction:[0.,0.,1.],t_min:0.,t_max:3.};
  let mut work=1000;
  let h=g.closest_hit(&r,&mut work,|_|true,|h|Ok(h.triangle!=0)).unwrap().unwrap();
  assert_eq!((h.triangle,h.t),(1,1.)); // rejected coincident triangle cannot hide a solid one
  let h=g.closest_hit(&r,&mut work,|_|true,|h|Ok(h.triangle==2)).unwrap().unwrap();
  assert_eq!((h.triangle,h.t),(2,2.)); // rejection did not prune actual deeper surface
  for (a,b) in h.barycentric.into_iter().zip([0.5,0.2,0.3]){assert!((a-b).abs()<1e-14);}
  assert!(!g.blocked_hit_except(&r,&mut work,None,|_|Ok(false)).unwrap());
  assert!(g.blocked_hit_except(&r,&mut work,None,|h|Ok(h.triangle==2)).unwrap());
  assert!(!g.blocked_hit_except(&r,&mut work,Some(2),|h|Ok(h.triangle==2)).unwrap());
  let short=Ray{t_max:1.5,..r.clone()};
  assert!(!g.blocked_hit_except(&short,&mut work,None,|h|Ok(h.triangle==2)).unwrap());
  assert!(g.closest_hit(&r,&mut work,|_|true,|_|Err("typed mask error".into())).unwrap_err().contains("typed mask error"));
 }
 #[test]
 fn watertight_shared_edge_axial_rays_and_scale_independence(){
  for scale in [1e-12,1e-7,1.,1000000.]{
   let m=Mesh{positions:vec![[0.,0.,0.],[scale,0.,0.],[scale,scale,0.],[0.,scale,0.]],indices:vec![[0,1,2],[0,2,3]]};
   let g=Occluders::build(m).unwrap();let mut budget=1000;
   for sign in [-1.,1.]{
    let ray=|xy:[f64;2],limit:f64|Ray{origin:[xy[0]*scale,xy[1]*scale,sign*scale],direction:[0.,0.,-sign],t_min:0.,t_max:limit*scale};
    for p in [[0.,0.],[0.25,0.25],[0.5,0.5],[1.,1.],[0.75,0.25],[0.25,0.75]]{
     assert!(g.blocked(&ray(p,1.5),&mut budget).unwrap(),"scale {scale}, sign {sign}, p {p:?}");
     assert!(!g.blocked(&ray(p,0.99),&mut budget).unwrap());
    }
    assert!(!g.blocked(&ray([1.01,0.5],1.5),&mut budget).unwrap());
   }
   assert!(g.blocked(&Ray{origin:[0.,0.,scale],direction:[0.,0.,-1.],t_min:0.,t_max:2.*scale},&mut 0).is_err());
  }
 }
}

#[cfg(test)]
mod prepared_ray_oracle {
 use super::*;
 use std::cell::Cell;

 fn segment_bits(x:Option<(f64,[f64;3])>)->Option<(u64,[u64;3])>{
  x.map(|(t,b)|(t.to_bits(),b.map(f64::to_bits)))
 }
 fn hit_bits(x:Result<Option<Hit>,String>)->Result<Option<(usize,u64,[u64;3])>,String>{
  x.map(|h|h.map(|v|(v.triangle,v.t.to_bits(),v.barycentric.map(f64::to_bits))))
 }

 #[test]
 fn original_triangle_math_is_bit_exact_on_signed_zero_ties_and_degenerate_scales(){
  // Shared closed edges, duplicated vertices, zero-area faces, dominant-axis
  // ties, both signs, nonunit rays and extremely small finite components.
  let mut compared=0usize;
  for s in [1e-12,1e-7,1.,1e6] {
   let a=[-0.0,0.0,0.0];
   let b=[s,-0.0,0.0];
   let c=[s,s,0.0];
   let d=[0.0,s,-0.0];
   let tris=[[a,b,c],[a,c,d],[a,a,d],[c,b,a],[a,a,a]];
   for xy in [[0.,0.],[0.25,0.25],[0.5,0.5],[1.,1.],[0.75,0.25],[1.01,0.5]] {
    for direction in [[-0.0,0.,-1.],[0.,-0.,1.],[0.,0.,-2.],[1.,1.,-1.],
                      [-1.,1.,-1.],[1.,-1.,1.],[f64::from_bits(1),-0.,-1.],
                      [0.,0.,-f64::MIN_POSITIVE],[0.,0.,-f64::from_bits(1)]] {
     let ray=Ray{origin:[xy[0]*s,xy[1]*s,-direction[2].signum()*s],
      direction,t_min:0.,t_max:2.*s};
     valid_ray(&ray).unwrap();
     let mut kernel=RayKernel::new(&ray);
     assert!(kernel.shear.is_none());
     for p in tris{
      assert_eq!(segment_bits(kernel.intersect(p)),segment_bits(watertight_segment_original(p,&ray)),
                 "scale {s} origin {:?} direction {:?}",ray.origin,ray.direction);
      assert!(kernel.shear.is_some());
      compared+=1;
     }
    }
   }
  }
  assert_eq!(compared,1080);
 }

 fn layers()->Mesh{
  let mut m=Mesh{positions:vec![],indices:vec![]};
  for layer in 0..24{
   let z=1.+layer as f64/3.;
   let n=m.positions.len() as u32;
   m.positions.extend([[0.,0.,z],[2.,0.,z],[2.,2.,z],[0.,2.,z]]);
   // Shared diagonal, equal-time duplicates, and degenerate triangle.
   m.indices.extend([[n,n+1,n+2],[n,n+2,n+3],[n,n+1,n+2],[n,n,n]]);
  }
  m
 }
 struct Xor(u64);
 impl Xor{
  fn f(&mut self)->f64{let mut x=self.0;x^=x<<13;x^=x>>7;x^=x<<17;self.0=x;
   (x>>11) as f64/(1u64<<53) as f64}
 }

 #[test]
 fn prepared_ray_preserves_old_traversal_visibility_ties_filters_and_budget(){
  let g=Occluders::build(layers()).unwrap();
  let mut rays=Vec::new();
  for xy in [[0.,0.],[0.2,0.4],[1.,1.],[2.,2.],[2.01,1.],[0.,2.]]{
   for (oz,d) in [(0.,[-0.0,0.,1.]),(12.,[0.,-0.,-2.]),(0.,[0.3,0.2,1.]),
                  (0.,[1.,1.,1.]),(12.,[-1.,1.,-1.]),(1.,[0.,0.,1.])]{
    for hi in [0.9,1.,2.,12.]{
     rays.push(Ray{origin:[xy[0],xy[1],oz],direction:d,t_min:0.,t_max:hi});
    }
   }
  }
  let mut rng=Xor(0x513845a9ba78edc1);
  for _ in 0..256{
   rays.push(Ray{origin:[rng.f()*4.-1.,rng.f()*4.-1.,if rng.f()<0.5{0.}else{12.}],
    direction:[rng.f()-0.5,rng.f()-0.5,2.*rng.f()-1.],t_min:0.,t_max:16.});
  }
  let mut old_triangle_bases=0usize;
  let mut prepared_ray_bases=0usize;
  let mut compared=0usize;
  for r in &rays{
   for any in [false,true]{
    for filter in 0..3{
     let allowed=|i|match filter{0=>true,1=>i%3!=1,_=>false};
     let old_calls=Cell::new(0usize);let new_calls=Cell::new(0usize);
     let mut a=10000;let mut b=a;
     let old=g.query_original(r,&mut a,any,|i|{
      let ok=allowed(i);if ok{old_calls.set(old_calls.get()+1)}ok
     });
     let new=g.query(r,&mut b,any,|i|{
      let ok=allowed(i);if ok{new_calls.set(new_calls.get()+1)}ok
     }, |_| Ok(true));
     assert_eq!(hit_bits(old),hit_bits(new),"ray {:?}, any {any}, filter {filter}",r);
     assert_eq!(a,b,"charged traversal work changed");
     assert_eq!(old_calls.get(),new_calls.get(),"accepted candidates changed");
     // Actual accepted-primitive counts from the old and current traversal;
     // production kernel's lazy Option can construct exactly one basis per
     // non-empty sequence. These are basis counts, not throughput timings.
     old_triangle_bases+=old_calls.get();
     prepared_ray_bases+=usize::from(new_calls.get()>0);
     compared+=1;
    }
   }
  }
  assert!(old_triangle_bases>prepared_ray_bases*2,
          "exercise repeated primitives: old {old_triangle_bases}, new {prepared_ray_bases}");
  println!("exact native BVH comparisons={compared}; accepted primitives={old_triangle_bases}, nonempty rays={prepared_ray_bases}; source-derived shear preparations={old_triangle_bases}->{prepared_ray_bases}");
  let r=&rays[0];
  for work in [0,1,2,3,8,17]{
   for any in [false,true]{
    let mut a=work;let mut b=work;
    assert_eq!(hit_bits(g.query_original(r,&mut a,any,|_|true)),
               hit_bits(g.query(r,&mut b,any,|_|true,|_|Ok(true))));
    assert_eq!(a,b,"exhausted/short budget accounting differs");
   }
  }
  for invalid in [Ray{origin:[0.;3],direction:[-0.,0.,0.],t_min:0.,t_max:1.},
                  Ray{origin:[0.;3],direction:[f64::NAN,0.,1.],t_min:0.,t_max:1.}]{
   let mut a=100;let mut b=a;
   assert_eq!(hit_bits(g.query_original(&invalid,&mut a,false,|_|true)),
              hit_bits(g.query(&invalid,&mut b,false,|_|true,|_|Ok(true))));
   assert_eq!(a,b);
  }
 }
}
