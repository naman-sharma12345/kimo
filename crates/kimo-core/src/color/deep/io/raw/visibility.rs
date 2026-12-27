//! Non-destructive deep visibility contribution AOVs. Existing native
//! channels, samples, and registration are kept; nothing is re-associated,
//! flattened into a fake deep pixel or interpreted as an object identity.
use super::super::super::math;
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Matte {
    pub(super) source_path: PathBuf,
    pub(super) part_index: Option<usize>,
    pub(super) opacity_channel: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    opacity_channel: String,
    holdout: Option<Matte>,
    visibility_channel: String,
    visible_alpha_channel: Option<String>,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}
struct Optical {
    alpha: usize,
    z: usize,
    back: Option<usize>,
}
impl Optical {
    fn new(ch: &[Channel], opacity: &str) -> Res<Self> {
        let find = |name: &[u8]| ch.iter().position(|c| c.name == name);
        let a =
            find(opacity.as_bytes()).ok_or("missing explicit deep visibility opacity channel")?;
        let z = find(b"Z").ok_or("deep visibility requires physical base Z depth")?;
        let back = find(b"ZBack");
        if a == z || back == Some(a) {
            return err("deep visibility opacity cannot be physical depth");
        }
        if [Some(a), Some(z), back]
            .into_iter()
            .flatten()
            .any(|i| !matches!(ch[i].kind, 1 | 2))
        {
            return err("deep visibility opacity and depth must be HALF or FLOAT");
        }
        Ok(Self { alpha: a, z, back })
    }
    fn decode(&self, row: &RawRow, ch: &[Channel]) -> Res<Vec<Sample>> {
        let get = |i: usize, j: usize| -> Res<f32> {
            let c = &ch[i];
            let b = &row.planes[i][j * c.size..(j + 1) * c.size];
            let v = match c.kind {
                1 => f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32(),
                2 => f32::from_le_bytes(b.try_into()?),
                _ => return err("invalid deep visibility sample type"),
            };
            if v.is_finite() {
                Ok(v)
            } else {
                err("nonfinite selected deep visibility sample")
            }
        };
        let mut samples = Vec::with_capacity(row.n());
        for j in 0..row.n() {
            if j % 4096 == 0 {
                crate::guard::check();
            }
            let a = get(self.alpha, j)?;
            let z = get(self.z, j)?;
            let b = self.back.map(|i| get(i, j)).transpose()?.unwrap_or(z);
            if !(0. ..=1.).contains(&a) || z < 0. || b < 0. {
                return err("deep visibility opacity outside [0,1] or negative depth");
            }
            samples.push(Sample {
                rgba: [0., 0., 0., a],
                z,
                back: b,
            });
        }
        Ok(samples)
    }
}
struct Added {
    index: usize,
    is_alpha: bool,
}
fn output_channels(r: &Request, ch: &[Channel]) -> Res<(Vec<Channel>, Vec<Added>)> {
    let mut names = vec![(&r.visibility_channel, false)];
    if let Some(x) = &r.visible_alpha_channel {
        names.push((x, true));
    }
    names.sort_unstable_by(|a, b| a.0.cmp(b.0));
    if ch.len() + names.len() > 256 {
        return err("deep visibility output exceeds 256 native channels");
    }
    let mut output = ch.to_vec();
    let mut added = Vec::new();
    for (name, is_alpha) in names {
        if name.is_empty()
            || name.len() > 255
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            || matches!(name.as_str(), "R" | "G" | "B" | "A" | "Z" | "ZBack")
        {
            return err("new visibility utility channel requires an explicit nonstandard printable name (letters, numbers, dot, underscore, hyphen; at most 255 bytes)");
        }
        let i = output
            .binary_search_by(|c| c.name.as_slice().cmp(name.as_bytes()))
            .map_or_else(Ok, |_| err("deep visibility output channel already exists"))?;
        output.insert(
            i,
            Channel {
                name: name.as_bytes().to_vec(),
                kind: 2,
                size: 4,
                p_linear: 1,
            },
        );
        added.push(Added { index: i, is_alpha });
    }
    Ok((output, added))
}
#[derive(Default)]
struct Stats {
    fully_occluded: usize,
    fully_visible: usize,
    partially_visible: usize,
}
pub(super) type MatteRow<'a> = Option<(&'a RawRow, &'a [Sample], &'a Layout)>;
pub(super) fn matte_pixel<'a>(matte: MatteRow<'a>, x: i64) -> &'a [Sample] {
    matte.map_or(&[][..], |(row, samples, lay)| {
        let mx = x - i64::from(lay.data[0]);
        if mx < 0 || mx >= lay.w as i64 {
            &[]
        } else {
            let (a, b) = row.from_to(mx as usize, 1);
            &samples[a..b]
        }
    })
}
fn annotate(
    mut row: RawRow,
    samples: &[Sample],
    matte: MatteRow<'_>,
    layout: &Layout,
    added: &[Added],
    work: &mut usize,
    stats: &mut Stats,
) -> Res<RawRow> {
    let mut weight = Vec::with_capacity(row.n() * 4);
    let mut alpha = added
        .iter()
        .any(|a| a.is_alpha)
        .then(|| Vec::with_capacity(row.n() * 4));
    let mut result = Vec::new();
    let mut pos = 0;
    for (x, &end) in row.ends.iter().enumerate() {
        if x % 256 == 0 {
            crate::guard::check();
        }
        if end == pos {
            continue;
        }
        let ax = i64::from(layout.data[0]) + x as i64;
        let hold = matte_pixel(matte, ax);
        math::visibility_weights(&samples[pos..end], hold, work, &mut result)?;
        for (w, s) in result.iter().zip(&samples[pos..end]) {
            // New channel is FLOAT, not HALF or normalized display data.
            // Compute the optional alpha contribution from the unrounded
            // f64 weight, i.e. each original sample's own emitted opacity.
            let a = *w * f64::from(s.rgba[3]);
            let encoded = *w as f32;
            if encoded == 0. {
                stats.fully_occluded += 1;
            } else if encoded == 1. {
                stats.fully_visible += 1;
            } else {
                stats.partially_visible += 1;
            }
            weight.extend_from_slice(&encoded.to_le_bytes());
            if let Some(p) = alpha.as_mut() {
                p.extend_from_slice(&(a as f32).to_le_bytes());
            }
        }
        pos = end;
    }
    let mut weight = Some(weight);
    for a in added {
        row.planes.insert(
            a.index,
            if a.is_alpha {
                alpha.take().ok_or("missing visibility alpha plane")?
            } else {
                weight.take().ok_or("missing visibility weight plane")?
            },
        );
    }
    Ok(row)
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep visibility requires .exr paths")
    }
}
/// One shared bounded optical input stream for native contribution annotation
/// and named ID mattes. The latter selects only opacity/depth and the exact
/// raw identity channel, but the common reader validates full payload layout.
pub(super) struct StreamSpec<'a> {
    pub source_path: &'a Path,
    pub source_part_index: Option<usize>,
    pub opacity_channel: &'a str,
    pub holdout: Option<&'a Matte>,
    pub path: &'a Path,
    /// None preserves every primary channel. Some selects the optical set
    /// plus one or two explicitly named non-optical identity channels.
    pub identity: Option<(&'a str, Option<&'a str>)>,
}
pub(super) struct OpticalStream {
    pub primary: RawReader,
    opt: Optical,
    matte: Option<(RawReader, Optical)>,
    pub layout: Layout,
    available: u64,
    retained: u64,
    pub band: usize,
    pub bytes: usize,
}
fn selected(
    source: Reader,
    opacity: &str,
    identity: Option<(&str, Option<&str>)>,
) -> Res<RawReader> {
    let (ch, _) = source
        .raw_info
        .as_ref()
        .ok_or("missing deep optical channel list")?;
    let _ = Optical::new(ch, opacity)?;
    let mut names = vec![opacity.to_owned(), "Z".into()];
    if ch.iter().any(|c| c.name == b"ZBack") {
        names.push("ZBack".into());
    }
    for id in identity
        .into_iter()
        .flat_map(|(lo, hi)| Some(lo).into_iter().chain(hi))
    {
        if id == "ZBack" || names.iter().any(|n| n == id) {
            return err("identity channel cannot be physical depth or opacity");
        }
        names.push(id.to_owned());
    }
    RawReader::new(source, Some(&names))
}
impl OpticalStream {
    pub fn open(spec: StreamSpec<'_>) -> Res<Self> {
        path_ok(spec.path)?;
        let dst_id = spec.path.canonicalize().ok();
        for input in Some(spec.source_path)
            .into_iter()
            .chain(spec.holdout.map(|v| v.source_path.as_path()))
        {
            path_ok(input)?;
            if Some(input.canonicalize()?) == dst_id {
                return err("cannot overwrite deep visibility source");
            }
        }
        let limits = crate::resource_limits::current();
        let fixed = (8u64 << 20)
            + if spec.holdout.is_some() {
                4u64 << 20
            } else {
                0
            };
        let memory = limits
            .memory_bytes
            .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
        let available = memory
            .checked_sub(fixed)
            .filter(|n| *n > 0)
            .ok_or("insufficient deep visibility memory")?;
        crate::resource_limits::reserve(fixed as usize)?;
        let cap = (available / 256).min(524_288) as usize;
        let band = (available / 192).min(4_194_304) as usize;
        let total = limits.max_samples.min(256_000_000) as usize;
        let bytes = (available / 4).min(128 << 20) as usize;
        let open = |p: &Path, part: Option<usize>| {
            Reader::open_impl(
                p,
                part,
                false,
                None,
                limits.max_pixels,
                total,
                cap,
                band,
                bytes,
                true,
            )
        };
        let source = open(spec.source_path, spec.source_part_index)?;
        let primary = if spec.identity.is_some() {
            selected(source, spec.opacity_channel, spec.identity)?
        } else {
            RawReader::new(source, None)?
        };
        let opt = Optical::new(&primary.output_channels, spec.opacity_channel)?;
        let matte=spec.holdout.map(|m|->Res<(RawReader,Optical)>{
            let src=selected(open(&m.source_path,m.part_index)?,&m.opacity_channel,None)?;
            let opt=Optical::new(&src.output_channels,&m.opacity_channel)?;
            if !primary.source.lay.compatible(&src.source.lay,true){return err("deep visibility holdout registered display/camera/aspect/view or time metadata differs");}
            Ok((src,opt))
        }).transpose()?;
        let mut declared = primary.source.declared_samples();
        let mut raw_bytes = primary.source.declared_bytes();
        let mut chunks = primary.source.chunk_count();
        let mut retained = primary.source.retained_chunks_bytes() as u64;
        if let Some((m, _)) = &matte {
            declared = declared
                .checked_add(m.source.declared_samples())
                .ok_or("aggregate deep visibility sample overflow")?;
            raw_bytes = raw_bytes
                .checked_add(m.source.declared_bytes())
                .ok_or("aggregate deep visibility byte overflow")?;
            chunks = chunks
                .checked_add(m.source.chunk_count())
                .ok_or("aggregate deep visibility chunk overflow")?;
            retained = retained
                .checked_add(m.source.retained_chunks_bytes() as u64)
                .ok_or("aggregate deep visibility memory overflow")?;
        }
        if declared > total as u64
            || raw_bytes > (16u64 << 30)
            || chunks > 262_144
            || retained > available
        {
            return err("aggregate deep visibility sample/byte/chunk/memory limit exceeded");
        }
        let layout = primary.source.lay.clone();
        Ok(Self {
            primary,
            opt,
            matte,
            layout,
            available,
            retained,
            band,
            bytes,
        })
    }
    pub fn holdout_samples(&self) -> usize {
        self.matte.as_ref().map_or(0, |(m, _)| m.source.samples)
    }
    pub fn holdout_identity(&self) -> Option<(usize, Option<&str>)> {
        self.matte
            .as_ref()
            .map(|(m, _)| (m.source.part_index, m.source.part_name.as_deref()))
    }

