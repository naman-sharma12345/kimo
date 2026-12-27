//! Reader for the v0 wire representation of the standard OpenEXR idManifest
//! attribute. No image decoding, name hashing, SDK requirement or fallback.
//! Format reference: ASWF OpenEXR 3.5.5, ImfIDManifest.cpp, IDManifest::serialize.
use super::*;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use std::ops::Range;

const MAX_PLAIN: usize = 4 << 20;
const MAX_STRINGS: usize = 16_384;
const MAX_STRING: usize = 4096;
const MAX_TEXT: usize = 2 << 20;
const MAX_ROWS: usize = 65_536;
const MAX_FIELDS: usize = 131_072;
pub(super) struct Group {
    pub channels: Vec<String>,
    pub components: Vec<String>,
    pub lifetime: &'static str,
    pub delta_storage: &'static str,
    pub hash: String,
    pub encoding: String,
    pub entries: Vec<(u64, Vec<usize>)>,
}
pub(super) struct Manifest {
    pub strings: Vec<String>,
    pub groups: Vec<Group>,
    // Original wire locations allow exact pruning without reserializing the
    // dictionary or the retained groups (including their delta encoding).
    group_count_at: usize,
    group_spans: Vec<Range<usize>>,
}

struct Wire<'a>(&'a [u8]);
impl<'a> Wire<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or("truncated ID manifest")?;
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn count(&mut self, limit: usize) -> Res<usize> {
        let n = usize::try_from(self.word()?)?;
        if n > limit {
            return err("ID manifest count exceeds bounded profile");
        }
        Ok(n)
    }
    fn var(&mut self) -> Res<u64> {
        let mut n = 0;
        for i in 0..10 {
            let b = self.byte()?;
            if i == 9 && b > 1 {
                return err("ID manifest integer exceeds 64 bits");
            }
            n |= u64::from(b & 127) << (7 * i);
            if b < 128 {
                if i > 0 && b == 0 {
                    return err("noncanonical ID manifest integer");
                }
                return Ok(n);
            }
        }
        err("unterminated ID manifest integer")
    }
    fn blobs(&mut self, count_limit: usize, length_limit: usize) -> Res<Vec<&'a [u8]>> {
        let n = self.count(count_limit)?;
        if n > self.0.len() {
            return err("truncated manifest string-length table");
        }
        let mut lengths = Vec::with_capacity(n);
        for _ in 0..n {
            let len = usize::try_from(self.var()?)?;
            if len > length_limit {
                return err("manifest string exceeds supported length");
            }
            lengths.push(len);
        }
        lengths.into_iter().map(|n| self.take(n)).collect()
    }
    fn names(&mut self, max: usize) -> Res<Vec<String>> {
        let mut seen = BTreeSet::new();
        self.blobs(max, 255)?
            .into_iter()
            .map(|b| {
                let n = text(b)?;
                if n.is_empty() || !seen.insert(n) {
                    return err("empty or duplicate manifest name");
                }
                Ok(n.to_owned())
            })
            .collect()
    }
    fn scheme(&mut self) -> Res<String> {
        let n = self.count(255)?;
        Ok(text(self.take(n)?)?.to_owned())
    }
}
fn text(b: &[u8]) -> Res<&str> {
    let s = std::str::from_utf8(b)?;
    if b.contains(&0) {
        return err("NUL in manifest text");
    }
    Ok(s)
}
pub(super) fn decode(encoded: &[u8]) -> Res<Manifest> {
    let plain = inflate(encoded)?;
    parse(&plain)
}
pub(super) fn decode_with_plain(encoded: &[u8]) -> Res<(Vec<u8>, Manifest)> {
    let plain = inflate(encoded)?;
    let manifest = parse(&plain)?;
    Ok((plain, manifest))
}
fn inflate(encoded: &[u8]) -> Res<Vec<u8>> {
    let (prefix, z) = encoded
        .split_at_checked(8)
        .ok_or("missing ID manifest decoded length")?;
    let n = usize::try_from(u64::from_le_bytes(prefix.try_into()?))?;
    if !(16..=MAX_PLAIN).contains(&n) || z.is_empty() {
        return err("ID manifest decoded length outside supported bounds");
    }
    // One extra byte permits detecting an understated decoded length, without
    // ever allocating based on compressed payload contents.
    let mut plain = vec![0; n + 1];
    let mut d = Decompress::new(true);
    if d.decompress(z, &mut plain, FlushDecompress::Finish)? != Status::StreamEnd
        || d.total_out() != n as u64
        || d.total_in() != z.len() as u64
    {
        return err("ID manifest must contain one exact zlib stream matching its declared length");
    }
    plain.truncate(n);
    Ok(plain)
}
fn parse(plain: &[u8]) -> Res<Manifest> {
    let mut w = Wire(plain);
    if w.word()? != 0 {
        return err("unsupported ID manifest version");
    }
    let mut strings: Vec<String> = Vec::new();
    let mut text_bytes = 0usize;
    for b in w.blobs(MAX_STRINGS, MAX_STRING + 2)? {
        let (prefix, suffix) = if let Some(prev) = strings.last() {
            let prev = prev.as_bytes();
            let (n, rest) = if prev.len() > 255 {
                let (p, rest) = b
                    .split_at_checked(2)
                    .ok_or("missing wide manifest prefix")?;
                (usize::from(u16::from_be_bytes(p.try_into()?)), rest)
            } else {
                let (&n, rest) = b.split_first().ok_or("missing manifest prefix")?;
                (usize::from(n), rest)
            };
            (
                prev.get(..n)
                    .ok_or("manifest prefix longer than preceding name")?,
                rest,
            )
        } else {
            (&[][..], b)
        };
        // A bytewise common prefix may end in the middle of UTF-8. Only the
        // *reconstructed* string is decoded to text.
        let n = prefix.len() + suffix.len();
        text_bytes = text_bytes
            .checked_add(n)
            .ok_or("manifest expanded text overflow")?;
        if n > MAX_STRING || text_bytes > MAX_TEXT {
            return err("expanded manifest text exceeds bounded profile");
        }
        let mut value = Vec::with_capacity(n);
        value.extend_from_slice(prefix);
        value.extend_from_slice(suffix);
        if value.contains(&0) {
            return err("NUL in manifest dictionary");
        }
        strings.push(String::from_utf8(value)?);
    }
    let n = strings.len();
    let mut seen = vec![false; n];
    let mut perm = Vec::with_capacity(n);
    let mut work = 1_048_576usize;
    for _ in 0..w.count(MAX_STRINGS)? {
        let first = w.count(n)?;
        let last = w.count(n)?;
        if first > last || last >= n {
            return err("invalid manifest dictionary permutation interval");
        }
        work = work
            .checked_sub(last - first + 1)
            .ok_or("manifest mapping work exceeds bounded profile")?;
        for (offset, b) in seen[first..=last].iter_mut().enumerate() {
            if !*b {
                *b = true;
                perm.push(first + offset);
            }
        }
    }
    if perm.len() != n {
        return err("incomplete manifest dictionary permutation");
    }
    let group_count_at = plain.len() - w.0.len();
    let mut groups = Vec::new();
    let mut group_spans = Vec::new();
    let mut remaining_rows = MAX_ROWS;
    let mut remaining_fields = MAX_FIELDS;
    for _ in 0..w.count(64)? {
        let start = plain.len() - w.0.len();
        let channels = w.names(64)?;
        let components = w.names(16)?;
        if channels.is_empty() || components.is_empty() || !channels.windows(2).all(|p| p[0] < p[1])
        {
            return err("manifest requires sorted distinct channels and at least one component");
        }
        let lifetime = match w.byte()? {
            0 => "frame",
            1 => "shot",
            2 => "stable",
            _ => return err("unknown manifest ID lifetime"),
        };
        let hash = w.scheme()?;
        let encoding = w.scheme()?;
        let storage = w.byte()?;
        if storage > 2 {
            return err("unsupported manifest ID delta representation");
        }
        let count = w.count(remaining_rows)?;
        remaining_rows -= count;
        remaining_fields = remaining_fields
            .checked_sub(count * components.len())
            .ok_or("too many manifest text references")?;
        if count > w.0.len() / (1 + components.len()) {
            return err("truncated manifest entry table");
        }
        let mut entries = Vec::with_capacity(count);
        let mut id = 0u64;
        for j in 0..count {
            if j % 4096 == 0 {
                crate::guard::check();
            }
            let delta = match storage {
                0 => u64::from_le_bytes(w.take(8)?.try_into()?),
                1 => u64::from(w.word()?),
                _ => w.var()?,
            };
            if j > 0 && delta == 0 {
                return err("duplicate ID in manifest group");
            }
            id = id.checked_add(delta).ok_or("manifest ID delta overflow")?;
            let mut fields = Vec::with_capacity(components.len());
            for _ in &components {
                let i = usize::try_from(w.var()?)?;
                fields.push(
                    *perm
                        .get(i)
                        .ok_or("manifest text reference outside dictionary")?,
                );
            }
            entries.push((id, fields));
        }
        group_spans.push(start..plain.len() - w.0.len());
        groups.push(Group {
            channels,
            components,
            lifetime,
            delta_storage: ["fixed64", "fixed32", "variable"][usize::from(storage)],
            hash,
            encoding,
            entries,
        });
    }
    if !w.0.is_empty() {
        return err("trailing manifest bytes");
    }
    Ok(Manifest {
        strings,
        groups,
        group_count_at,
        group_spans,
    })
}

