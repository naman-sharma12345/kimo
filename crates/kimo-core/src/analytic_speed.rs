//! Explicit v2 speed ramp: immutable curve plus compiled antiderivative.
//! Serialized separately from legacy speed_curve; legacy midpoint is unchanged.
use crate::keyframe::{Ease, Key, Prop};
use serde::{Deserialize,Deserializer,Serialize,Serializer};
use std::sync::Arc;

const MAX_KEYS:usize=200_000;
const MAX_COORD:f64=100_000_000.;
#[derive(Clone,Copy,Debug,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
enum Version{AnalyticV2}
#[derive(Debug)]
struct Data { prop:Prop, prefix:Vec<f64>, max_rate:f64, digest:String }
#[derive(Clone,Debug)]
pub struct AnalyticSpeedCurve { data:Arc<Data>, offset:f64, scale:f64 }

fn primitive(e:Ease,u:f64)->Option<f64>{
    let u=u.clamp(0.,1.);let k=10.*std::f64::consts::LN_2;
    Some(match e{
        Ease::Linear=>u*u/2.,Ease::Hold=>0.,Ease::In=>u.powi(4)/4.,
        Ease::Out=>u*u*(1.5-u+u*u/4.),
        Ease::InOut=>if u<=0.5{u.powi(4)}else{u-0.5+(1.-u).powi(4)},
        Ease::OutQuart=>u*u*(2.-2.*u+u*u-u.powi(3)/5.),
        Ease::InOutQuint=>if u<=0.5{(8./3.)*u.powi(6)}else{u-0.5+(8./3.)*(1.-u).powi(6)},
        Ease::OutExpo=>u+(-k*u).exp_m1()/k,
        Ease::InExpo=>(k*u).exp_m1()/(1024.*k),
        _=>return None,
    })
}
fn segment_area(a:&Key,b:&Key,x:f64,y:f64)->f64{
    let dt=b.t-a.t;let u0=(x-a.t)/dt;let u1=(y-a.t)/dt;
    (a.v*(y-x)+(b.v-a.v)*dt*(primitive(a.ease,u1).unwrap()-primitive(a.ease,u0).unwrap())).max(0.)
}
impl Data {
    fn new(prop:Prop)->Result<Self,String>{
        let good=|v:f64|v.is_finite()&&(0.0..=100.).contains(&v);
        let ks=&prop.keys;
        if !good(prop.base)||ks.len()>MAX_KEYS||!prop.expr.is_empty()||
            ks.iter().any(|k|!good(k.v)||!k.t.is_finite()||k.t.abs()>MAX_COORD||k.bez.is_some()||k.out.is_some()||k.inn.is_some()||primitive(k.ease,0.5).is_none())||
            ks.windows(2).any(|w|w[1].t-w[0].t<=1e-9){
            return Err("analytic_v2 needs finite ordered keys, rates 0..100 and one of linear, hold, in, out, in_out, out_quart, in_out_quint, in_expo, out_expo; expressions, tangent handles, Bezier/overshooting ease are unsupported".into())
        }
        crate::guard::reserve((ks.len()+1).saturating_mul(size_of::<f64>()));
        let mut prefix=Vec::with_capacity(ks.len());let mut sum=0.;let mut comp=0.;
        if !ks.is_empty(){prefix.push(0.);}
        for (i,w) in ks.windows(2).enumerate(){
            if i%4096==0{crate::guard::check()}
            let y=segment_area(&w[0],&w[1],w[0].t,w[1].t)-comp;
            let next=sum+y;comp=(next-sum)-y;sum=next;prefix.push(sum);
        }
        if !sum.is_finite(){return Err("analytic_v2 source integral overflow".into())}
        let max_rate=if ks.is_empty(){prop.base}else{ks.iter().map(|k|k.v).fold(0.,f64::max)};
        let encoded=serde_json::to_vec(&prop).map_err(|e|e.to_string())?;
        let digest=crate::deps::sha256_hex(&encoded);
        Ok(Self{prop,prefix,max_rate,digest})
    }
    // Indices are the next key AFTER the query; 0 and k.len() are constant tails.
    fn integral_between(&self,a:f64,b:f64)->f64{
        if a==b{return 0.}
        if b<a{return -self.integral_between(b,a)}
        let ks=&self.prop.keys;
        if ks.is_empty(){return self.prop.base*(b-a)}
        let i=ks.partition_point(|k|k.t<=a);
        let j=ks.partition_point(|k|k.t<=b);
        if i==j {
            if i==0{return ks[0].v*(b-a)}
            if i==ks.len(){return ks[i-1].v*(b-a)}
            return segment_area(&ks[i-1],&ks[i],a,b)
        }
        let left=if i==0{ks[0].v*(ks[0].t-a)}else{segment_area(&ks[i-1],&ks[i],a,ks[i].t)};
        let middle=(self.prefix[j-1]-self.prefix[i]).max(0.);
        let right=if j==ks.len(){ks[j-1].v*(b-ks[j-1].t)}else{segment_area(&ks[j-1],&ks[j],ks[j-1].t,b)};
        left+middle+right
    }
}
impl AnalyticSpeedCurve{
    pub fn new(prop:Prop)->Result<Self,String>{
        Ok(Self{data:Arc::new(Data::new(prop)?),offset:0.,scale:1.})
    }
    /// Shift clip-local clock without discarding preceding keys or rebuilding prefix.
    pub fn shifted(&self,d:f64)->Self{let mut n=self.clone();n.offset+=d;n}
    /// Stretch attribute times, including an earlier split offset.
    pub fn scaled_times(&self,k:f64)->Self{let mut n=self.clone();n.offset*=k;n.scale*=k;n}
    pub fn validate(&self)->Result<(),String>{
        if !self.scale.is_finite()||self.scale<=0.||!self.offset.is_finite()||self.offset.abs()>MAX_COORD||
          !(self.offset/self.scale).is_finite()||(self.offset/self.scale).abs()>MAX_COORD{return Err("invalid analytic_v2 clock offset or scale".into())}
        Ok(())
    }
    pub fn source_time(&self,t:f64)->f64{
        if t==0.{return 0.}
        let a=self.offset/self.scale;let b=(self.offset+t)/self.scale;
        if !(a.is_finite()&&b.is_finite()&&t.is_finite()&&self.scale>0.){return f64::NAN}
        self.scale*self.data.integral_between(a,b)
    }
    pub fn rate_at(&self,t:f64)->f64{self.data.prop.at((self.offset+t)/self.scale).max(0.)}
    pub fn max_rate(&self)->f64{self.data.max_rate}
    /// Immutable curve content plus transformed times, O(1) to create.
    pub fn signature(&self)->String{format!("{}|{:016x}|{:016x}",self.data.digest,self.offset.to_bits(),self.scale.to_bits())}
}
impl Serialize for AnalyticSpeedCurve{
    fn serialize<S:Serializer>(&self,s:S)->Result<S::Ok,S::Error>{
        #[derive(Serialize)]struct Wire<'a>{version:Version,curve:&'a Prop,offset:f64,scale:f64}
        Wire{version:Version::AnalyticV2,curve:&self.data.prop,offset:self.offset,scale:self.scale}.serialize(s)
    }
}
impl<'de> Deserialize<'de> for AnalyticSpeedCurve{
    fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error>{
        #[derive(Deserialize)]struct Wire{version:Version,curve:Prop,offset:f64,scale:f64}
        let w=Wire::deserialize(d)?;let Version::AnalyticV2=w.version;
        let mut c=Self::new(w.curve).map_err(serde::de::Error::custom)?;
        c.offset=w.offset;c.scale=w.scale;c.validate().map_err(serde::de::Error::custom)?;Ok(c)
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn near(a:f64,b:f64){assert!((a-b).abs()<1e-11,"{a} vs {b}")}
    fn hold()->AnalyticSpeedCurve{
        let mut p=Prop::new(0.2);p.set_key(0.,0.2,Ease::Hold);p.set_key(0.317,3.4,Ease::Hold);p.set_key(0.801,0.08,Ease::Hold);p.set_key(1.747,0.9,Ease::Hold);p.set_key(2.56,4.,Ease::Linear);AnalyticSpeedCurve::new(p).unwrap()
    }
    #[test]fn exact_positive_integral_and_no_backward_steps(){
        let c=hold();let want=0.317*0.2+(0.801-0.317)*3.4+(1.747-0.801)*0.08+(2.56-1.747)*0.9+(3.-2.56)*4.;
        near(c.source_time(3.),want);
        let mut last=0.;for i in 0..=144000{let q=c.source_time(i as f64/48000.);assert!(q>=last);last=q}
    }
    #[test]fn immutable_split_and_scale_roundtrip(){
        let c=hold();for d in [-0.2,0.1,0.317,0.5,1.747,2.99]{
            let r=c.shifted(d);for j in 0..=100{let t=j as f64/50.;near(c.source_time(d)+r.source_time(t),c.source_time(d+t));near(r.scaled_times(2.).source_time(t*2.),r.source_time(t)*2.)}
            let round:AnalyticSpeedCurve=serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();near(round.source_time(0.73),r.source_time(0.73));
        }
    }
    #[test]fn unsupported_curve_rejects(){
        let mut p=Prop::new(1.);p.set_key(0.,1.,Ease::OutBack);p.set_key(1.,0.2,Ease::Linear);assert!(AnalyticSpeedCurve::new(p).is_err());
    }
}
