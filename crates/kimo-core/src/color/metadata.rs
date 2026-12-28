//! Caller-declared static HDR mastering metadata. Never inferred from footage.
use serde::{Serialize,Deserialize};
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]pub struct Mastering {
    pub red:[f64;2],pub green:[f64;2],pub blue:[f64;2],pub white:[f64;2],
    pub min_nits:f64,pub max_nits:f64,pub max_cll:u16,pub max_fall:u16,
}
impl Mastering{
    pub fn validate(&self)->Result<(),String>{
        for xy in [self.red,self.green,self.blue,self.white]{if xy.iter().any(|v|!v.is_finite()||*v<0.||*v>1.)||xy[0]+xy[1]>1.00001||xy[1]<=0.{return Err("mastering xy must be finite physical chromaticities".into())}}
        let area=(self.green[0]-self.red[0])*(self.blue[1]-self.red[1])-(self.green[1]-self.red[1])*(self.blue[0]-self.red[0]);if area.abs()<1e-5{return Err("degenerate mastering primaries".into())}
        // A declared RGB display white must be producible with nonnegative primary weights.
        let bx=(self.white[0]-self.red[0])*(self.blue[1]-self.red[1])-(self.white[1]-self.red[1])*(self.blue[0]-self.red[0]);let by=(self.green[0]-self.red[0])*(self.white[1]-self.red[1])-(self.green[1]-self.red[1])*(self.white[0]-self.red[0]);let weights=[1.-bx/area-by/area,bx/area,by/area];if weights.iter().any(|v|*v< -1e-8){return Err("mastering white must lie within primary triangle".into())}
        if !self.min_nits.is_finite()||!self.max_nits.is_finite()||self.min_nits<0.||self.max_nits<=self.min_nits||self.max_nits>10000.||self.max_cll>10000||self.max_fall>self.max_cll{return Err("invalid mastering luminance / MaxCLL / MaxFALL".into())}if (self.max_nits*10000.).round()<=(self.min_nits*10000.).round(){return Err("mastering min/max collapse at0.0001nit metadata precision".into())}Ok(())
    }
    /// Explicit new declarations and the encoder validate the *signaled*
    /// integers. Keep validate() unchanged for historical project loading.
    pub(crate) fn validate_signal(&self)->Result<(),String>{SignaledMastering::for_declared_pq(self).map(|_|())}
    pub fn x265(&self)->Result<String,String>{Ok(SignaledMastering::for_declared_pq(self)?.x265())}
}

// Both explicitly declared PQ delivery routes serialize these exact integer
// chromaticities and luminances. Pinned export has additional target-peak
// and mandatory content-light constraints and verifies the staged SEI.
#[derive(Clone,Debug,PartialEq,Eq,Serialize)]
pub(crate) struct SignaledMastering {
    pub red:[u32;2],pub green:[u32;2],pub blue:[u32;2],pub white:[u32;2],
    pub min_luminance:u32,pub max_luminance:u32,pub max_cll:u16,pub max_fall:u16,
}

