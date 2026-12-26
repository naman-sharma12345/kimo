//! U1: names, roles and tags. `set_meta` writes them, `find` queries them, `resolve_ref` turns "@name" into an id.
//! Names are optional, unique per kind (clip / track), and never required: every tool keeps accepting plain ids.
use super::kit::*;
use crate::commands::Session;

pub const MAX_FIND: usize = 500;
/// Clip colour labels (FEATURES.md L85 "clip labels/colors") -- Resolve/Premiere-style bin organisation colours.
/// Stored as a single reserved `color:<name>` tag (not a new Clip field), so it rides the existing tags
/// mechanism/serialization exactly; `set_meta`'s `color` param and `find`'s `color` field/filter are sugar over it.
pub const COLOR_LABELS: &[&str] = &["red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink", "gray"];
fn check_color(s: &str) -> Result<(), String> { if COLOR_LABELS.contains(&s) { Ok(()) } else { Err(format!("invalid_value: color '{s}' not recognised. Valid: {}", COLOR_LABELS.join(", "))) } }
fn color_tag(c: &str) -> String { format!("color:{c}") }
/// The clip's colour label, if any, read back out of its tags.
pub fn clip_color(tags: &[String]) -> Option<String> { tags.iter().find_map(|t| t.strip_prefix("color:").map(String::from)) }
fn name_ok(s: &str, extra: &str) -> bool { !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c) || extra.contains(c)) }
fn check_name(s: &str) -> Result<(), String> { if name_ok(s, "") { Ok(()) } else { Err(format!("invalid_name: '{s}' must be 1..64 characters from A-Z a-z 0-9 _ . - (no leading @, no spaces)")) } }
fn check_tag(s: &str) -> Result<(), String> { if name_ok(s, ":=") { Ok(()) } else { Err(format!("invalid_name: tag '{s}' must be 1..64 characters from A-Z a-z 0-9 _ . - : =")) } }

fn lev(a: &str, b: &str) -> usize { let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect()); let mut d: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() { let mut prev = d[0]; d[0] = i; for j in 1..=b.len() { let t = d[j]; d[j] = (d[j] + 1).min(d[j - 1] + 1).min(prev + (a[i - 1] != b[j - 1]) as usize); prev = t; } } d[b.len()] }
/// (id, name) pairs of one kind, in timeline order.
fn named(p: &crate::model::Project, kind: &str) -> Vec<(String, String)> {
    if kind == "track" { p.tracks.iter().filter(|t| !t.name.is_empty()).map(|t| (t.id.clone(), t.name.clone())).collect() }
    else { p.tracks.iter().flat_map(|t| t.clips.iter()).filter_map(|c| c.name.as_ref().map(|n| (c.id.clone(), n.clone()))).collect() } }
/// Resolve a reference of `kind` ("clip" or "track"): a plain id passes through unchanged; "@name" becomes the id.
/// Errors: name_not_found (with the nearest names) and ambiguous_name (only possible in projects that predate uniqueness).
pub fn resolve_ref(p: &crate::model::Project, kind: &str, r: &str) -> Result<String, String> {
    let Some(name) = r.strip_prefix('@') else { return Ok(r.to_string()) };
    let all = named(p, kind); let hits: Vec<&(String, String)> = all.iter().filter(|(_, n)| n == name).collect();
    match hits.len() { 1 => Ok(hits[0].0.clone()),
        0 => { let mut near: Vec<(usize, &str)> = all.iter().map(|(_, n)| (lev(n, name), n.as_str())).collect(); near.sort(); near.truncate(3);
            Err(format!("name_not_found: no {kind} named '{name}'. Nearest: {}", if near.is_empty() { format!("(no {kind} has a name yet; set one with set_meta)") } else { near.iter().map(|(_, n)| format!("@{n}")).collect::<Vec<_>>().join(", ") })) }
        _ => Err(format!("ambiguous_name: {} {kind}s are named '{name}' ({}). Use an id.", hits.len(), hits.iter().map(|h| h.0.as_str()).collect::<Vec<_>>().join(", "))) } }

