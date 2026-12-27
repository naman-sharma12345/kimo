//! Lossless preservation of standard deep ID names for a structural copy.
//! Never infer names or prune by observed pixels. Cropping is not deletion of
//! the source manifest's object inventory, and dropping a group is not a
//! privacy scrub of its labels from the shared dictionary.
use super::{id_words::Domain, manifest_wire, *};

const NAME: &[u8] = b"idManifest";
const TYPE: &[u8] = b"idmanifest";
#[derive(Clone, Copy, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub(super) enum Policy {
    #[default]
    Drop,
    Preserve,
    Prune,
}
impl Policy {
    pub(super) fn reserve_bytes(self) -> u64 {
        if self == Self::Drop {
            0
        } else {
            40 << 20
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Drop => "drop",
            Self::Preserve => "preserve",
            Self::Prune => "prune",
        }
    }
}
pub(super) fn reject_opaque_keys(reader: &RawReader, keys: &[String]) -> Res<()> {
    if keys.iter().any(|k| {
        k.as_bytes() == NAME
            || reader
                .attrs
                .get(k.as_bytes())
                .is_some_and(|(ty, _)| ty == TYPE)
    }) {
        return err("idManifest cannot be copied as an opaque custom key; use id_manifest_policy");
    }
    Ok(())
}

pub(super) fn apply(reader: &RawReader, attrs: &mut Attrs, policy: Policy) -> Res<Value> {
    let attribute = reader.attrs.get(NAME);
    if policy == Policy::Drop {
        return Ok(
            json!({"policy":"drop","source_present":attribute.is_some(),"output_present":false,"parsed":false}),
        );
    }
    let (ty, raw) = attribute.ok_or("requested standard idManifest attribute not found")?;
    if ty != TYPE {
        return err("wrong standard idManifest attribute type");
    }
    // The full parser validates all groups, even those eventually dropped.
    // Admit scratch before inflating, including the retained native source
    // index already in memory.
    crate::resource_limits::reserve(policy.reserve_bytes() as usize)?;
    let (plain, manifest) = manifest_wire::decode_with_plain(raw)?;
    let mut bound = BTreeSet::new();
    let mut retained = Vec::new();
    let mut kept_names = Vec::new();
    let mut dropped_names = Vec::new();
    let (mut kept_entries, mut dropped_entries) = (0usize, 0usize);
    for (i, g) in manifest.groups.iter().enumerate() {
        // A valid group owns one or two distinct native UINT channels, no
        // guesses from the names, and the id2 low word sorts before the high.
        let (domain, lo, hi) = match (g.encoding.as_str(), g.channels.as_slice()) {
            ("id", [one]) => (Domain::Uint32, one.as_str(), None),
            ("id2", [lo, hi]) => (Domain::Uint64Pair, lo.as_str(), Some(hi.as_str())),
            _ => {
                return err(
                    "unsupported or inconsistent standard deep ID manifest channel encoding",
                )
            }
        };
        domain.bind(&reader.input_channels, lo, hi)?;
        if domain == Domain::Uint32
            && g.entries
                .last()
                .is_some_and(|(id, _)| *id > u64::from(u32::MAX))
        {
            return err("64-bit manifest ID lies outside single UINT channel domain");
        }
        for name in &g.channels {
            if !bound.insert(name.as_str()) {
                return err("multiple manifest groups claim the same native ID channel");
            }
        }
        let present = g
            .channels
            .iter()
            .filter(|name| {
                reader
                    .output_channels
                    .iter()
                    .any(|c| c.name == name.as_bytes())
            })
            .count();
        if present != 0 && present != g.channels.len() {
            return err("cannot retain only part of a standard deep ID manifest channel group");
        }
        if present == g.channels.len() {
            retained.push(i);
            kept_names.push(&g.channels);
            kept_entries += g.entries.len();
        } else {
            if policy == Policy::Preserve {
                return err("id_manifest_policy preserve requires every complete source ID group; use prune for wholly omitted groups");
            }
            dropped_names.push(&g.channels);
            dropped_entries += g.entries.len();
        }
    }
    // All groups survive (including the valid empty manifest): original
    // complete attribute bytes, not just equivalent decompressed semantics.
    let unchanged = retained.len() == manifest.groups.len();
    let output = if unchanged {
        Some(raw.clone())
    } else if retained.is_empty() {
        None
    } else {
        Some(manifest_wire::prune_groups(&plain, &manifest, &retained)?)
    };
    let output_size = output.as_ref().map_or(0, Vec::len);
    if let Some(encoded) = output {
        attrs.insert(NAME.to_vec(), (TYPE.to_vec(), encoded));
    }
    Ok(
        json!({"policy":policy.label(),"source_present":true,"output_present":unchanged||!retained.is_empty(),
              "parsed":true,"source_attribute_bytes":raw.len(),"output_attribute_bytes":output_size,
              "original_attribute_bytes_preserved":unchanged,"original_dictionary_kept_in_output":unchanged||!retained.is_empty(),
              "retained_groups":kept_names,"omitted_groups":dropped_names,"retained_entries":kept_entries,
              "omitted_entries":dropped_entries,"sample_presence_examined":false,"privacy_sanitization":false}),
    )
}
