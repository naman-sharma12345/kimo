//! Native sample-identity contribution mattes. Match exact UINT/FLOAT bits
//! and sum *visible opacity contributions*, never average labels or flatten
//! an ID image numerically. Reuse the joint optical input stream so masks
//! cannot be based on stale previously annotated contribution values.
use super::super::super::math;
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::visibility::{matte_pixel, Matte, MatteRow, OpticalStream, StreamSpec};
use super::*;

const MAX_GROUPS: usize = 32;
const MAX_IDS_PER_GROUP: usize = 256;
const MAX_ID_MEMBERSHIPS: usize = 4096;
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Domain {
    Uint32,
    Float32Bits,
}
impl Domain {
    fn label(self) -> &'static str {
        match self {
            Self::Uint32 => "uint32",
            Self::Float32Bits => "float32_bits",
        }
    }
    fn kind(self) -> i32 {
        match self {
            Self::Uint32 => 0,
            Self::Float32Bits => 2,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    channel: String,
    ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    opacity_channel: String,
    id_channel: String,
    id_domain: Domain,
    groups: Vec<Group>,
    holdout: Option<Matte>,
    #[serde(default)]
    metadata_keys: Vec<String>,
}
struct Selection {
    /// Lexicographic OpenEXR channel order; each bit corresponds to one
    /// output matte. Each matching sample contributes once to each group.
    groups: Vec<(String, Vec<u32>)>,
    masks: BTreeMap<u32, u32>,
}
fn parse_id(s: &str) -> Res<u32> {
    let b = s.as_bytes();
    if b.len() != 10 || &b[..2] != b"0x" || !b[2..].iter().all(u8::is_ascii_hexdigit) {
        return err("deep ID must be exact 0xXXXXXXXX 32-bit hexadecimal string");
    }
    Ok(u32::from_str_radix(&s[2..], 16)?)
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
impl Selection {
    fn new(request: &[Group]) -> Res<Self> {
        if !(1..=MAX_GROUPS).contains(&request.len()) {
            return err("deep ID matte requires 1..32 named output groups");
        }
        let mut groups = BTreeMap::new();
        let mut total = 0usize;
        for g in request {
            if !valid_name(&g.channel) || !(1..=MAX_IDS_PER_GROUP).contains(&g.ids.len()) {
                return err(
                    "deep ID matte group requires valid output channel and 1..256 explicit IDs",
                );
            }
            total = total
                .checked_add(g.ids.len())
                .ok_or("ID membership overflow")?;
            if total > MAX_ID_MEMBERSHIPS {
                return err("deep ID matte requires at most 4096 ID memberships");
            }
            let ids: BTreeSet<_> = g.ids.iter().map(|v| parse_id(v)).collect::<Res<_>>()?;
            if ids.len() != g.ids.len() {
                return err("duplicate exact ID in matte group");
            }
            if groups
                .insert(g.channel.clone(), ids.into_iter().collect::<Vec<_>>())
                .is_some()
            {
                return err("duplicate deep ID matte output channel");
            }
        }
        let groups: Vec<_> = groups.into_iter().collect();
        let mut masks = BTreeMap::new();
        for (i, (_, ids)) in groups.iter().enumerate() {
            for &id in ids {
                *masks.entry(id).or_insert(0) |= 1u32 << i;
            }
        }
        Ok(Self { groups, masks })
    }
    fn manifest(&self, r: &Request, stream: &OpticalStream) -> Value {
        let lists:Vec<_>=self.groups.iter().map(|(name,ids)|json!({"channel":name,"ids":ids.iter().map(|v|format!("0x{v:08x}")).collect::<Vec<_>>() })).collect();
        json!({"model":"kimo-original-deep-visible-alpha-v1","source_part_index":stream.primary.source.part_index,"source_part_name":stream.primary.source.part_name,"id_channel":r.id_channel,"id_domain":r.id_domain.label(),"opacity_channel":r.opacity_channel,
            "holdout":r.holdout.as_ref().zip(stream.holdout_identity()).map(|(m,(part,name))|json!({"opacity_channel":m.opacity_channel,"part_index":part,"part_name":name})),"groups":lists})
    }
}
#[derive(Default)]
struct Stats {
    matched_samples: u64,
    positive_contribution_samples: u64,
    nonzero_pixels: u64,
    maximum: f32,
}
#[derive(Clone, Copy, Default)]
struct Kahan {
    sum: f64,
    c: f64,
}
impl Kahan {
    fn add(&mut self, x: f64) {
        let y = x - self.c;
        let t = self.sum + y;
        self.c = (t - self.sum) - y;
        self.sum = t;
    }
}
fn matte_row(
    row: &RawRow,
    samples: &[Sample],
    holdout: MatteRow<'_>,
    layout: &Layout,
    id_slot: usize,
    selection: &Selection,
    work: &mut usize,
    stats: &mut [Stats],
) -> Res<Vec<Vec<f32>>> {
    let count = selection.groups.len();
    let mut output = vec![vec![0f32; layout.w]; count];
    let mut weights = Vec::new();
    let mut from = 0;
    let ids = &row.planes[id_slot];
    if ids.len() != row.n() * 4 {
        return err("invalid native ID row plane length");
    }
    for (x, &to) in row.ends.iter().enumerate() {
        if x % 256 == 0 {
            crate::guard::check();
        }
        if to == from {
            continue;
        }
        let matte = matte_pixel(holdout, i64::from(layout.data[0]) + x as i64);
        // All original samples participate in the sweep, even unmatched IDs.
        // Skipping their opacity would falsely reveal hidden chosen objects.
        math::visibility_weights(&samples[from..to], matte, work, &mut weights)?;
        let mut sums = [Kahan::default(); MAX_GROUPS];
        for (local, &w) in weights.iter().enumerate() {
            let index = from + local;
            // No FLOAT decode, cast, epsilon, NaN normalization, or equality
            // by numeric value. A FLOAT ID is deliberately an opaque word.
            let id = u32::from_le_bytes(ids[index * 4..index * 4 + 4].try_into()?);
            let mask = selection.masks.get(&id).copied().unwrap_or(0);
            *work = work
                .checked_sub(1 + mask.count_ones() as usize)
                .ok_or("deep ID matte contribution work limit exceeded")?;
            let value = w * f64::from(samples[index].rgba[3]);
            let mut pending = mask;
            while pending != 0 {
                let i = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                sums[i].add(value);
                stats[i].matched_samples += 1;
                if value > 0. {
                    stats[i].positive_contribution_samples += 1;
                }
            }
        }
        for i in 0..count {
            let value = sums[i].sum;
            if !value.is_finite() || !(-1e-12..=1. + 1e-12).contains(&value) {
                return err("deep ID matte contribution outside [0,1]");
            }
            let v = value.clamp(0., 1.) as f32;
            output[i][x] = v;
            if v > 0. {
                stats[i].nonzero_pixels += 1;
            }
            stats[i].maximum = stats[i].maximum.max(v);
        }
        from = to;
    }
    Ok(output)
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep ID matte: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    let selection = Selection::new(&r.groups)?;
    let mut stream = OpticalStream::open(StreamSpec {
        source_path: &r.source_path,
        source_part_index: r.source_part_index,
        opacity_channel: &r.opacity_channel,
        holdout: r.holdout.as_ref(),
        path: &r.path,
        identity: Some(&r.id_channel),
    })?;
    let id_slot = stream
        .primary
        .output_channels
        .iter()
        .position(|c| c.name == r.id_channel.as_bytes())
        .ok_or("missing selected raw ID channel")?;
    let ch = &stream.primary.output_channels[id_slot];
    if ch.size != 4 || ch.kind != r.id_domain.kind() {
        return err("native EXR identity channel type does not match explicit ID domain");
    }
    let manifest = selection.manifest(&r, &stream);
    let layout = stream.layout.clone();
    let mut attrs = metadata(&stream.primary, false, &r.metadata_keys)?;
    attrs.insert(
        b"colorInteropID".to_vec(),
        (b"string".to_vec(), b"data".to_vec()),
    );
    if attrs
        .insert(
            b"kimoDeepIdMatte".to_vec(),
            (b"string".to_vec(), serde_json::to_vec(&manifest)?),
        )
        .is_some()
    {
        return err("custom metadata conflicts with generated deep ID matte manifest");
    }
    let channels: Vec<_> = selection
        .groups
        .iter()
        .map(|(name, _)| FlatAovChannel {
            name: name.clone(),
            p_linear: true,
        })
        .collect();
    let dst = r.path.to_str().ok_or("invalid output path")?;
    let mut stats: Vec<Stats> = (0..selection.groups.len())
        .map(|_| Stats::default())
        .collect();
    let mut visited = 0usize;
    let mut remaining_work = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = FlatAovWriter::create(stage, &layout, &channels, attrs)?;
            (visited, remaining_work) = stream.walk(
                &mut writer,
                FlatAovWriter::retained,
                |_, w| w as u64 * selection.groups.len() as u64 * 8 + 4096,
                |writer, row, ps, h, lay, work| {
                    writer.row(&matte_row(
                        &row, ps, h, lay, id_slot, &selection, work, &mut stats,
                    )?)
                },
            )?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let report:Vec<_>=selection.groups.iter().zip(stats).map(|((name,ids),s)|json!({"channel":name,"ids":ids.iter().map(|v|format!("0x{v:08x}")).collect::<Vec<_>>(),"matched_samples":s.matched_samples,"positive_contribution_samples":s.positive_contribution_samples,"nonzero_pixels":s.nonzero_pixels,"maximum":s.maximum})).collect();
    Ok(
        json!({"path":dst,"format":"scanlineimage","channel_type":"FLOAT","colorInteropID":"data","source_part_index":stream.primary.source.part_index,"source_part_name":stream.primary.source.part_name,"source_samples":visited,"holdout_samples":stream.holdout_samples(),"original_source_untouched":true,"deep_output":false,"id_channel":r.id_channel,"id_domain":r.id_domain.label(),"opacity_channel":r.opacity_channel,"groups":report,"data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,"model":"sum_of_original_visible_alpha_contributions_for_exact_native_ID_membership","charged_work_units":256_000_000usize-remaining_work}),
    )
}