fn str_list(a: &Value, k: &str) -> Result<Option<Vec<String>>, String> { match a.get(k) { None | Some(Value::Null) => Ok(None), Some(Value::Array(v)) => v.iter().map(|x| x.as_str().map(String::from).ok_or_else(|| format!("{k} must be an array of strings"))).collect::<Result<Vec<_>, _>>().map(Some), _ => Err(format!("{k} must be an array of strings")) } }
fn set_meta(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let kind = a.get("target").and_then(|v| v.as_str()).unwrap_or("clip"); if !["clip", "track"].contains(&kind) { return Err("target is not allowed. Valid: clip, track".into()); }
    let id = resolve_ref(&ss.project, kind, str_arg(a, "id")?)?;
    // validate everything before touching anything
    let name = match a.get("name") { None => None, Some(Value::Null) => Some(None), Some(Value::String(s)) => { check_name(s)?; Some(Some(s.clone())) } _ => return Err("name must be a string or null (clear)".into()) };
    let role = match a.get("role") { None => None, Some(Value::Null) => Some(None), Some(Value::String(s)) => { check_name(s)?; Some(Some(s.clone())) } _ => return Err("role must be a string or null (clear)".into()) };
    let color = match a.get("color") { None => None, Some(Value::Null) => Some(None), Some(Value::String(s)) => { check_color(s)?; Some(Some(s.clone())) } _ => return Err("color must be a string or null (clear)".into()) };
    let (tags, add, rem) = (str_list(a, "tags")?, str_list(a, "add_tags")?, str_list(a, "remove_tags")?);
    for t in tags.iter().chain(add.iter()).flatten() { check_tag(t)?; }
    if kind == "track" && (role.is_some() || color.is_some() || tags.is_some() || add.is_some() || rem.is_some()) { return Err("tracks only carry a name; role, color and tags are for clips".into()); }
    if let Some(Some(n)) = &name { if named(&ss.project, kind).iter().any(|(i, x)| x == n && *i != id) { return Err(format!("name_taken: '{n}' is already used by another {kind}")); } }
    if kind == "track" { let t = ss.project.tracks.iter_mut().find(|t| t.id == id).ok_or_else(|| format!("no track '{id}'"))?; if let Some(n) = name { t.name = n.unwrap_or_default(); } return Ok(json!({"target": "track", "id": id, "name": t.name})); }
    let c = ss.project.find_clip_mut(&id).ok_or_else(|| format!("no clip '{id}'"))?;
    if let Some(n) = name { c.name = n; } if let Some(r) = role { c.role = r; }
    if let Some(t) = tags { let mut v = t; v.dedup(); c.tags = v; } if let Some(add) = add { for t in add { if !c.tags.contains(&t) { c.tags.push(t); } } } if let Some(rem) = rem { c.tags.retain(|t| !rem.contains(t)); }
    if let Some(col) = color { c.tags.retain(|t| !t.starts_with("color:")); if let Some(col) = col { c.tags.push(color_tag(&col)); } }
    Ok(json!({"target": "clip", "id": id, "name": c.name, "role": c.role, "tags": c.tags, "color": clip_color(&c.tags)}))
}
fn glob(pat: &str, s: &str) -> bool { let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect()); let (mut pi, mut ti, mut star, mut mark) = (0, 0, usize::MAX, 0);
    while ti < t.len() { if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) { pi += 1; ti += 1; } else if pi < p.len() && p[pi] == '*' { star = pi; mark = ti; pi += 1; } else if star != usize::MAX { pi = star + 1; mark += 1; ti = mark; } else { return false; } }
    while pi < p.len() && p[pi] == '*' { pi += 1; } pi == p.len() }
