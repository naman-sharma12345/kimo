//! Import a forward color transform from an IRIDAS/Resolve-style .cube.
//! A combined Resolve file stores the 1D shaper rows before the 3D lattice.
//! Each stage has its *own* input range. No color space is inferred.
use super::Lut;

type Rgb = [f32; 3];
type Domain = (Rgb, Rgb);
const UNIT: Domain = ([0.0; 3], [1.0; 3]);

pub(super) enum CubeTransform {
    Shaper(Shaper),
    Lattice(Lut),
    ShapedLattice(Shaper, Lut),
}

pub(super) struct Shaper {
    rows: Vec<Rgb>,
    domain: Domain,
}

impl Shaper {
    #[inline]
    fn sample(&self, rgb: Rgb) -> Rgb {
        let last = self.rows.len() - 1;
        std::array::from_fn(|c| {
            let (lo, hi) = (self.domain.0[c], self.domain.1[c]);
            let x = ((rgb[c] - lo) / (hi - lo)).clamp(0.0, 1.0) * last as f32;
            let i = x as usize;
            if i == last { return self.rows[last][c]; }
            let a = self.rows[i][c];
            a + (x - i as f32) * (self.rows[i + 1][c] - a)
        })
    }
}

impl CubeTransform {
    #[inline]
    pub(super) fn sample(&self, rgb: Rgb) -> Rgb {
        match self {
            Self::Shaper(s) => s.sample(rgb),
            Self::Lattice(l) => l.sample(rgb),
            Self::ShapedLattice(s, l) => l.sample(s.sample(rgb)),
        }
    }

    pub(super) fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 32 * 1024 * 1024 { return Err("LUT exceeds 32 MiB".into()); }
        let (mut n1, mut n3) = (0, 0);
        let (mut shaper, mut grid) = (Vec::new(), Vec::new());
        let (mut min, mut max, mut range1, mut range3) = (None, None, None, None);
        for (index, line) in text.lines().enumerate() {
            if index % 4096 == 0 { crate::guard::check(); }
            let mut fields = line.split('#').next().unwrap_or_default().split_whitespace();
            let Some(key) = fields.next() else { continue };
            let err = |reason: &str| format!("LUT line {}: {reason}", index + 1);
            let is_header = matches!(key, "TITLE" | "DOMAIN_MIN" | "DOMAIN_MAX"
                | "LUT_1D_SIZE" | "LUT_3D_SIZE" | "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE");
            if is_header && (!shaper.is_empty() || !grid.is_empty()) {
                return Err(err("headers must precede LUT data"));
            }
            match key {
                "TITLE" => continue,
                "LUT_1D_SIZE" | "LUT_3D_SIZE" => {
                    let is_1d = key == "LUT_1D_SIZE";
                    let n: usize = fields.next().and_then(|s| s.parse().ok())
                        .ok_or_else(|| err("invalid table size"))?;
                    if is_1d && n1 == 0 && (2..=65536).contains(&n) {
                        n1 = n;
                        reserve(&mut shaper, n)?;
                    } else if !is_1d && n3 == 0 && (2..=65).contains(&n) {
                        n3 = n;
                        reserve(&mut grid, n * n * n)?;
                    } else {
                        return Err(err("duplicate or unsupported size (1D: 2..65536; 3D: 2..65)"));
                    }
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let slot = if key == "DOMAIN_MIN" { &mut min } else { &mut max };
                    if slot.is_some() { return Err(err("duplicate domain")); }
                    *slot = Some([number(fields.next())?, number(fields.next())?, number(fields.next())?]);
                }
                "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                    let slot = if key == "LUT_1D_INPUT_RANGE" { &mut range1 } else { &mut range3 };
                    if slot.is_some() { return Err(err("duplicate stage range")); }
                    *slot = Some(([number(fields.next())?; 3], [number(fields.next())?; 3]));
                }
                _ => {
                    let row = [number(Some(key))?, number(fields.next())?, number(fields.next())?];
                    if shaper.len() < n1 { shaper.push(row); }
                    else if grid.len() < n3 * n3 * n3 { grid.push(row); }
                    else { return Err(err("undeclared or extra LUT row")); }
                }
            }
            if fields.next().is_some() { return Err(err("unexpected extra field")); }
        }

        if n1 + n3 == 0 || shaper.len() != n1 || grid.len() != n3*n3*n3 {
            return Err("LUT row count mismatch".into());
        }
        if (range1.is_some() && n1 == 0) || (range3.is_some() && n3 == 0) {
            return Err("LUT range declared for absent stage".into());
        }
        // DOMAIN_MIN/MAX describe one IRIDAS table, never an ambiguous stage
        // in a combined file. Resolve specifies separate scalar stage ranges.
        let has_domain = min.is_some() || max.is_some();
        if has_domain && ((n1 > 0 && n3 > 0) || range1.is_some() || range3.is_some()) {
            return Err("ambiguous DOMAIN_MIN/MAX with Resolve ranges or combined LUT".into());
        }
        let domain = (min.unwrap_or(UNIT.0), max.unwrap_or(UNIT.1));
        let d1 = checked(range1.unwrap_or(domain))?;
        let d3 = checked(range3.unwrap_or(domain))?;
        let s = Shaper { rows: shaper, domain: d1 };
        let l = Lut { n: n3, data: grid, min: d3.0, max: d3.1 };
        Ok(match (n1 > 0, n3 > 0) {
            (true, true) => Self::ShapedLattice(s, l),
            (true, false) => Self::Shaper(s),
            _ => Self::Lattice(l),
        })
    }
}

fn number(s: Option<&str>) -> Result<f32, String> {
    s.and_then(|s| s.parse::<f32>().ok()).filter(|x| x.is_finite() && x.abs() <= 1e6)
        .ok_or_else(|| "expected finite LUT number within +/-1e6".into())
}

fn checked(d: Domain) -> Result<Domain, String> {
    if (0..3).any(|c| d.1[c] - d.0[c] < 1e-6) { Err("invalid LUT domain".into()) }
    else { Ok(d) }
}

fn reserve(rows: &mut Vec<Rgb>, n: usize) -> Result<(), String> {
    crate::guard::reserve(n * std::mem::size_of::<Rgb>());
    rows.try_reserve_exact(n).map_err(|_| "LUT table allocation failed".into())
}
