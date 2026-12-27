use super::kit::*;
use crate::camera_projection::NativePinholeGate;

fn optical_gate_schema()->Value{
    json!({"type":"object","additionalProperties":false,
        "description":"Optional caller-reviewed Plan8 optical gate, in edge-origin raster coordinates; raw projection only, not a source or solve verification.",
        "required":["width","height","focal_px","cx_px","cy_px","coordinate_convention","k1","k2","p1","p2"],
        "properties":{
            "width":{"type":"integer","minimum":1,"maximum":4096},
            "height":{"type":"integer","minimum":1,"maximum":4096},
            "focal_px":{"type":"number","minimum":1,"maximum":1000000},
            "cx_px":{"type":"number","minimum":0,"description":"principal point from left raster edge, <= width"},
            "cy_px":{"type":"number","minimum":0,"description":"principal point from top raster edge, <= height"},
            "coordinate_convention":{"type":"string","enum":["origin_zero_edges_centers_half"]},
            "k1":{"type":"number","const":0},"k2":{"type":"number","const":0},
            "p1":{"type":"number","const":0},"p2":{"type":"number","const":0}
        }})
}
pub fn commands()->Vec<Command>{vec![
 Command{name:"camera_project_points",mutates:false,description:"Explicit-pose physical pinhole projection. Focal length and sensor height change projection only, never eye. Optional optical_gate matches the native Plan8 zero-distortion off-axis pinhole: exact focal and principal point, matching raster, sensor_height=1, focal_length=focal_px/height, positive-zero distortion. Returns edge-origin pixel coordinates, camera-axis Z, actual vertical angular coverage and the caller gate. Without optical_gate the legacy centered response is unchanged. Raw math only: no source binding, camera solve, lens remapping or project mutation.",schema:obj(vec![("camera",json!({"type":"object"})),("points",json!({"type":"array","maxItems":65536})),("width",json!({"type":"integer","minimum":1})),("height",json!({"type":"integer","minimum":1})),("optical_gate",optical_gate_schema())],&["camera","points","width","height"]),run:|_,a|{
  let camera:crate::camera_projection::Camera=serde_json::from_value(a.get("camera").ok_or("camera required")?.clone()).map_err(|e|e.to_string())?;
  let points:Vec<[f64;3]>=serde_json::from_value(a.get("points").ok_or("points required")?.clone()).map_err(|e|e.to_string())?;
  if points.len()>65536||points.len() as u64>crate::resource_limits::current().max_samples{return Err("camera sample limit exceeded".into());}
  let dim=|k:&str|->Result<u32,String>{a.get(k).and_then(Value::as_u64).and_then(|v|u32::try_from(v).ok()).filter(|v|*v>0).ok_or_else(||format!("{k} positive u32 required"))};let(w,h)=(dim("width")?,dim("height")?);
  if let Some(value)=a.get("optical_gate"){
   let gate:NativePinholeGate=serde_json::from_value(value.clone()).map_err(|e|format!("invalid optical_gate: {e}"))?;
   // Match the actual native ray constructor's gate, camera alias and
   // bounded-eye checks even when the requested point list is empty.
   crate::threed::scene_beauty::composite::validate_offaxis_camera(&camera,w as usize,h as usize,&gate)?;
   let result=points.into_iter().map(|p|gate.project(&camera,p,w,h)).collect::<Result<Vec<_>,_>>()?;
   return Ok(json!({"projected":result,"vertical_fov_degrees":gate.vertical_coverage_degrees(),"eye":camera.eye,
      "optical_gate":gate,"scope":"explicit_optical_gate_math_only"}));
  }
  let result=points.into_iter().map(|p|camera.project(p,w,h)).collect::<Result<Vec<_>,_>>()?;Ok(json!({"projected":result,"vertical_fov_degrees":camera.vertical_fov()?,"eye":camera.eye}))}},
 Command{name:"camera_clip_triangle",mutates:false,description:"Clip one camera-space triangle against a positive near plane, interpolating explicit affine attribute channels. Returns zero, one or two triangles; raw math only, legacy renderer unchanged.",schema:obj(vec![("triangle",json!({"type":"array","minItems":3,"maxItems":3})),("near",n("positive camera-space near plane"))],&["triangle","near"]),run:|_,a|{let tri:[crate::camera_projection::Vertex;3]=serde_json::from_value(a.get("triangle").ok_or("triangle required")?.clone()).map_err(|e|e.to_string())?;Ok(json!({"triangles":crate::camera_projection::clip(tri,num_arg(a,"near")?)?}))}}
]}