/// Both query entrypoints use the same ordering, revision checks and pagination.
/// No partial selector is ever submitted to a batch (see batch_expand).
pub(crate) struct QueryPage {
    pub offset: usize,
    pub limit: usize,
    revision: String,
}
pub(crate) fn reject_unknown_query(tool: &str, a: &Value) -> Result<(), String> {
    if !a.is_object() { return Err(format!("invalid_filter: {tool} arguments must be an object")); }
    let unknown = crate::commands::unknown_args(tool, a);
    if let Some(k) = unknown.first() { return Err(format!("invalid_filter: unknown argument '{k}' for {tool}")); }
    Ok(())
}
pub(crate) fn optional_string(a: &Value, k: &str) -> Result<Option<String>, String> {
    match a.get(k) { None | Some(Value::Null) => Ok(None), Some(Value::String(s)) => Ok(Some(s.clone())), _ => Err(format!("{k} must be a string")) }
}
pub(crate) fn query_track(ss: &Session, a: &Value) -> Result<Option<String>, String> {
    let Some(r) = optional_string(a, "track")? else { return Ok(None); };
    let id = resolve_ref(&ss.project, "track", &r)?;
    if !ss.project.tracks.iter().any(|t| t.id == id) { return Err(format!("no such track '{id}'")); }
    Ok(Some(id))
}
impl QueryPage {
    pub(crate) fn parse(ss: &Session, a: &Value) -> Result<Self, String> {
        let limit = match a.get("limit") {
            None | Some(Value::Null) => 100,
            Some(v) => v.as_u64().filter(|n| (1..=MAX_FIND as u64).contains(n)).ok_or_else(|| format!("limit must be an integer 1..{MAX_FIND}"))? as usize,
        };
        let offset = match a.get("offset") {
            None | Some(Value::Null) => 0,
            Some(v) => v.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or("offset must be a nonnegative integer")?,
        };
        let expected = optional_string(a, "expect_revision")?;
        if offset > 0 && expected.is_none() { return Err("project_drift: nonzero offset needs expect_revision from the previous query, to avoid skipping clips on a changed timeline".into()); }
        let revision = super::batch::revision(ss);
        if let Some(want) = expected {
            if want != revision { return Err(format!("project_drift: query revision no longer matches live revision {revision}; restart the query at offset 0")); }
        }
        Ok(Self { offset, limit, revision })
    }
    pub(crate) fn includes(&self, index: usize) -> bool {
        index >= self.offset && index - self.offset < self.limit
    }
    pub(crate) fn append(&self, out: &mut Value, total: usize, count: usize) {
        let next = self.offset.saturating_add(count);
        out["offset"] = json!(self.offset);
        out["count"] = json!(count);
        out["total"] = json!(total);
        out["truncated"] = json!(next < total);
        out["next_offset"] = if next < total { json!(next) } else { Value::Null };
        out["revision"] = json!(self.revision);
    }
}
/// Legacy find uses touching/closed boundaries; the new mode uses [start,end)
/// for editorial scopes. Absorb only arithmetic dust in seconds at exact cuts;
/// the tolerance is far below one frame at every supported frame rate.
pub(crate) struct TimeWindow { lo: f64, hi: f64, half_open: bool }
impl TimeWindow {
    pub(crate) fn parse(a: &Value, default_half_open: bool) -> Result<Option<Self>, String> {
        let mode = optional_string(a, "range_mode")?;
        let half_open = match mode.as_deref() {
            None => default_half_open, Some("half_open") => true, Some("inclusive") => false,
            _ => return Err("range_mode must be inclusive or half_open".into()),
        };
        match a.get("time_range") {
            None | Some(Value::Null) => if mode.is_some() { Err("range_mode requires time_range".into()) } else { Ok(None) },
            Some(v) => {
                let (lo, hi) = v.as_array().filter(|x| x.len() == 2).and_then(|x| Some((x[0].as_f64()?, x[1].as_f64()?))).filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi).ok_or("time_range must be [start, end] seconds with start <= end")?;
                Ok(Some(Self { lo, hi, half_open }))
            }
        }
    }
    pub(crate) fn overlaps(&self, start: f64, duration: f64) -> bool {
        let end = start + duration;
        if self.half_open {
            // Strictly positive overlap, including for an empty interval or a zero-duration clip.
            // The tiny tolerance prevents 0.1+0.2 > 0.3 from selecting a touching neighbor.
            let lo = start.max(self.lo);
            let hi = end.min(self.hi);
            hi - lo > 1e-9
        } else { end >= self.lo && start <= self.hi }
    }
}
fn find(ss: &mut Session, a: &Value) -> Result<Value, String> {
    reject_unknown_query("find", a)?;
    let kind = optional_string(a, "kind")?.unwrap_or_else(|| "clip".into());
    if !["clip", "track"].contains(&kind.as_str()) { return Err("kind is not allowed. Valid: clip, track".into()); }
    let opt = |key: &str| optional_string(a, key);
    let (name, name_glob, role, tag, source_kind, text, color, has_effect) = (opt("name")?, opt("name_glob")?, opt("role")?, opt("tag")?, opt("source_kind")?, opt("text_contains")?, opt("color")?, opt("has_effect")?);
    if let Some(c) = &color { check_color(c)?; }
    if kind == "track" {
        for k in ["role", "tag", "track", "source_kind", "text_contains", "color", "has_effect", "time_range", "range_mode"] {
            if a.get(k).is_some_and(|v| !v.is_null()) { return Err(format!("{k} only applies to clips, not tracks")); }
        }
    }
    let range = TimeWindow::parse(a, false)?;
    let track = query_track(ss, a)?;
    let page = QueryPage::parse(ss, a)?;
    let (mut out, mut total) = (Vec::new(), 0usize);
    let named = |n: &str| !name.as_ref().is_some_and(|x| x != n) && !name_glob.as_ref().is_some_and(|g| !glob(g, n));
    if kind == "track" {
        for t in &ss.project.tracks {
            if !named(&t.name) { continue; }
            if page.includes(total) { out.push(json!({"kind":"track","id":t.id,"name":t.name,"clips":t.clips.len()})); }
            total += 1;
        }
    } else {
        let lowercase_text = text.as_ref().map(|x| x.to_lowercase());
        let source_type = |src: &crate::model::Source| serde_json::to_value(src).ok().and_then(|v| v.get("type").and_then(|x| x.as_str().map(String::from))).unwrap_or_default();
        for t in &ss.project.tracks {
            if track.as_ref().is_some_and(|x| x != &t.id) { continue; }
            for c in &t.clips {
                if !named(c.name.as_deref().unwrap_or_default())
                    || role.as_ref().is_some_and(|r| c.role.as_ref() != Some(r))
                    || tag.as_ref().is_some_and(|x| !c.tags.contains(x))
                    || range.as_ref().is_some_and(|r| !r.overlaps(c.start, c.duration))
                    || has_effect.as_ref().is_some_and(|k| !c.effects.iter().any(|e| e.kind == *k)) { continue; }
                let cc = c.tags.iter().find_map(|t| t.strip_prefix("color:"));
                if color.as_deref().is_some_and(|w| cc != Some(w)) { continue; }
                if let Some(x) = &lowercase_text {
                    if !matches!(&c.source, crate::model::Source::Text { text, .. } if text.to_lowercase().contains(x)) { continue; }
                }
                // Avoid serializing all skipped sources (a precomp can itself contain a large nested timeline).
                let sk = source_kind.as_ref().map(|_| source_type(&c.source));
                if source_kind.as_ref().is_some_and(|k| sk.as_ref() != Some(k)) { continue; }
                if page.includes(total) {
                    let kinds: Vec<&str> = c.effects.iter().map(|e| e.kind.as_str()).collect();
                    out.push(json!({"kind":"clip","id":c.id,"name":c.name,"role":c.role,"tags":c.tags,"color":cc,"track":t.id,"start":c.start,"end":c.start+c.duration,"source_type":sk.unwrap_or_else(|| source_type(&c.source)),"effects":kinds}));
                }
                total += 1;
            }
        }
    }
    let count = out.len();
    let mut response = json!({"matches":out});
    page.append(&mut response, total, count);
    Ok(response)
}
pub fn commands() -> Vec<Command> { vec![
    Command { name: "set_meta", description: "Give a clip or track a name, and a clip a role, a colour label and tags, so later calls can say \"@name\" instead of an id. target clip (default) or track; id may be an id or @name. name: 1..64 characters of A-Z a-z 0-9 _ . - and unique among clips (or tracks); null clears. role: same characters, free label. color: a bin colour label (red, orange, yellow, green, cyan, blue, purple, pink, gray; null clears) -- stored as a reserved tag, shows up in find's output and color filter. tags replaces the tag list; add_tags / remove_tags edit it (tags may also contain : and =, e.g. lint:allow_bleed; a color:* tag is managed by `color`, not tags). Errors: name_taken, invalid_name, invalid_value, name_not_found, ambiguous_name. Tracks carry only a name. Nothing is required: ids keep working everywhere.", mutates: true,
        schema: obj(vec![("target", json!({"type":"string","enum":["clip","track"]})), ("id", s("clip or track id, or @name")), ("name", json!({"type":["string","null"]})), ("role", json!({"type":["string","null"]})), ("color", json!({"type":["string","null"],"enum":["red","orange","yellow","green","cyan","blue","purple","pink","gray",null],"description":"bin colour label; null clears"})), ("tags", json!({"type":"array","items":{"type":"string"}})), ("add_tags", json!({"type":"array","items":{"type":"string"}})), ("remove_tags", json!({"type":"array","items":{"type":"string"}}))], &["id"]), run: set_meta },
    Command { name: "find", description: "Read-only clip/track search with stable pagination. Clip filters include name, role, tag, track, source kind, effect, text and time. name_glob accepts * and ?. time_range defaults to inclusive (legacy); range_mode half_open excludes touching cuts. Track search accepts name filters only. limit defaults to 100 (max 500). For the next page pass the returned next_offset as offset and revision as expect_revision. Nonzero offset requires the revision. Same filters and revision yield the same order. Unknown filters fail rather than broadening the selection.", mutates: false,
        schema: obj(vec![("kind", json!({"type":"string","enum":["clip","track"]})), ("name", s("exact name")), ("name_glob", s("name pattern with * and ?")), ("role", s("exact role")), ("color", s("bin colour label: red, orange, yellow, green, cyan, blue, purple, pink, gray")), ("tag", s("tag the clip carries")), ("track", s("track id or @name")), ("source_kind", s("source type")), ("has_effect", s("effect kind the clip must carry, e.g. 'glow' (clips only)")), ("time_range", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})), ("text_contains", s("substring of a text clip's text")), ("range_mode", json!({"type":"string","enum":["inclusive","half_open"]})), ("limit", json!({"type":"integer","minimum":1,"maximum":500})), ("offset", json!({"type":"integer","minimum":0})), ("expect_revision", s("revision from the previous query; required for nonzero offset"))], &[]), run: find },
] }
