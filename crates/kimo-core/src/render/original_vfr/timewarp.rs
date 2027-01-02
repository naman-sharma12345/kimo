//! Authored original-native timewarp: a piecewise rational source-tick curve
//! evaluated on the exact record frame lattice. No inferred frame rate,
//! optical flow, neighboring-frame blend or separately timed audio.
use super::{authored, gcd, plan, prepare_identity, Binding, Clip, Project, Source};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_KEYS: usize = 4096;
const MAX_DEN: u32 = 1_000_000;
const MAX_TICK_NUM: i64 = (1i64 << 53) - 1;
const MAX_RECORD: u32 = 1_000_000;
const MAX_SPEED: i128 = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimewarpKey {
    pub record_frame: u32,
    pub source_tick_num: i64,
}

/// The complete original authored curve plus a retained half-open record
/// window. Splitting clips duplicates the same immutable curve and changes
/// only the integer window; no key is rounded or reinterpolated at a cut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeTimewarp {
    asset_id: String,
    original_sha256: String,
    rate_num: i64,
    rate_den: i64,
    source_tb_num: i64,
    source_tb_den: i64,
    tick_den: u32,
    keys: Vec<TimewarpKey>,
    pub(crate) window_start: u32,
    pub(crate) window_count: u32,
}

impl NativeTimewarp {
    fn new(
        b: &Binding,
        asset_id: &str,
        rate_num: i64,
        rate_den: i64,
        tick_den: u32,
        keys: Vec<TimewarpKey>,
        count: u32,
    ) -> Result<Self, String> {
        let map = Self {
            asset_id: asset_id.to_owned(),
            original_sha256: b.original_sha256.clone(),
            rate_num,
            rate_den,
            source_tb_num: b.source_time_base_num,
            source_tb_den: b.source_time_base_den,
            tick_den,
            keys,
            window_start: 0,
            window_count: count,
        };
        map.validate(b, asset_id, rate_num, rate_den)?;
        if map.full_len() != count {
            return Err("new native timewarp's final key must equal the clip's exclusive record-frame extent".into());
        }
        Ok(map)
    }

    pub(super) fn validate(
        &self,
        b: &Binding,
        asset: &str,
        rate_num: i64,
        rate_den: i64,
    ) -> Result<(), String> {
        if self.asset_id != asset
            || self.original_sha256 != b.original_sha256
            || self.source_tb_num != b.source_time_base_num
            || self.source_tb_den != b.source_time_base_den
            || (self.rate_num, self.rate_den) != (rate_num, rate_den)
            || rate_num == 0
            || rate_den == 0
        {
            return Err(
                "native timewarp source identity or authored record/source clock differs".into(),
            );
        }
        if !(1..=MAX_DEN).contains(&self.tick_den)
            || !(2..=MAX_KEYS).contains(&self.keys.len())
            || self.keys[0].record_frame != 0
            || !(1..=MAX_RECORD).contains(&self.full_len())
            || self.window_count == 0
            || self
                .window_start
                .checked_add(self.window_count)
                .is_none_or(|n| n > self.full_len())
        {
            return Err(
                "native timewarp invalid bounded key inventory or retained record window".into(),
            );
        }
        let end = i128::from(b.exclusive_end_tick) * i128::from(self.tick_den);
        let mut common = i128::from(self.tick_den);
        for (i, k) in self.keys.iter().enumerate() {
            if !(0..=MAX_TICK_NUM).contains(&k.source_tick_num)
                || i128::from(k.source_tick_num) > end
                || (i + 1 < self.keys.len() && i128::from(k.source_tick_num) == end)
            {
                return Err(
                    "native timewarp source key is outside reviewed half-open native extent".into(),
                );
            }
            common = gcd(common, i128::from(k.source_tick_num));
        }
        if common != 1 {
            return Err(
                "native timewarp tick_den and source tick numerators must be globally reduced"
                    .into(),
            );
        }
        for keys in self.keys.windows(2) {
            let (a, z) = (&keys[0], &keys[1]);
            if z.record_frame <= a.record_frame {
                return Err("native timewarp record keys must be strictly increasing".into());
            }
            let delta = (i128::from(z.source_tick_num) - i128::from(a.source_tick_num)).abs();
            // Source seconds/record seconds, exact bound, signed direction
            // is deliberately unrestricted; a zero slope is a true hold.
            let lhs = delta * i128::from(self.source_tb_num) * i128::from(rate_num);
            let rhs = MAX_SPEED
                * i128::from(self.tick_den)
                * i128::from(z.record_frame - a.record_frame)
                * i128::from(self.source_tb_den)
                * i128::from(rate_den);
            if lhs > rhs {
                return Err(
                    "native timewarp interval exceeds bounded signed 16x source rate".into(),
                );
            }
        }
        Ok(())
    }