impl SignaledMastering {
    fn for_declared_pq(m:&Mastering)->Result<Self,String>{
        m.validate()?;
        let xy=|v:[f64;2]|v.map(|x|(x*50000.).round() as u32);
        let s=Self{red:xy(m.red),green:xy(m.green),blue:xy(m.blue),white:xy(m.white),
            min_luminance:(m.min_nits*10000.).round() as u32,max_luminance:(m.max_nits*10000.).round() as u32,
            max_cll:m.max_cll,max_fall:m.max_fall};
        for xy in [s.red,s.green,s.blue,s.white] {
            if xy[1]==0||xy[0]+xy[1]>50000{return Err("mastering xy outside physical triangle after SEI quantization".into())}
        }
        let cross=|a:[u32;2],b:[u32;2],c:[u32;2]|{
            let x=i64::from(b[0])-i64::from(a[0]);let y=i64::from(b[1])-i64::from(a[1]);
            let u=i64::from(c[0])-i64::from(a[0]);let v=i64::from(c[1])-i64::from(a[1]);x*v-y*u
        };
        let area=cross(s.red,s.green,s.blue);
        if area==0||[cross(s.red,s.green,s.white),cross(s.green,s.blue,s.white),cross(s.blue,s.red,s.white)].into_iter().any(|v|v!=0&&v.signum()!=area.signum()){
            return Err("mastering primary triangle or white invalid after SEI quantization".into())
        }
        // Exact inclusive integer predicates accept either primary winding
        // and representable white points on an edge. Never nudge coordinates,
        // expand the primary triangle, or silently alter caller metadata.
        Ok(s)
    }
    fn x265(&self)->String{
        let xy=|v:[u32;2]|format!("{},{}",v[0],v[1]);
        format!("hdr10=1:master-display=G({})B({})R({})WP({})L({},{}):max-cll={},{}",xy(self.green),xy(self.blue),xy(self.red),xy(self.white),self.max_luminance,self.min_luminance,self.max_cll,self.max_fall)
    }
}
#[cfg(any(feature="native-ocio",test))]
impl SignaledMastering {
    pub(crate) fn for_pinned_pq(m:&Mastering,peak:f64)->Result<Self,String>{
        let s=Self::for_declared_pq(m)?;
        if !peak.is_finite()||!(100. ..=10000.).contains(&peak)||s.max_luminance!=(peak*10000.).round() as u32{
            return Err("mastering maximum must equal the pinned PQ target peak at 0.0001nit SEI precision".into())
        }
        // This explicit profile does not infer unknown content measurements.
        // Require caller-supplied nonzero fields; no comparison to pixels or
        // conflation of the content values with the mastering display peak.
        if s.max_cll==0||s.max_fall==0{return Err("explicit pinned PQ HDR10 requires nonzero caller-declared MaxCLL and MaxFALL".into())}
        Ok(s)
    }
    fn matches_rational(raw:&serde_json::Value,n:u32,d:u32)->bool{
        raw.as_str().and_then(|s|s.split_once('/')).and_then(|(n,d)|Some((n.parse::<u64>().ok()?,d.parse::<u64>().ok()?)))
            .is_some_and(|(a,b)| b>0 && u128::from(a)*u128::from(d)==u128::from(n)*u128::from(b))
    }
    fn verify_side_data(&self,frame:&serde_json::Value,first:bool)->Result<Option<serde_json::Value>,String>{
        use serde_json::{json,Value};
        if !frame.is_object(){return Err("malformed HDR10 decoded frame metadata".into())}
        let rows=match frame.get("side_data_list"){
            None=>None,
            Some(v)=>Some(v.as_array().ok_or("malformed HDR10 decoded side_data_list")?),
        };
        if rows.into_iter().flatten().any(|r|!r.is_object()||r["side_data_type"].as_str().is_none_or(str::is_empty)){
            return Err("malformed HDR10 decoded side data entry".into())
        }
        let mastering=rows.into_iter().flatten().filter(|r|r["side_data_type"]=="Mastering display metadata").collect::<Vec<_>>();
        let light=rows.into_iter().flatten().filter(|r|r["side_data_type"]=="Content light level metadata").collect::<Vec<_>>();
        if mastering.len()>1||light.len()>1{return Err("ambiguous duplicate HDR10 SEI metadata in decoded frame".into())}
        if first&&(mastering.len()!=1||light.len()!=1){return Err("required HDR10 mastering or content light SEI missing from first decoded frame".into())}
        if let Some(m)=mastering.first(){
            for (key,xy) in [("red",self.red),("green",self.green),("blue",self.blue),("white_point",self.white)] {
                for (i,axis) in ["x","y"].into_iter().enumerate(){
                    let k=format!("{key}_{axis}");
                    if !Self::matches_rational(&m[&k],xy[i],50000){return Err(format!("HDR10 decoded mastering SEI {k} differs from declared quantized metadata"))}
                }
            }
            for (key,n) in [("min_luminance",self.min_luminance),("max_luminance",self.max_luminance)]{
                if !Self::matches_rational(&m[key],n,10000){return Err(format!("HDR10 decoded mastering SEI {key} differs from declared quantized metadata"))}
            }
        }
        if let Some(c)=light.first(){
            if c["max_content"].as_u64()!=Some(u64::from(self.max_cll))||c["max_average"].as_u64()!=Some(u64::from(self.max_fall)){
                return Err("HDR10 decoded content light SEI differs from declared MaxCLL/FALL".into())
            }
        }
        Ok(first.then(||json!({"mastering_display":mastering[0],"content_light":light[0]})))
    }
    fn verify_probe(&self,header:&serde_json::Value,frames:&serde_json::Value,width:u32,height:u32)->Result<serde_json::Value,String>{
        use serde_json::{json,Value};
        let streams=header["streams"].as_array().ok_or("HDR10 staged header has no streams")?;
        let videos=streams.iter().filter(|s|s["codec_type"]=="video").collect::<Vec<_>>();
        if videos.len()!=1{return Err("HDR10 staged output requires exactly one video stream".into())}
        let v=videos[0];
        for (k,want) in [("codec_name","hevc"),("pix_fmt","yuv420p10le"),("color_primaries","bt2020"),("color_transfer","smpte2084"),("color_space","bt2020nc"),("color_range","tv")]{
            if v[k]!=want{return Err(format!("HDR10 staged video {k} must be {want}"))}
        }
        if v["width"].as_u64()!=Some(u64::from(width))||v["height"].as_u64()!=Some(u64::from(height)){return Err("HDR10 staged video dimensions differ from project".into())}
        let frames=frames["frames"].as_array().filter(|v|!v.is_empty()).ok_or("HDR10 staged output first-packet interval produced no decoded video frame")?;
        let mut first=None;
        for (i,f) in frames.iter().enumerate(){
            if !f.is_object(){return Err("malformed HDR10 decoded frame metadata".into())}
            // Stream/container declarations alone do not establish decoded
            // HEVC picture signaling. Check the actual bounded frame tags.
            for (k,want) in [("pix_fmt","yuv420p10le"),("color_primaries","bt2020"),("color_transfer","smpte2084"),("color_space","bt2020nc"),("color_range","tv")]{
                if f[k]!=want{return Err(format!("HDR10 decoded frame {i} {k} must be {want}"))}
            }
            if f["width"].as_u64()!=Some(u64::from(width))||f["height"].as_u64()!=Some(u64::from(height)){
                return Err(format!("HDR10 decoded frame {i} dimensions differ from project"))
            }
            let evidence=self.verify_side_data(f,i==0)?;
            if i==0{first=evidence;}
        }
        let first=first.ok_or("HDR10 first decoded frame evidence missing")?;
        let f=&frames[0];
        Ok(json!({"first_decoded_frame":first,"decoded_frames_inspected":frames.len(),
            "first_decoded_frame_tags":{"width":f["width"],"height":f["height"],"pix_fmt":f["pix_fmt"],"color_primaries":f["color_primaries"],"color_transfer":f["color_transfer"],"color_space":f["color_space"],"color_range":f["color_range"]},
            "quantized_expected":{"xy_denominator":50000,"luminance_denominator":10000,"values":self},
            "video_stream":{"codec_name":v["codec_name"],"width":v["width"],"height":v["height"],"pix_fmt":v["pix_fmt"],"color_primaries":v["color_primaries"],"color_transfer":v["color_transfer"],"color_space":v["color_space"],"color_range":v["color_range"]},
            "verification_scope":"staged HEVC stream tags and first 32 packet interval decoded frame tags and SEI; no full-stream decode, measured light levels or display certification"}))
    }
    #[cfg(feature="native-ocio")]
    pub(crate) fn verify_staged(&self,path:&str,width:u32,height:u32)->Result<serde_json::Value,String>{
        use std::{path::Path,process::Command,time::Duration};
        // This is exclusively the private, newly written local MP4 stage.
        // Do not use generic format autodetection or external data refs.
        let before=crate::proxy::stamp(Path::new(path))?;
        let header=super::delivery::inspect_conform_video(path,"mp4")?;
        let bytes=super::process::capture(Command::new("ffprobe").args(["-v","error","-protocol_whitelist","file","-f","mov","-enable_drefs","0","-use_absolute_path","0","-threads","1","-select_streams","v:0","-read_intervals","%+#32","-show_frames","-show_entries","frame=side_data_list,width,height,pix_fmt,color_primaries,color_transfer,color_space,color_range","-of","json",path]),2*1024*1024,Duration::from_secs(30))?;
        let frames=serde_json::from_slice(&bytes).map_err(|e|format!("HDR10 staged frame metadata: {e}"))?;
        let verified=self.verify_probe(&header,&frames,width,height)?;
        if crate::proxy::stamp(Path::new(path))?!=before{return Err("HDR10 staged output changed during verification".into())}
        Ok(verified)
    }
}

