//! Explicit caller-reviewed zero-distortion off-axis optical gate. The exact
//! native turnover manifest/MOV is verified by the existing producer, not a
//! timeline tracking cache. This packet asserts source-coupled calibrated
//! coordinates and authored poses; it never claims an engine camera solve.
use super::*;
use crate::camera_projection::NativePinholeGate;

pub(super) const SCHEMA:&str="kimo.native-shot-composite-plan.8";
pub(super) const REGISTRATION:&str="reviewed_zero_distortion_offaxis_pinhole_v1";
const PACKET_SCHEMA:&str="kimo.reviewed-native-pinhole.1";

// The legacy OriginalPlate clock parser's behavior remains unchanged; the
// new reviewed packet uses its own strictly typed exact rational witness.
#[derive(Clone,Copy,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct PacketClock {num:i64,den:i64}
impl PacketClock {
    fn matches(self,clock:Clock)->bool{self.num==clock.num&&self.den==clock.den}
}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewedPacket {
    schema:String,
    provenance:String,
    plate_manifest_sha256:String,
    plate_movie_sha256:String,
    source_original_sha256:String,
    plate_rate:PacketClock,
    source_time_base:PacketClock,
    gate:NativePinholeGate,
    rows:Vec<ReviewedRow>,
}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewedRow {
    plate_index:usize,
    plate_frame:i64,
    source_ordinal:usize,
    source_pts:i64,
    source_interval_end_pts:i64,
    source_decoded_sha256:String,
    camera:Camera,
}
pub(super) fn parse<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<ReviewedPacket>,D::Error>{
    ReviewedPacket::deserialize(d).map(Some)
}
impl ReviewedPacket {
    pub(super) fn camera_at(&self,i:usize)->Result<Camera,String>{
        self.rows.get(i).map(|r|r.camera).ok_or_else(||"reviewed native camera packet row missing".into())
    }
}
pub(super) struct Validated {
    pub(super) gate:NativePinholeGate,
    pub(super) sha256:String,
}
// Hash the stable typed serde field order with no duplicate potentially
// large JSON buffer; raw scene-plan bytes remain the authoritative reviewed
// content identity, not a signature or an authenticity/solve assertion.
struct HashWriter(Sha256);
impl std::io::Write for HashWriter {
    fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{self.0.update(bytes);Ok(bytes.len())}
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
impl ReviewedPacket {
    fn typed_sha256(&self)->Result<String,String>{
        let mut h=HashWriter(Sha256::new());
        serde_json::to_writer(&mut h,self).map_err(|e|e.to_string())?;
        Ok(h.0.finish_hex())
    }
}
pub(super) fn validate(q:&Plan,p:&OriginalPlate,plate_sha:&str,w:u32,h:u32)->Result<Option<Validated>,String>{
    if q.schema!=SCHEMA {
        if q.reviewed_camera_packet.is_some(){return Err("reviewed_camera_packet requires explicit plan.8; legacy native plans do not accept optical gates".into())}
        return Ok(None)
    }
    if q.options.pixel_grid!=1||q.texture_bundle.is_some()||q.environment_probe.is_some()||q.render_sampling.is_some()
        ||q.exposure.is_some()||q.plate_temporal_policy.is_some()||q.plate_holdout_policy.is_some()
        ||q.frames.iter().any(|r|r.samples.is_some()||r.holdout.is_some()){
        return Err("plan.8 requires sharp scalar pixel_grid=1 without temporal exposure, textures, environment or foreground holdout".into())
    }
    let packet=q.reviewed_camera_packet.as_ref().ok_or("plan.8 requires complete reviewed_camera_packet")?;
    if packet.schema!=PACKET_SCHEMA||packet.provenance!="caller_reviewed"
        ||packet.plate_manifest_sha256!=plate_sha
        ||packet.plate_movie_sha256!=p.output_sha256
        ||packet.source_original_sha256!=p.original_sha256
        ||!packet.plate_rate.matches(p.plate_rate)||!packet.source_time_base.matches(p.source_time_base){
        return Err("reviewed native camera packet schema, caller provenance, source identity or exact rational clock differs from reviewed plate".into())
    }
    if packet.rows.len()!=p.plate_frames.len()||packet.rows.len()!=q.frames.len(){
        return Err("reviewed native camera packet requires every ordered original picture and handle".into())
    }
    for ((r,source),frame) in packet.rows.iter().zip(&p.plate_frames).zip(&q.frames){
        crate::guard::check();
        if r.plate_index!=source.plate_index||r.plate_frame!=source.plate_frame
            ||r.source_ordinal!=source.source_ordinal||r.source_pts!=source.source_pts
            ||r.source_interval_end_pts!=source.source_interval_end_pts||r.source_decoded_sha256!=source.decoded_sha256
            ||!exposure::same_camera(r.camera,frame.camera){
            return Err("reviewed native camera packet ordinal, PTS interval, decoded picture or exact camera alias differs from plate/plan".into())
        }
        composite::validate_offaxis_camera(&r.camera,w as usize,h as usize,&packet.gate)?;
    }
    Ok(Some(Validated{gate:packet.gate,sha256:packet.typed_sha256()?}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streamed_reviewed_packet_sha_is_exact_typed_compact_json(){
        let c=json!({"eye":[-0.0,0.,0.],"pan":3.,"tilt":4.,"roll":-5.,"sensor_height":1.,"focal_length":0.75,"near":0.1});
        let p=json!({"schema":PACKET_SCHEMA,"provenance":"caller_reviewed","plate_manifest_sha256":"a".repeat(64),
            "plate_movie_sha256":"b".repeat(64),"source_original_sha256":"c".repeat(64),
            "plate_rate":{"num":24000,"den":1001},"source_time_base":{"num":1,"den":24000},
            "gate":{"width":32,"height":32,"focal_px":24.,"cx_px":10.125,"cy_px":18.625,
                    "coordinate_convention":"origin_zero_edges_centers_half","k1":0.,"k2":0.,"p1":0.,"p2":0.},
            "rows":[{"plate_index":0,"plate_frame":1000,"source_ordinal":2,"source_pts":2002,"source_interval_end_pts":3003,"source_decoded_sha256":"d".repeat(64),"camera":c}]});
        let packet:ReviewedPacket=serde_json::from_value(p).unwrap();
        assert_eq!(packet.typed_sha256().unwrap(),crate::deps::sha256_hex(&serde_json::to_vec(&packet).unwrap()));
        assert_eq!(packet.camera_at(0).unwrap().eye[0].to_bits(),(-0.0f64).to_bits());
        assert!(packet.camera_at(1).is_err());
    }
}