    pub(super) fn full_len(&self) -> u32 {
        self.keys.last().map_or(0, |k| k.record_frame)
    }

    pub(super) fn digest(&self) -> Result<String, String> {
        Ok(crate::deps::sha256_hex(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }

    /// Exact rational source tick at one retained record-frame coordinate.
    /// All interpolation is integer; no binary64 rounding at a key, reversal,
    /// hold or fractional native PTS boundary. Return the containing native
    /// half-open interval's floor tick (nonnegative by admission).
    pub(super) fn coordinate(&self, local: usize, end_tick: i64) -> Result<(i128, i128), String> {
        let j = u32::try_from(local).map_err(|_| "native timewarp record index overflow")?;
        if j >= self.window_count {
            return Err("native timewarp record index outside retained window".into());
        }
        let j = self
            .window_start
            .checked_add(j)
            .ok_or("native timewarp record cursor overflow")?;
        let n = self.keys.partition_point(|k| k.record_frame <= j);
        if n == 0 || n >= self.keys.len() {
            return Err("native timewarp missing enclosing source segment".into());
        }
        let (a, z) = (&self.keys[n - 1], &self.keys[n]);
        let span = i128::from(z.record_frame - a.record_frame);
        let interval = i128::from(j - a.record_frame);
        let num = i128::from(a.source_tick_num) * span
            + (i128::from(z.source_tick_num) - i128::from(a.source_tick_num)) * interval;
        let den = span * i128::from(self.tick_den);
        if num < 0 || num >= i128::from(end_tick) * den {
            return Err("native timewarp selected source outside half-open native extent".into());
        }
        Ok((num, den))
    }
    pub(super) fn tick(&self, local: usize, end_tick: i64) -> Result<i64, String> {
        let (num, den) = self.coordinate(local, end_tick)?;
        i64::try_from(num / den).map_err(|_| "native timewarp native tick overflow".into())
    }
}

pub(super) fn contains(c: &Clip) -> bool {
    c.native_vfr_timewarp.is_some()
        || matches!(&c.source,Source::Precomp{tracks,..} if tracks_have(tracks))
}
pub(super) fn tracks_have(tracks: &[crate::model::Track]) -> bool {
    tracks.iter().flat_map(|t| &t.clips).any(|c| contains(c))
}

pub(crate) fn trim(
    p: &Project,
    c: &Clip,
    source_in: Option<f64>,
    duration: Option<f64>,
) -> Result<Option<u32>, String> {
    let Some(map) = &c.native_vfr_timewarp else {
        return Ok(None);
    };
    if source_in.is_some() {
        return Err("native timewarp has an absolute source-tick curve; replace its keys instead of trimming generic source in".into());
    }
    let Some(duration) = duration else {
        return Ok(None);
    };
    let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
    let count = authored(
        duration,
        i128::from(rate.den),
        i128::from(rate.num),
        i128::from(MAX_RECORD),
        "native timewarp trimmed record duration",
    )?;
    let count = u32::try_from(count).map_err(|_| "native timewarp trimmed length overflow")?;
    if count == 0
        || map
            .window_start
            .checked_add(count)
            .is_none_or(|v| v > map.full_len())
    {
        return Err("native timewarp trim exceeds the original authored retained curve".into());
    }
    Ok(Some(count))
}

/// The MCP numeric sandbox bounds numeric argument magnitude. Large
/// exact native tick coordinates travel as canonical unsigned decimal
/// strings instead of bypassing the bound or rounding a floating value.
/// Persisted keys still use the canonical typed i64 representation.
fn exact_tick_arg(v: &Value, label: &str) -> Result<i64, String> {
    if let Some(n) = v.as_i64() {
        if (0..=100_000_000).contains(&n) {
            return Ok(n);
        }
        return Err(format!(
            "{label}: use canonical unsigned decimal string for large exact ticks"
        ));
    }
    let text = v
        .as_str()
        .ok_or_else(|| format!("{label}: expected integer or canonical unsigned decimal string"))?;
    if text.is_empty()
        || text.len() > 16
        || !text.bytes().all(|b| b.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return Err(format!(
            "{label}: expected canonical unsigned decimal string"
        ));
    }
    text.parse::<i64>()
        .ok()
        .filter(|n| (0..=MAX_TICK_NUM).contains(n))
        .ok_or_else(|| format!("{label}: exact native tick outside safe integer range"))
}

fn parse_keys(raw: &Value) -> Result<Vec<TimewarpKey>, String> {
    let rows = raw
        .as_array()
        .filter(|k| (2..=MAX_KEYS).contains(&k.len()))
        .ok_or("native timewarp explicit bounded key array required")?;
    rows.iter()
        .map(|row| {
            let obj = row
                .as_object()
                .filter(|o| {
                    o.len() == 2
                        && o.contains_key("record_frame")
                        && o.contains_key("source_tick_num")
                })
                .ok_or("native timewarp key requires exactly record_frame and source_tick_num")?;
            let record_frame = obj["record_frame"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|n| *n <= MAX_RECORD)
                .ok_or("native timewarp key record_frame must be a bounded integer")?;
            let source_tick_num =
                exact_tick_arg(&obj["source_tick_num"], "native timewarp source_tick_num")?;
            Ok(TimewarpKey {
                record_frame,
                source_tick_num,
            })
        })
        .collect()
}

/// Atomic timeline authoring; the existing binding remains the independent
/// native source inventory. Explicitly clear with an actual native integer
/// tick to avoid a surprising fallback to generic source time zero.
pub(crate) fn configure(p: &Project, a: &Value) -> Result<(Project, Value), String> {
    let fields = a
        .as_object()
        .ok_or("native timewarp arguments must be an object")?;
    if fields.keys().any(|k| {
        !matches!(
            k.as_str(),
            "clip_id" | "enabled" | "tick_den" | "keys" | "native_in_tick"
        )
    }) {
        return Err("unknown native timewarp argument".into());
    }
    let id = a["clip_id"]
        .as_str()
        .ok_or("native timewarp clip_id required")?;
    let enable = a["enabled"]
        .as_bool()
        .ok_or("native timewarp explicit enabled boolean required")?;
    let (ti, ci) = p
        .tracks
        .iter()
        .enumerate()
        .find_map(|(ti, t)| t.clips.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
        .ok_or("native timewarp requires a top-level picture clip")?;
    if p.tracks[ti].locked {
        return Err("native timewarp clip is on a locked track".into());
    }
    let c = &p.tracks[ti].clips[ci];
    let Source::Media { asset } = &c.source else {
        return Err("native timewarp requires original media picture".into());
    };
    let b = p
        .editorial
        .original_vfr
        .get(asset)
        .ok_or("native timewarp requires reviewed original-native VFR binding")?;
    if crate::av_link::is_member(p, id) {
        return Err("native timewarp cannot retime a persistent A/V-linked group; unlink the independent picture first".into());
    }
    if !super::decode_profile(p)?.is_managed() || p.auto_motion_blur != 0. {
        return Err(
            "native timewarp requires managed scene-linear project and auto_motion_blur=0".into(),
        );
    }
    let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
    let count = authored(
        c.duration,
        i128::from(rate.den),
        i128::from(rate.num),
        i128::from(MAX_RECORD),
        "native timewarp record duration",
    )?;
    let count = u32::try_from(count).map_err(|_| "native timewarp record count overflow")?;
    let mut candidate = p.clone();
    let next = candidate.tracks[ti].cm(ci);
    if enable {
        if a.get("native_in_tick").is_some() {
            return Err("native_in_tick is only for explicit timewarp clearing".into());
        }
        if c.speed != 1.
            || !matches!(c.time_mode, crate::model::TimeMode::Normal)
            || c.speed_curve.is_some()
            || c.analytic_speed_curve.is_some()
            || c.time_remap.is_some()
            || c.reverse_picture.is_some()
            || !c.speed_blend.is_off()
        {
            return Err("native timewarp cannot coexist with generic speed, reverse, freeze or time-remap controls".into());
        }
        let tick_den = a["tick_den"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("native timewarp explicit integer tick_den required")?;
        let keys = parse_keys(&a["keys"])?;
        let map = NativeTimewarp::new(b, asset, rate.num, rate.den, tick_den, keys, count)?;
        next.in_point = 0.;
        next.native_vfr_timewarp = Some(map);
    } else {
        if a.get("tick_den").is_some() || a.get("keys").is_some() {
            return Err("clearing native timewarp must not supply curve keys or tick_den".into());
        }
        if next.native_vfr_timewarp.is_none() {
            return Err("clip has no native timewarp to clear".into());
        }
        let tick = exact_tick_arg(
            &a["native_in_tick"],
            "clearing native timewarp requires explicit integer native_in_tick",
        )?;
        if tick >= b.exclusive_end_tick {
            return Err("clearing native timewarp requires explicit integer native_in_tick inside reviewed source".into());
        }
        next.in_point = tick as f64 * b.source_time_base_num as f64 / b.source_time_base_den as f64;
        next.native_vfr_timewarp = None;
    }
    super::validate_project(&candidate)?;
    // Source must still be the same actual bytes and full reviewed decoded
    // clock/ordinal inventory before the authored transaction can commit.
    prepare_identity(p, asset, b, &mut BTreeMap::new())?;
    let mapped = &candidate.tracks[ti].clips[ci];
    let clock = plan(&candidate, mapped, b)?;
    let first = clock.ordinal(b, 0)?;
    let last = clock.ordinal(b, clock.len - 1)?;
    let receipt = json!({"clip_id":id,"native_vfr_timewarp":enable,"record_frames":clock.len,
        "first_native_ordinal":first,"last_native_ordinal":last,
        "timewarp":mapped.native_vfr_timewarp,"source_tick_domain":"reviewed_original_native_pts",
        "selection":"exact_half_open_native_hold","frame_interpolation":false,"audio_retimed":false});
    Ok((candidate, receipt))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timewarp_exact_decimal_transport_avoids_large_number_sandbox_without_approximation() {
        assert_eq!(
            exact_tick_arg(&json!("492000001"), "source").unwrap(),
            492000001
        );
        assert_eq!(
            exact_tick_arg(&json!("9007199254740991"), "source").unwrap(),
            MAX_TICK_NUM
        );
        assert_eq!(
            exact_tick_arg(&json!(100000000), "source").unwrap(),
            100000000
        );
        for v in [
            json!(100000001),
            json!("0492000001"),
            json!("4.92e8"),
            json!("9007199254740992"),
            json!("-1"),
            json!(1.5),
            json!(" 1"),
        ] {
            assert!(exact_tick_arg(&v, "source").is_err());
        }
        let rows=parse_keys(&json!([{"record_frame":0,"source_tick_num":"492000001"},{"record_frame":20,"source_tick_num":"640000003"}])).unwrap();
        assert_eq!(rows[0].source_tick_num, 492000001);
        assert_eq!(
            serde_json::to_value(rows).unwrap()[1]["source_tick_num"],
            640000003
        );
    }
    #[test]
    fn timewarp_integer_interpolation_reverse_hold_and_retained_window() {
        let keys = [
            (0, 492),
            (3, 1042),
            (5, 1042),
            (9, 321),
            (12, 1683),
            (14, 2004),
        ]
        .into_iter()
        .map(|(record_frame, source_tick_num)| TimewarpKey {
            record_frame,
            source_tick_num,
        })
        .collect();
        let mut m = NativeTimewarp {
            asset_id: "asset".into(),
            original_sha256: "not-used-by-pure-tick".into(),
            rate_num: 24000,
            rate_den: 1001,
            source_tb_num: 1,
            source_tb_den: 1000,
            tick_den: 4,
            keys,
            window_start: 0,
            window_count: 14,
        };
        let got = (0..14)
            .map(|i| m.tick(i, 1200).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            got,
            [123, 168, 214, 260, 260, 260, 215, 170, 125, 80, 193, 307, 420, 460]
        );
        m.window_start = 7;
        m.window_count = 7;
        assert_eq!(
            (0..7).map(|i| m.tick(i, 1200).unwrap()).collect::<Vec<_>>(),
            got[7..]
        );
        assert!(m.tick(7, 1200).is_err());
    }
}
