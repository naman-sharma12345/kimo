//! Exact streamed plan-state fingerprint shared by transactional editorial tools.
use crate::model::Project;
use serde::Serialize;
use std::io::{self, Write};
const MAX_DIGEST_BYTES: usize = 256 << 20;
struct DigestWriter {
    hash: crate::deps::Sha256,
    n: usize,
}
impl Write for DigestWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let before = self.n;
        self.n = self
            .n
            .checked_add(b.len())
            .ok_or_else(|| io::Error::other("editorial plan digest input overflow"))?;
        if self.n > MAX_DIGEST_BYTES {
            return Err(io::Error::other(
                "editorial plan state exceeds 256 MiB digest budget",
            ));
        }
        if self.n / (1 << 20) != before / (1 << 20) {
            crate::guard::check()
        }
        self.hash.update(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(crate) fn digest<T: Serialize>(
    p: &Project,
    request: &T,
    domain: &[u8],
) -> Result<String, String> {
    let mut w = DigestWriter {
        hash: crate::deps::Sha256::new(),
        n: 0,
    };
    w.write_all(domain).map_err(|e| e.to_string())?;
    w.write_all(b"\0").map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut w, request).map_err(|e| e.to_string())?;
    w.write_all(b"\0").map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut w, p).map_err(|e| e.to_string())?;
    w.write_all(&p.next_id.to_le_bytes())
        .map_err(|e| e.to_string())?;
    if let Some(dir) = &p.base_dir {
        w.write_all(dir.to_string_lossy().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(w.hash.finish_hex())
}
