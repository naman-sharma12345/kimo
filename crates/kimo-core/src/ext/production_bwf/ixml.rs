//! Bounded recorder iXML subset. Gallery iXML's CHANNEL_INDEX identifies
//! recorder inputs, INTERLEAVE_INDEX the physical sample column. BWF fmt
//! and bext remain authoritative for redundant sample-clock fields.
use super::wire::{Bext, Format};
use serde_json::{Value, json};
use std::collections::BTreeSet;
#[derive(Clone)]
struct Element {
    name: String,
    value: Option<String>,
    children: Vec<Element>,
}
impl Element {
    fn from(n: roxmltree::Node<'_, '_>, depth: usize) -> Result<Self, String> {
        if depth > 12 || n.tag_name().namespace().is_some() || n.attributes().len() != 0 {
            return Err("unsupported deep/namespaced/attributed iXML metadata".into());
        }
        let name = n.tag_name().name().to_owned();
        let children = n
            .children()
            .filter(|n| n.is_element())
            .map(|n| Self::from(n, depth + 1))
            .collect::<Result<Vec<_>, _>>()?;
        let text = n
            .children()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect::<String>();
        let value = if children.is_empty() {
            if text.len() > 8192 {
                return Err("oversized iXML text field".into());
            }
            Some(text)
        } else {
            if !text.trim().is_empty() {
                return Err("mixed-content iXML not supported".into());
            }
            None
        };
        Ok(Self {
            name,
            value,
            children,
        })
    }
    fn get(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|e| e.name == name)
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(|e| e.value.as_deref())
    }
    fn required(&self, name: &str) -> Result<&str, String> {
        self.value(name)
            .ok_or_else(|| format!("missing iXML {name}"))
    }
    fn simple(&self, name: &str) -> Result<Option<&str>, String> {
        self.get(name)
            .map(|v| {
                v.value
                    .as_deref()
                    .ok_or_else(|| format!("iXML {name} must be a text leaf"))
            })
            .transpose()
    }
    fn unique(&self, repeat: Option<&str>) -> Result<(), String> {
        let mut names = BTreeSet::new();
        for child in &self.children {
            if Some(child.name.as_str()) != repeat && !names.insert(child.name.as_str()) {
                return Err(format!("duplicate iXML {}", child.name));
            }
        }
        Ok(())
    }
    fn allow(&self, names: &[&str], blocked: &mut Vec<String>) {
        for e in &self.children {
            if !names.contains(&e.name.as_str()) {
                blocked.push(format!("unsupported iXML {}/{}", self.name, e.name));
            }
        }
    }
    fn replace(&mut self, name: &str, value: Option<String>) {
        if let Some(v) = value {
            if let Some(e) = self.children.iter_mut().find(|e| e.name == name) {
                e.value = Some(v);
                e.children.clear();
            } else {
                self.children.push(Self {
                    name: name.into(),
                    value: Some(v),
                    children: vec![],
                });
            }
        } else {
            self.children.retain(|e| e.name != name);
        }
    }
    fn mutate(&mut self, name: &str) -> Option<&mut Self> {
        self.children.iter_mut().find(|e| e.name == name)
    }
    fn leaf(name: &str, value: String) -> Self {
        Self {
            name: name.into(),
            value: Some(value),
            children: vec![],
        }
    }
    fn render(&self, s: &mut String) {
        s.push('<');
        s.push_str(&self.name);
        s.push('>');
        if let Some(v) = &self.value {
            for c in v.chars() {
                match c {
                    '&' => s.push_str("&amp;"),
                    '<' => s.push_str("&lt;"),
                    '>' => s.push_str("&gt;"),
                    '"' => s.push_str("&quot;"),
                    '\'' => s.push_str("&apos;"),
                    _ => s.push(c),
                }
            }
        } else {
            for e in &self.children {
                e.render(s);
            }
        }
        s.push_str("</");
        s.push_str(&self.name);
        s.push('>');
    }
    fn fields(&self, names: &[&str]) -> Result<Value, String> {
        let mut map = serde_json::Map::new();
        for &key in names {
            if let Some(v) = self.simple(key)? {
                map.insert(key.into(), json!(v));
            }
        }
        Ok(Value::Object(map))
    }
}
fn integer(s: &str, label: &str) -> Result<u32, String> {
    let s = s.trim();
    if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid exact iXML integer {label}"));
    }
    s.parse().map_err(|_| format!("iXML {label} exceeds u32"))
}
fn pair(parent: &Element, low: &str, high: &str) -> Result<Option<u64>, String> {
    let l = parent.simple(low)?;
    let h = parent.simple(high)?;
    match (l, h) {
        (None, None) => Ok(None),
        (Some(l), Some(h)) => Ok(Some(
            (u64::from(integer(h, high)?) << 32) | u64::from(integer(l, low)?),
        )),
        _ => Err("iXML timestamp must contain both exact low/high sample words".into()),
    }
}
fn rate(s: &str) -> Result<(u32, u32), String> {
    let (n, d) = s
        .trim()
        .split_once('/')
        .ok_or("iXML timecode/speed rate must be an exact positive rational")?;
    let n = integer(n, "rate numerator")?;
    let d = integer(d, "rate denominator")?;
    if n == 0 || d == 0 {
        return Err("zero iXML rate".into());
    }
    Ok((n, d))
}
const SIMPLE: &[&str] = &[
    "IXML_VERSION",
    "PROJECT",
    "SCENE",
    "TAKE",
    "TAPE",
    "NOTE",
    "CIRCLED",
    "NO_GOOD",
    "FALSE_START",
    "WILD_TRACK",
    "TAKE_TYPE",
    "UBITS",
    "FILE_UID",
];
const SPEED: &[&str] = &[
    "NOTE",
    "MASTER_SPEED",
    "CURRENT_SPEED",
    "TIMECODE_RATE",
    "TIMECODE_FLAG",
    "FILE_SAMPLE_RATE",
    "AUDIO_BIT_DEPTH",
    "SAMPLE_ENCODING",
    "DIGITIZER_SAMPLE_RATE",
    "TIMESTAMP_SAMPLE_RATE",
    "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO",
    "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI",
];
const TRACK: &[&str] = &["CHANNEL_INDEX", "INTERLEAVE_INDEX", "NAME", "FUNCTION"];
const USER: &[&str] = &[
    "AUDIO_RECORDER_MODEL",
    "AUDIO_RECORDER_SERIAL_NUMBER",
    "AUDIO_RECORDER_FIRMWARE",
];
const BEXT: &[&str] = &[
    "BWF_DESCRIPTION",
    "BWF_ORIGINATOR",
    "BWF_ORIGINATOR_REFERENCE",
    "BWF_ORIGINATION_DATE",
    "BWF_ORIGINATION_TIME",
    "BWF_TIME_REFERENCE_LOW",
    "BWF_TIME_REFERENCE_HIGH",
    "BWF_VERSION",
];
const HISTORY: &[&str] = &["ORIGINAL_FILENAME", "PARENT_FILENAME", "PARENT_UID"];
const LOUDNESS: &[&str] = &[
    "LOUDNESS_VALUE",
    "LOUDNESS_RANGE",
    "MAX_TRUE_PEAK_LEVEL",
    "MAX_MOMENTARY_LOUDNESS",
    "MAX_SHORT_TERM_LOUDNESS",
];
#[derive(Clone)]
pub(super) struct Meta {
    tree: Element,
    pub report: Value,
    pub blocked: Vec<String>,
}
/// roxmltree consumes a UTF-8 string and intentionally does not transcode
/// based on the XML encoding declaration. Refuse a contradictory declaration
/// before interpreting the actual recorder metadata. The XML parser has
/// already validated declaration syntax.
fn declaration(text: &str) -> Result<(), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Ok(());
    };
    if !rest.starts_with(char::is_whitespace) {
        return Ok(());
    }
    let body = rest
        .split_once("?>")
        .ok_or("unterminated iXML declaration")?
        .0;
    let attr = |key: &str| -> Result<Option<&str>, String> {
        let Some((_, rest)) = body.split_once(key) else {
            return Ok(None);
        };
        let value = rest
            .trim_start()
            .strip_prefix('=')
            .ok_or("invalid iXML declaration attribute")?
            .trim_start();
        let quote = value
            .chars()
            .next()
            .filter(|c| *c == '\'' || *c == '"')
            .ok_or("invalid iXML declaration quotes")?;
        Ok(Some(
            value[1..]
                .split_once(quote)
                .ok_or("truncated iXML declaration")?
                .0,
        ))
    };
    if attr("version")?.is_some_and(|v| v != "1.0")
        || attr("encoding")?.is_some_and(|v| !v.eq_ignore_ascii_case("UTF-8"))
    {
        return Err("iXML declaration conflicts with supported UTF-8 XML 1.0 metadata".into());
    }
    Ok(())
}
pub(super) fn decode(raw: &[u8], f: &Format, b: &Bext) -> Result<Meta, String> {
    // Some recorder chunks include NUL terminators in the chunk size.
    let end = raw
        .iter()
        .rposition(|&v| v != 0)
        .ok_or("empty iXML chunk")?
        + 1;
    let text = std::str::from_utf8(&raw[..end]).map_err(|_| "iXML must be UTF-8")?;
    crate::audio::reserve_audio((end * 8 + 256 * 1024).min(9 * 1024 * 1024))
        .map_err(|e| e.to_string())?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 4096,
            ..Default::default()
        },
    )
    .map_err(|e| format!("invalid bounded iXML document: {e}"))?;
    declaration(text)?;
    let node = doc.root_element();
    if node.tag_name().name() != "BWFXML" {
        return Err("iXML requires one BWFXML root".into());
    }
    let tree = Element::from(node, 0)?;
    tree.unique(None)?;
    let mut allowed = SIMPLE.to_vec();
    allowed.extend(["SPEED", "TRACK_LIST", "USER", "BEXT", "HISTORY", "LOUDNESS"]);
    let mut blocked = vec![];
    if doc
        .root()
        .descendants()
        .any(|n| n.is_comment() || n.is_pi())
    {
        blocked.push(
            "iXML comments or processing instructions are outside the semantic transport profile"
                .into(),
        );
    }
    tree.allow(&allowed, &mut blocked);
    let mut report = tree.fields(SIMPLE)?;
    // A non-transportable source can still be inspected. Every recognized
    // clock/track claim is checked rather than selecting a guess.
    if let Some(version) = tree.value("IXML_VERSION") {
        let (major, minor) = version
            .trim()
            .split_once('.')
            .ok_or("invalid iXML revision")?;
        let major = integer(major, "version major")?;
        let minor = integer(minor, "version minor")?;
        if major == 0 || major > 3 || major == 1 && minor < 52 {
            blocked.push("iXML transport requires revision 1.52 through 3.x".into());
        }
    } else {
        blocked.push("iXML has no declared revision".into())
    }
    if tree.value("FILE_UID").is_some_and(|v| v.trim().is_empty()) {
        return Err("empty iXML FILE_UID".into());
    }
    if let Some(s) = tree.get("SPEED") {
        s.unique(None)?;
        s.allow(SPEED, &mut blocked);
        let fields = s.fields(SPEED)?;
        for (key, want) in [("FILE_SAMPLE_RATE", f.rate), ("AUDIO_BIT_DEPTH", 24)] {
            if let Some(raw) = s.simple(key)? {
                if integer(raw, key)? != want {
                    return Err(format!("iXML {key} conflicts with authoritative WAVE fmt"));
                }
            }
        }
        if s.value("SAMPLE_ENCODING")
            .is_some_and(|v| v.trim() != "PCM")
        {
            return Err("iXML sample encoding conflicts with PCM fmt".into());
        }
        let native_timestamp = pair(
            s,
            "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO",
            "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI",
        )?;
        if native_timestamp.is_some_and(|v| v != b.reference) {
            return Err(
                "iXML SPEED timestamp conflicts with authoritative BWF TimeReference".into(),
            );
        }
        for key in ["DIGITIZER_SAMPLE_RATE", "TIMESTAMP_SAMPLE_RATE"] {
            if let Some(v) = s.simple(key)? {
                if integer(v, key)? != f.rate {
                    blocked.push(format!(
                        "iXML {key} requires a distinct clock-conform workflow"
                    ));
                }
            }
        }
        let mr = s.value("MASTER_SPEED").map(rate).transpose()?;
        let cr = s.value("CURRENT_SPEED").map(rate).transpose()?;
        if let (Some((an, ad)), Some((bn, bd))) = (mr, cr) {
            if u64::from(an) * u64::from(bd) != u64::from(bn) * u64::from(ad) {
                blocked.push("iXML MASTER_SPEED and CURRENT_SPEED differ".into());
            }
        } else if mr.is_some() != cr.is_some() {
            blocked.push("incomplete iXML MASTER_SPEED/CURRENT_SPEED clock".into());
        }
        let tc = s.value("TIMECODE_RATE").map(rate).transpose()?;
        if let Some(flag) = s.value("TIMECODE_FLAG") {
            if !matches!(flag.trim(), "DF" | "NDF") {
                return Err("invalid iXML timecode flag".into());
            }
            if flag.trim() == "DF"
                && !tc.is_some_and(|(n, d)| {
                    u64::from(n) * 1001 == 30000 * u64::from(d)
                        || u64::from(n) * 1001 == 60000 * u64::from(d)
                })
            {
                return Err("iXML DF requires a declared 30000/1001 or 60000/1001 clock".into());
            }
        }
        report["speed"] = fields;
    }
    if let Some(list) = tree.get("TRACK_LIST") {
        list.unique(Some("TRACK"))?;
        list.allow(&["TRACK_COUNT", "TRACK"], &mut blocked);
        let n = integer(list.required("TRACK_COUNT")?, "TRACK_COUNT")? as usize;
        if n != usize::from(f.channels) {
            return Err("iXML TRACK_COUNT differs from actual native channel count".into());
        }
        let mut physical = BTreeSet::new();
        let mut logical = BTreeSet::new();
        let mut tracks = Vec::new();
        for tr in list.children.iter().filter(|v| v.name == "TRACK") {
            tr.unique(None)?;
            tr.allow(TRACK, &mut blocked);
            let fields = tr.fields(TRACK)?;
            let c = integer(tr.required("CHANNEL_INDEX")?, "CHANNEL_INDEX")?;
            let i = integer(tr.required("INTERLEAVE_INDEX")?, "INTERLEAVE_INDEX")?;
            if c == 0 || i == 0 || i as usize > n || !physical.insert(i) || !logical.insert(c) {
                return Err("ambiguous iXML recorder/interleave channel map".into());
            }
            let mut record = json!({"channel_index":c,"interleave_index":i});
            record["name"] = fields.get("NAME").cloned().unwrap_or(Value::Null);
            record["function"] = fields.get("FUNCTION").cloned().unwrap_or(Value::Null);
            tracks.push((i, record));
        }
        if tracks.len() != n {
            return Err("incomplete actual iXML TRACK_LIST".into());
        }
        tracks.sort_by_key(|e| e.0);
        report["tracks"] = json!(tracks.into_iter().map(|(_, v)| v).collect::<Vec<_>>());
    } else {
        // Do not infer track names or recorder channel numbers from WAVE.
        report["tracks"] = Value::Null;
        blocked.push("iXML has no explicit native TRACK_LIST".into());
    }
    if let Some(u) = tree.get("USER") {
        u.unique(None)?;
        u.allow(USER, &mut blocked);
        report["recorder"] = u.fields(USER)?;
    }
    if let Some(h) = tree.get("HISTORY") {
        h.unique(None)?;
        h.allow(HISTORY, &mut blocked);
        report["history"] = h.fields(HISTORY)?;
    }
    if let Some(l) = tree.get("LOUDNESS") {
        l.unique(None)?;
        l.allow(LOUDNESS, &mut blocked);
        report["source_loudness_metadata"] = l.fields(LOUDNESS)?;
    }
    if let Some(x) = tree.get("BEXT") {
        x.unique(None)?;
        x.allow(BEXT, &mut blocked);
        let fields = x.fields(BEXT)?;
        if pair(x, "BWF_TIME_REFERENCE_LOW", "BWF_TIME_REFERENCE_HIGH")?
            .is_some_and(|v| v != b.reference)
        {
            return Err(
                "iXML BEXT timestamp conflicts with authoritative BWF TimeReference".into(),
            );
        }
        for (key, actual) in [
            ("BWF_DESCRIPTION", &b.description),
            ("BWF_ORIGINATOR", &b.originator),
            ("BWF_ORIGINATOR_REFERENCE", &b.originator_reference),
            ("BWF_ORIGINATION_DATE", &b.date),
            ("BWF_ORIGINATION_TIME", &b.time),
        ] {
            if x.value(key)
                .is_some_and(|v| v.trim_end() != actual.trim_end())
            {
                return Err(format!("iXML {key} disagrees with actual BWF bext"));
            }
        }
        if let Some(v) = x.value("BWF_VERSION") {
            let t = v.trim();
            if integer(t.strip_suffix(".0").unwrap_or(t), "BWF_VERSION")? != u32::from(b.version) {
                return Err("iXML BWF_VERSION mismatch".into());
            }
        }
        report["bext_mirror"] = fields;
    }
    Ok(Meta {
        tree,
        report,
        blocked,
    })
}
impl Meta {
    /// A selected recorder input becomes one physical PCM column, not a
    /// different recorder input. Preserve the actual channel index, name
    /// and function; only the derived file's interleave index changes.
    pub fn derived_channel(
        mut self,
        physical: u32,
        reference: u64,
        src_name: &str,
        dst_name: &str,
        new_uid: Option<&str>,
        new_originator_reference: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        if !self.blocked.is_empty() {
            return Err(format!(
                "unsafe iXML channel expansion metadata: {}",
                self.blocked.join("; ")
            ));
        }
        let list = self
            .tree
            .mutate("TRACK_LIST")
            .ok_or("production channel expansion requires complete iXML TRACK_LIST")?;
        let mut selected = None;
        for tr in list.children.iter().filter(|t| t.name == "TRACK") {
            if integer(tr.required("INTERLEAVE_INDEX")?, "INTERLEAVE_INDEX")? == physical {
                if selected.replace(tr.clone()).is_some() {
                    return Err("ambiguous iXML physical track".into());
                }
            }
        }
        let mut track = selected.ok_or("requested physical column missing from iXML TRACK_LIST")?;
        track.replace("INTERLEAVE_INDEX", Some("1".into()));
        list.children = vec![Element::leaf("TRACK_COUNT", "1".into()), track];
        self.derived(
            reference,
            src_name,
            dst_name,
            new_uid,
            new_originator_reference,
        )
    }
    pub fn derived(
        mut self,
        reference: u64,
        src_name: &str,
        dst_name: &str,
        new_uid: Option<&str>,
        new_originator_reference: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        if !self.blocked.is_empty() {
            return Err(format!(
                "unsafe iXML trim metadata: {}",
                self.blocked.join("; ")
            ));
        }
        let parent_uid = self.tree.value("FILE_UID").map(str::to_owned);
        let ancestor_uid = self.tree.get("HISTORY").and_then(|h| h.value("PARENT_UID"));
        if new_uid.is_some_and(|v| {
            Some(v) == parent_uid.as_deref().map(str::trim)
                || Some(v) == ancestor_uid.map(str::trim)
        }) {
            return Err("new iXML FILE_UID must differ from source and known parent".into());
        }
        self.tree.replace("FILE_UID", new_uid.map(str::to_owned));
        if let Some(s) = self.tree.mutate("SPEED") {
            if s.get("TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO").is_some() {
                s.replace(
                    "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO",
                    Some((reference as u32).to_string()),
                );
                s.replace(
                    "TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI",
                    Some((reference >> 32).to_string()),
                );
            }
        }
        if let Some(x) = self.tree.mutate("BEXT") {
            if x.get("BWF_TIME_REFERENCE_LOW").is_some() {
                x.replace(
                    "BWF_TIME_REFERENCE_LOW",
                    Some((reference as u32).to_string()),
                );
                x.replace(
                    "BWF_TIME_REFERENCE_HIGH",
                    Some((reference >> 32).to_string()),
                );
            }
            if x.get("BWF_ORIGINATOR_REFERENCE").is_some() {
                x.replace(
                    "BWF_ORIGINATOR_REFERENCE",
                    new_originator_reference.map(str::to_owned),
                );
            }
        }
        self.tree
            .children
            .retain(|x| x.name != "HISTORY" && x.name != "LOUDNESS");
        let mut history = vec![
            Element::leaf("ORIGINAL_FILENAME", dst_name.to_owned()),
            Element::leaf("PARENT_FILENAME", src_name.to_owned()),
        ];
        if let Some(uid) = parent_uid {
            history.push(Element::leaf("PARENT_UID", uid))
        }
        self.tree.children.push(Element {
            name: "HISTORY".into(),
            value: None,
            children: history,
        });
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        self.tree.render(&mut out);
        out.push('\n');
        Ok(out.into_bytes())
    }
}
