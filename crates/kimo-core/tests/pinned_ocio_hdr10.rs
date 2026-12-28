//! New read-only explicit static metadata export; no project reader feature.
use kimo_core::commands::{dispatch,Session};
use serde_json::json;
#[test]
fn explicit_hdr10_refuses_without_pinned_pq_and_does_not_mutate(){
    let mut s=Session::new();let before=serde_json::to_value(&s.project).unwrap();
    let p=std::env::temp_dir().join(format!("kimo-pin-hdr10-refuse-{}.mp4",std::process::id()));
    assert!(!p.exists());
    let err=dispatch(&mut s,"export_pinned_ocio_pq_hdr10",&json!({"path":p,"metadata":{"red":[0.68,0.32],"green":[0.265,0.69],"blue":[0.15,0.06],"white":[0.3127,0.329],"min_nits":0.005,"max_nits":1000,"max_cll":1000,"max_fall":400}})).unwrap_err();
    #[cfg(feature="native-ocio")]assert!(err.contains("pinned PQ"));
    #[cfg(not(feature="native-ocio"))]assert!(err.contains("native-ocio"));
    assert!(!p.exists());assert_eq!(serde_json::to_value(&s.project).unwrap(),before);
}