#[cfg(test)]
mod pinned_pq_metadata_tests{
    use super::*;use serde_json::{json,Value};
    fn metadata()->Mastering{serde_json::from_value(json!({"red":[0.68,0.32],"green":[0.265,0.69],"blue":[0.15,0.06],"white":[0.3127,0.329],"min_nits":0.005,"max_nits":1000,"max_cll":1000,"max_fall":400})).unwrap()}
    fn probe()->(Value,Value){
        let header=json!({"streams":[{"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","color_primaries":"bt2020","color_transfer":"smpte2084","color_space":"bt2020nc","color_range":"tv","width":64,"height":48},{"codec_type":"audio","codec_name":"aac"}]});
        let frames=json!({"frames":[{"side_data_list":[
            {"side_data_type":"Mastering display metadata","red_x":"17/25","red_y":"16000/50000","green_x":"13250/50000","green_y":"34500/50000",
             "blue_x":"7500/50000","blue_y":"3000/50000","white_point_x":"15635/50000","white_point_y":"16450/50000",
             "min_luminance":"50/10000","max_luminance":"1000/1"},
            {"side_data_type":"Content light level metadata","max_content":1000,"max_average":400}]},{}]});
        let mut frames=frames;
        for f in frames["frames"].as_array_mut().unwrap(){
            f["width"]=json!(64);f["height"]=json!(48);f["pix_fmt"]=json!("yuv420p10le");
            f["color_primaries"]=json!("bt2020");f["color_transfer"]=json!("smpte2084");f["color_space"]=json!("bt2020nc");f["color_range"]=json!("tv");
        }
        (header,frames)
    }
    #[test]fn pinned_mastering_quantized_identity_and_physical_guards(){
        let m=metadata();let expected=SignaledMastering::for_pinned_pq(&m,1000.).unwrap();
        assert_eq!((expected.red,expected.white,expected.min_luminance,expected.max_luminance),([34000,16000],[15635,16450],50,10000000));
        assert!(SignaledMastering::for_pinned_pq(&m,999.).unwrap_err().contains("target peak"));
        let mut impossible=m.clone();impossible.red=[0.680011,0.319997];assert!(impossible.validate().is_ok());
        assert!(SignaledMastering::for_pinned_pq(&impossible,1000.).unwrap_err().contains("after SEI quantization"));
        let mut unknown=m.clone();unknown.max_fall=0;assert!(SignaledMastering::for_pinned_pq(&unknown,1000.).is_err());
        let mut impossible=m;impossible.max_fall=1001;assert!(SignaledMastering::for_pinned_pq(&impossible,1000.).is_err());
    }
    #[test]fn pinned_mastering_verifies_actual_tags_and_exact_rational_sei(){
        let expected=SignaledMastering::for_pinned_pq(&metadata(),1000.).unwrap();let (h,f)=probe();
        assert_eq!(expected.verify_probe(&h,&f,64,48).unwrap()["decoded_frames_inspected"],2);
        let mut wrong=h.clone();wrong["streams"][0]["color_transfer"]=json!("arib-std-b67");
        assert!(expected.verify_probe(&wrong,&f,64,48).unwrap_err().contains("color_transfer"));
        let mut wrong=f.clone();wrong["frames"][0]["side_data_list"][0]["green_x"]=json!("13251/50000");
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("green_x"));
        let mut wrong=f.clone();wrong["frames"][0]["side_data_list"][0]["min_luminance"]=json!("50/0");
        assert!(expected.verify_probe(&h,&wrong,64,48).is_err());
        let mut wrong=f.clone();wrong["frames"][0]["side_data_list"][1]["max_content"]=json!(999);
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("MaxCLL/FALL"));
        let mut absent=f.clone();absent["frames"][0].as_object_mut().unwrap().remove("side_data_list");
        assert!(expected.verify_probe(&h,&absent,64,48).unwrap_err().contains("first decoded frame"));
        let mut wrong=f.clone();wrong["frames"][1]["color_range"]=json!("pc");
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("decoded frame 1 color_range"));
        let mut wrong=f.clone();wrong["frames"][0]["height"]=json!(49);
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("decoded frame 0 dimensions"));
        let mut wrong=f.clone();wrong["frames"][1]["pix_fmt"]=json!("yuv420p");
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("decoded frame 1 pix_fmt"));
        let mut wrong=f.clone();wrong["frames"][1]["side_data_list"]=json!({});
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("malformed"));
        let mut wrong=f.clone();wrong["frames"][1]["side_data_list"]=json!([{"max_content":1000}]);
        assert!(expected.verify_probe(&h,&wrong,64,48).unwrap_err().contains("malformed"));
        assert!(expected.verify_probe(&h,&json!({"frames":[]}),64,48).is_err());
        let mut duplicate=f.clone();let row=duplicate["frames"][0]["side_data_list"][0].clone();duplicate["frames"][0]["side_data_list"].as_array_mut().unwrap().push(row);assert!(expected.verify_probe(&h,&duplicate,64,48).is_err());
        let mut later=f.clone();later["frames"][1]=f["frames"][0].clone();later["frames"][1]["side_data_list"][1]["max_average"]=json!(1);assert!(expected.verify_probe(&h,&later,64,48).is_err());
    }
    #[test]fn pinned_mastering_invalid_staged_sei_preserves_prior_or_absent_output(){
        use std::sync::atomic::{AtomicU64,Ordering};static NEXT:AtomicU64=AtomicU64::new(0);
        let d=std::env::temp_dir().join(format!("kimo-hdr10-verify-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&d).unwrap();let expected=SignaledMastering::for_pinned_pq(&metadata(),1000.).unwrap();let(h,f)=probe();let mut wrong=f;wrong["frames"][0]["side_data_list"][1]["max_average"]=json!(399);
        for existing in [true,false]{
            let p=d.join(if existing{"existing.mp4"}else{"new.mp4"});if existing{std::fs::write(&p,b"completed prior").unwrap()}
            let r=crate::render::staged_output::publish_completed(p.to_str().unwrap(),|draft|{
                std::fs::write(draft,b"staged candidate").map_err(|e|e.to_string())?;
                expected.verify_probe(&h,&wrong,64,48)
            });
            assert!(r.unwrap_err().contains("MaxCLL/FALL"));if existing{assert_eq!(std::fs::read(p).unwrap(),b"completed prior")}else{assert!(!p.exists())}
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(),1);std::fs::remove_dir_all(d).unwrap();
    }
}
