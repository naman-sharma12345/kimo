//! A fixture must reserve its own directory, not infer ownership from a
//! timestamp. Parallel Windows tests may see the same coarse clock tick.
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
pub fn reserve(prefix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let p = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&p) {
            Ok(()) => return p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot reserve owned media test directory: {e}"),
        }
    }
}
