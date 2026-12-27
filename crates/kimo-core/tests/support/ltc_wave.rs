//! Independent standards-based PCM test signal author. No decoder functions
//! or recovered clock values used to construct the expected source samples.
use std::{fs::File, io::Write, path::Path};
#[derive(Clone, Debug)]
pub struct AuthoredWord {
    pub label: String,
    pub start_sample: i64,
}
pub struct Signal {
    pub stereo: Vec<i16>,
    pub words: Vec<AuthoredWord>,
}
#[derive(Clone, Copy)]
pub struct Format {
    pub rate_num: i64,
    pub rate_den: i64,
    pub nominal: u8,
    pub drop: bool,
}
const SYNC: [bool; 16] = [
    false, false, true, true, true, true, true, true, true, true, true, true, true, true, false,
    true,
];
fn increment(tc: &mut [u8; 4], f: Format) {
    tc[3] += 1;
    if tc[3] >= f.nominal {
        tc[3] = 0;
        tc[2] += 1;
        if tc[2] == 60 {
            tc[2] = 0;
            tc[1] += 1;
            if tc[1] == 60 {
                tc[1] = 0;
                tc[0] = (tc[0] + 1) % 24;
            }
            if f.drop && tc[1] % 10 != 0 {
                tc[3] = 2;
            }
        }
    }
}
fn label(tc: [u8; 4], f: Format) -> String {
    format!(
        "{:02}:{:02}:{:02}{}{:02}",
        tc[0],
        tc[1],
        tc[2],
        if f.drop { ';' } else { ':' },
        tc[3]
    )
}
fn put(bits: &mut [bool; 80], offset: usize, count: usize, value: u8) {
    for i in 0..count {
        bits[offset + i] = (value >> i) & 1 != 0;
    }
}
fn code(tc: [u8; 4], f: Format, index: usize) -> [bool; 80] {
    let mut bits = [false; 80];
    let [h, m, s, v] = tc;
    for (o, n, x) in [
        (0, 4, v % 10),
        (8, 2, v / 10),
        (16, 4, s % 10),
        (24, 3, s / 10),
        (32, 4, m % 10),
        (40, 3, m / 10),
        (48, 4, h % 10),
        (56, 2, h / 10),
    ] {
        put(&mut bits, o, n, x);
    }
    bits[10] = f.drop;
    for (i, o) in [4, 12, 20, 28, 36, 44, 52, 60].into_iter().enumerate() {
        put(&mut bits, o, 4, ((index * 7 + i * 3) % 16) as u8);
    }
    bits[64..].copy_from_slice(&SYNC);
    let parity = if f.nominal == 25 { 59 } else { 27 };
    bits[parity] = false;
    if bits.iter().filter(|v| !**v).count() % 2 != 0 {
        bits[parity] = true;
    }
    bits
}
fn noise(state: &mut u32) -> i32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    (*state % 65521) as i32 - 32760
}
pub fn generate(
    f: Format,
    mut tc: [u8; 4],
    words: usize,
    phase: i64,
    channel: usize,
    inverted: bool,
    stretch_num: i64,
    stretch_den: i64,
) -> Signal {
    assert!(phase >= 0 && channel <= 1);
    let mut authored = Vec::new();
    let mut edges = Vec::new();
    let rational_sample = |half: usize| {
        let a = half as i128 * 48_000 * f.rate_den as i128 * stretch_num as i128;
        let b = f.rate_num as i128 * 160 * stretch_den as i128;
        phase + ((a + b / 2) / b) as i64
    };
    for i in 0..words {
        authored.push(AuthoredWord {
            label: label(tc, f),
            start_sample: rational_sample(i * 160),
        });
        let bits = code(tc, f, i);
        for (j, v) in bits.into_iter().enumerate() {
            edges.push(rational_sample(i * 160 + j * 2));
            if v {
                edges.push(rational_sample(i * 160 + j * 2 + 1));
            }
        }
        increment(&mut tc, f);
    }
    let end = rational_sample(words * 160);
    edges.push(end);
    let mut stereo = Vec::with_capacity(((end + 240) * 2) as usize);
    let mut e = 0usize;
    let mut sign = if inverted { 1 } else { -1 };
    let mut rng = 0x9bc2e315u32;
    for i in 0..end + 240 {
        while e < edges.len() && edges[e] == i {
            sign = -sign;
            e += 1;
        }
        let jitter = noise(&mut rng) % 85;
        let ltc = 900
            + jitter
            + if i >= phase && i < end {
                sign * 14_500
            } else {
                0
            };
        let program = noise(&mut rng) / 4;
        let p = if channel == 0 {
            [ltc as i16, program as i16]
        } else {
            [program as i16, ltc as i16]
        };
        stereo.extend(p);
    }
    Signal {
        stereo,
        words: authored,
    }
}
pub fn wav(path: &Path, signal: &Signal, sr: u32) {
    let bytes = (signal.stereo.len() * 2) as u32;
    let mut f = File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + bytes).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&sr.to_le_bytes()).unwrap();
    f.write_all(&(sr * 4).to_le_bytes()).unwrap();
    f.write_all(&4u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&bytes.to_le_bytes()).unwrap();
    for v in &signal.stereo {
        f.write_all(&v.to_le_bytes()).unwrap();
    }
}