    pub fn walk<W>(
        &mut self,
        writer: &mut W,
        writer_retained: impl Fn(&W) -> u64,
        extra_scratch: impl Fn(usize, usize) -> u64,
        mut visit: impl FnMut(&mut W, RawRow, &[Sample], MatteRow<'_>, &Layout, &mut usize) -> Res<()>,
    ) -> Res<(usize, usize)> {
        let mut emitted = 0usize;
        let mut work = 256_000_000usize;
        let (mut y, mut my) = (0usize, 0usize);
        let mh = self.matte.as_ref().map_or(0, |(m, _)| m.source.lay.h);
        // Merge row streams by absolute registered Y. Do not allocate or
        // iterate the empty union gap. All selected matte rows are validated.
        while y < self.layout.h || my < mh {
            crate::guard::check();
            let py = (y < self.layout.h).then(|| i64::from(self.layout.data[1]) + y as i64);
            let hy = (my < mh)
                .then(|| i64::from(self.matte.as_ref().unwrap().0.source.lay.data[1]) + my as i64);
            let current = py
                .into_iter()
                .chain(hy)
                .min()
                .ok_or("missing deep visibility row")?;
            let main_here = py == Some(current);
            let hold_here = hy == Some(current);
            let plan = self.retained
                + writer_retained(writer)
                + if y < self.layout.h {
                    self.primary.plan(y)
                } else {
                    0
                }
                + if my < mh {
                    self.matte.as_ref().unwrap().0.plan(my)
                } else {
                    0
                };
            if plan > self.available {
                return err(
                    "aggregate deep visibility input and output strip memory exceeds budget",
                );
            }
            let pr = main_here.then(|| self.primary.row(y)).transpose()?;
            let hr = hold_here
                .then(|| self.matte.as_mut().unwrap().0.row(my))
                .transpose()?;
            let pn = pr.as_ref().map_or(0, RawRow::n);
            let hn = hr.as_ref().map_or(0, RawRow::n);
            let scratch = (1u64 << 20)
                + pn as u64 * 32
                + hn as u64 * 32
                + PER_PIXEL as u64 * 192
                + extra_scratch(pn, if main_here { self.layout.w } else { 0 });
            if plan.checked_add(scratch).is_none_or(|n| n > self.available) {
                return err("deep visibility optical/sample scratch exceeds memory budget");
            }
            crate::resource_limits::reserve(usize::try_from(scratch)?)?;
            let hs = hr
                .as_ref()
                .zip(self.matte.as_ref())
                .map(|(row, (m, o))| o.decode(row, &m.output_channels))
                .transpose()?;
            if let Some(row) = pr {
                let ps = self.opt.decode(&row, &self.primary.output_channels)?;
                let h = hr
                    .as_ref()
                    .zip(hs.as_deref())
                    .zip(self.matte.as_ref())
                    .map(|((a, b), (m, _))| (a, b, &m.source.lay));
                emitted = emitted
                    .checked_add(row.n())
                    .ok_or("deep visibility output sample overflow")?;
                visit(writer, row, &ps, h, &self.layout, &mut work)?;
                y += 1;
            }
            if hold_here {
                my += 1;
            }
        }
        if self.primary.source.samples as u64 != self.primary.source.declared_samples()
            || self.primary.source.samples != emitted
        {
            return err("deep visibility did not consume every original primary sample");
        }
        self.primary.source.unchanged()?;
        if let Some((m, _)) = &self.matte {
            if m.source.samples as u64 != m.source.declared_samples() {
                return err("deep visibility holdout sample counts disagree");
            }
            m.source.unchanged()?;
        }
        Ok((emitted, work))
    }
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep visibility: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    let mut stream = OpticalStream::open(StreamSpec {
        source_path: &r.source_path,
        source_part_index: r.source_part_index,
        opacity_channel: &r.opacity_channel,
        holdout: r.holdout.as_ref(),
        path: &r.path,
        identity: None,
    })?;
    let (channels, added) = output_channels(&r, &stream.primary.output_channels)?;
    let stride = channels.iter().map(|c| c.size).sum::<usize>();
    if stream
        .primary
        .source
        .declared_samples()
        .checked_mul(stride as u64)
        .is_none_or(|n| n > (16u64 << 30))
    {
        return err("deep visibility output exceeds raw sample byte limit");
    }
    let layout = stream.layout.clone();
    let attrs = metadata(&stream.primary, true, &r.metadata_keys)?;
    let dst = r
        .path
        .to_str()
        .ok_or("invalid deep visibility output path")?;
    let mut stats = Stats::default();
    let mut emitted = 0usize;
    let mut work = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = RawWriter::create(
                stage,
                &layout,
                &channels,
                attrs,
                r.tile_size,
                stream.band,
                stream.bytes,
                r.compression,
            )?;
            (emitted, work) = stream.walk(
                &mut writer,
                RawWriter::retained,
                |n, _| n as u64 * 8 * added.len() as u64,
                |writer, row, ps, h, layout, work| {
                    writer.row(annotate(row, ps, h, layout, &added, work, &mut stats)?)
                },
            )?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let primary = &stream.primary;
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,"compression":r.compression.label(),
        "source_part_index":primary.source.part_index,"source_part_name":primary.source.part_name,"source_samples":primary.source.samples,
        "holdout_samples":stream.holdout_samples(),"output_deep_samples":emitted,
        "visibility_channel":r.visibility_channel,"visible_alpha_channel":r.visible_alpha_channel,"opacity_channel":r.opacity_channel,
        "native_original_channels":primary.output_channels.len(),"native_original_bits_preserved":true,"original_sample_order_preserved":true,
        "stored_zero_weight_samples":stats.fully_occluded,"stored_unit_weight_samples":stats.fully_visible,"stored_partial_weight_samples":stats.partially_visible,
        "data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,
        "physical_model":"original_associated_radiance_contribution_weight_homogeneous_optical_sweep","overlap_work_units":256_000_000usize-work}),
    )
}