/// Prune whole group records only. The original dictionary/permutation remains
/// intact and retained groups keep exactly their original wire representation.
/// The result deliberately does NOT sanitize names referenced by omitted groups.
pub(super) fn prune_groups(plain: &[u8], manifest: &Manifest, retained: &[usize]) -> Res<Vec<u8>> {
    if retained.is_empty() || !retained.windows(2).all(|p| p[0] < p[1]) {
        return err("manifest pruning requires nonempty ordered distinct groups");
    }
    let mut next = Vec::with_capacity(plain.len());
    next.extend_from_slice(
        plain
            .get(..manifest.group_count_at)
            .ok_or("invalid manifest count location")?,
    );
    next.extend_from_slice(&u32::try_from(retained.len())?.to_le_bytes());
    for &i in retained {
        crate::guard::check();
        let span = manifest
            .group_spans
            .get(i)
            .ok_or("invalid retained manifest group")?;
        next.extend_from_slice(
            plain
                .get(span.clone())
                .ok_or("invalid manifest group span")?,
        );
    }
    if next.len() > MAX_PLAIN {
        return err("pruned manifest exceeds decoded limit");
    }
    // Size-bound zlib output: the surrounding EXR header is at most 1 MiB.
    // No unbounded Vec extension on compression; refuse rather than write an
    // attribute this engine (or any following extraction) cannot reopen.
    let mut encoded = vec![0; HEADER_MAX];
    encoded[..8].copy_from_slice(&(next.len() as u64).to_le_bytes());
    let mut c = Compress::new(Compression::default(), true);
    if c.compress(&next, &mut encoded[8..], FlushCompress::Finish)? != Status::StreamEnd
        || c.total_in() != next.len() as u64
        || c.total_out() > (HEADER_MAX - 8) as u64
    {
        return err("pruned ID manifest exceeds EXR header capacity");
    }
    encoded.truncate(8 + c.total_out() as usize);
    crate::guard::check();
    Ok(encoded)
}
