//! Resolve artist-facing component names and exact integers in an embedded
//! standard manifest. Header-only: no assertion of sample presence/coverage.
use super::id_words::Domain;
use super::manifest_wire;
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    id_channel: String,
    id_high_channel: Option<String>,
    #[serde(default)]
    match_components: BTreeMap<String, String>,
    ids: Option<Vec<String>>,
    after_id: Option<String>,
    limit: Option<usize>,
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inspect(a).map_err(|e| format!("deep ID manifest: {e}"))
}
fn inspect(a: &Value) -> Res<Value> {
    let q: Query = serde_json::from_value(a.clone())?;
    let high = q.id_high_channel.as_deref();
    let domain = if high.is_some() {
        Domain::Uint64Pair
    } else {
        Domain::Uint32
    };
    domain.validate_route(&q.id_channel, high)?;
    if high.is_some_and(|h| q.id_channel.as_str() >= h) {
        return err("standard id2 group requires low then high channel in lexicographic order");
    }
    let limit = q.limit.unwrap_or(64);
    if !(1..=128).contains(&limit)
        || q.match_components.len() > 16
        || q.match_components
            .iter()
            .any(|(k, v)| k.is_empty() || k.len() > 255 || v.len() > 4096 || v.contains('\0'))
    {
        return err("invalid manifest page size or component predicate");
    }
    let ids = q
        .ids
        .as_ref()
        .map(|ids| -> Res<BTreeSet<u64>> {
            if !(1..=1024).contains(&ids.len()) {
                return err("manifest ID filter needs 1..1024 exact labels");
            }
            let s: BTreeSet<_> = ids.iter().map(|id| domain.parse(id)).collect::<Res<_>>()?;
            if s.len() != ids.len() {
                return err("duplicate exact ID in manifest filter");
            }
            Ok(s)
        })
        .transpose()?;
    let after = q.after_id.as_deref().map(|s| domain.parse(s)).transpose()?;
    // Admit a conservative upper bound before opening/reading the header.
    // Includes bounded EXR headers, plain/dictionary, group tables and JSON.
    crate::resource_limits::reserve(40 << 20)?;
    if !q.source_path.metadata()?.is_file() {
        return err("manifest source must be a regular file");
    }
    let f = File::open(&q.source_path)?;
    let stamp = f.metadata()?;
    if !stamp.is_file() {
        return err("manifest source must be a regular file");
    }
    let mut input = BufReader::new(f);
    let (multi, parts) = parse_parts(&mut input, crate::resource_limits::current().max_pixels)?;
    let index = q.source_part_index.unwrap_or(0);
    if multi && q.source_part_index.is_none() {
        return err("multipart manifest requires explicit source_part_index");
    }
    let part = parts.get(index).ok_or("manifest part index out of range")?;
    if !part.deep {
        return err("manifest selection requires a deep EXR part");
    }
    domain.bind(&part.chans, &q.id_channel, high)?;
    let (ty, raw) = part
        .attrs
        .get(b"idManifest".as_slice())
        .ok_or("no embedded standard idManifest attribute")?;
    if ty != b"idmanifest" {
        return err("wrong type for standard idManifest attribute");
    }
    let manifest = manifest_wire::decode(raw)?;
    let mut groups = manifest.groups.iter().filter(|g| {
        g.channels
            .iter()
            .any(|c| c == &q.id_channel || Some(c.as_str()) == high)
    });
    let group = groups
        .next()
        .ok_or("no manifest group owns the requested ID channels")?;
    if groups.next().is_some() {
        return err("multiple manifest groups claim an ID channel");
    }
    let names: Vec<&str> = Some(q.id_channel.as_str())
        .into_iter()
        .chain(high)
        .collect();
    if group
        .channels
        .iter()
        .map(String::as_str)
        .ne(names.iter().copied())
        || group.encoding != if high.is_some() { "id2" } else { "id" }
    {
        return err("manifest group encoding or native channel set does not match requested route");
    }
    if high.is_none()
        && group
            .entries
            .last()
            .is_some_and(|(id, _)| *id > u64::from(u32::MAX))
    {
        return err("manifest has a 64-bit ID in a single UINT group");
    }
    // Pre-match each dictionary word once per predicate, not per row. Long
    // repeated names must not multiply the text-comparison budget.
    let filters: Vec<_> = q
        .match_components
        .iter()
        .map(|(k, v)| {
            group
                .components
                .iter()
                .position(|c| c == k)
                .map(|i| {
                    (
                        i,
                        manifest
                            .strings
                            .iter()
                            .map(|word| word == v)
                            .collect::<Vec<_>>(),
                    )
                })
                .ok_or("unknown manifest component in query")
        })
        .collect::<Result<_, _>>()?;
    let mut rows = Vec::new();
    let mut hits = 0usize;
    let mut more = false;
    let mut last = None;
    let mut output_bytes = 0usize;
    for (id, fields) in &group.entries {
        if ids.as_ref().is_some_and(|s| !s.contains(id))
            || filters.iter().any(|(i, accepted)| !accepted[fields[*i]])
        {
            continue;
        }
        hits += 1;
        if after.is_some_and(|lo| *id <= lo) {
            continue;
        }
        if rows.len() == limit {
            more = true;
            continue;
        }
        let mut components = BTreeMap::new();
        for (name, &s) in group.components.iter().zip(fields) {
            let val = &manifest.strings[s];
            // Keep the expanded JSON page bounded even if every entry refers
            // to the same long dictionary string.
            output_bytes += name.len() + val.len() + 64;
            if output_bytes > 1 << 20 {
                return err("manifest page exceeds text limit; reduce limit");
            }
            components.insert(name, val);
        }
        last = Some(domain.format(*id));
        rows.push(json!({"id":last,"components":components}));
    }
    let end = input.get_ref().metadata()?;
    if stamp.len() != end.len() || stamp.modified().ok() != end.modified().ok() {
        return err("manifest source changed while reading");
    }
    Ok(
        json!({"source_part_index":index,"source_part_name":part.name,"id_channel":q.id_channel,"id_high_channel":high,"id_domain":domain.label(),"encoding_scheme":group.encoding,"hash_scheme":group.hash,"lifetime":group.lifetime,"id_delta_storage":group.delta_storage,"component_names":group.components,"group_entry_count":group.entries.len(),"matched_count":hits,"entries":rows,"next_after_id":if more{last}else{None},"pixel_data_examined":false}),
    )
}
