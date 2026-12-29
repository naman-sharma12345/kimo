//! Exact continuous polygonal pupil integration for two explicitly
//! depth-ordered, calibrated parallel picture planes. The same aperture
//! coordinate governs both planes before front-over-back; no independent
//! blur-then-over, discrete aperture sampling or hidden source inference.
use std::collections::BTreeMap;
pub(super) const PROFILE: &str = "reviewed_correlated_polygonal_aperture_plate_v1";
pub(super) const MAX_WORK: usize = 240_000_000;
const MAX_DEFOCUS: f64 = 24.;
const MAX_CELLS: usize = 10_000;
const MAX_JOINT: usize = 160_000;
const CLOSURE: f64 = 2e-11;
type P = [f64; 2];
type O = [i32; 2];
#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    sum: f64,
    correction: f64,
}
impl Sum {
    fn add(&mut self, x: f64) {
        let t = self.sum + x;
        self.correction += if self.sum.abs() >= x.abs() {
            (self.sum - t) + x
        } else {
            (x - t) + self.sum
        };
        self.sum = t;
    }
    fn get(self) -> f64 {
        self.sum + self.correction
    }
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn orient(a: P, b: P, c: P) -> f64 {
    cross([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]])
}
fn signed_area(v: &[P]) -> f64 {
    if v.len() < 3 {
        return 0.;
    }
    let mut s = Sum::default();
    for i in 0..v.len() {
        s.add(cross(v[i], v[(i + 1) % v.len()]));
    }
    0.5 * s.get()
}
fn first_moments(v: &[P]) -> P {
    let mut s = [Sum::default(); 2];
    for i in 0..v.len() {
        let q = v[i];
        let r = v[(i + 1) % v.len()];
        let c = cross(q, r) / 6.;
        for k in 0..2 {
            s[k].add(c * (q[k] + r[k]));
        }
    }
    s.map(Sum::get)
}
#[derive(Debug)]
pub(super) struct Pupil {
    v: Vec<P>,
    area: f64,
    bounds: [P; 2],
    moment: P,
}
impl Pupil {
    pub(super) fn new(v: &[P]) -> Result<Self, String> {
        if !(3..=12).contains(&v.len()) || v.iter().flatten().any(|x| !(-1. ..=1.).contains(x)) {
            return Err(
                "aperture pupil needs 3..12 bounded finite normalized vertices in [-1,1]".into(),
            );
        }
        // Strong global convexity admission: every non-incident vertex
        // lies strictly left of every directed edge. No self-wrap, fold,
        // collinear near-ambiguity, duplicate vertex or arbitrary winding.
        for i in 0..v.len() {
            let j = (i + 1) % v.len();
            for k in 0..v.len() {
                if k != i && k != j && orient(v[i], v[j], v[k]) <= 1e-12 {
                    return Err("aperture pupil must be strictly convex counterclockwise, distinct vertices and unambiguous orientation".into());
                }
            }
        }
        let area = signed_area(v);
        if !(1e-5..=4.).contains(&area) {
            return Err(
                "aperture pupil physical area is unresolved or outside bounded profile".into(),
            );
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for q in v {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        Ok(Self {
            v: v.to_vec(),
            area,
            bounds: [lo, hi],
            moment: first_moments(v),
        })
    }
}
pub(super) fn validate_defocus(front: f64, back: f64) -> Result<(), String> {
    if !(-MAX_DEFOCUS..=MAX_DEFOCUS).contains(&front)
        || !(-MAX_DEFOCUS..=MAX_DEFOCUS).contains(&back)
        || front < back
    {
        return Err("aperture requires bounded finite signed front/back defocus in [-24,24] and front >= back for reviewed depth order".into());
    }
    Ok(())
}
fn events(lo: f64, hi: f64, k: [f64; 2]) -> Result<Vec<f64>, String> {
    let mut v = vec![lo, hi];
    for c in k {
        if c == 0. {
            continue;
        }
        let a = -c * lo;
        let b = -c * hi;
        let (l, h) = (a.min(b).ceil() as i32, a.max(b).floor() as i32);
        for j in l..=h {
            let x = -(j as f64) / c;
            if x > lo && x < hi {
                v.push(x);
            }
        }
    }
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| *a == *b);
    if v.windows(2)
        .any(|q| q[1] <= q[0] || !q[0].is_finite() || !q[1].is_finite())
    {
        return Err("aperture source knot partition unresolved".into());
    }
    Ok(v)
}
fn clip(v: &[P], axis: usize, bound: f64, lower: bool) -> Result<Vec<P>, String> {
    if v.is_empty() {
        return Ok(Vec::new());
    }
    let inside = |p: P| {
        if lower {
            p[axis] >= bound
        } else {
            p[axis] <= bound
        }
    };
    let mut out = Vec::with_capacity(v.len() + 2);
    let mut p = *v.last().unwrap();
    for &q in v {
        let (a, b) = (inside(p), inside(q));
        if a != b {
            let d = q[axis] - p[axis];
            let t = (bound - p[axis]) / d;
            if !(-1e-13..=1. + 1e-13).contains(&t) {
                return Err("aperture pupil clip intersection unresolved".into());
            }
            let mut r = [0.; 2];
            r[axis] = bound;
            let other = 1 - axis;
            r[other] = (q[other] - p[other]).mul_add(t.clamp(0., 1.), p[other]);
            out.push(r);
        }
        if b {
            out.push(q);
        }
        p = q;
    }
    // Exact adjacent duplicate vertices (at an existing clip boundary)
    // are harmless, but remove them before triangulation.
    out.dedup();
    if out.len() > 1 && out[0] == out[out.len() - 1] {
        out.pop();
    }
    if out.len() > 16 {
        return Err("aperture convex clipped vertex extent exceeded".into());
    }
    Ok(out)
}
fn rectangle(v: &[P], x: [f64; 2], y: [f64; 2]) -> Result<Vec<P>, String> {
    let q = clip(v, 0, x[0], true)?;
    let q = clip(&q, 0, x[1], false)?;
    let q = clip(&q, 1, y[0], true)?;
    clip(&q, 1, y[1], false)
}
fn sample_offsets(k: f64, mid: P) -> [O; 4] {
    let x = (-k * mid[0]).floor() as i32;
    let y = (-k * mid[1]).floor() as i32;
    [[x, y], [x + 1, y], [x + 1, y + 1], [x, y + 1]]
}
fn basis(k: f64, p: P, offset: O) -> Result<[f64; 4], String> {
    let u = -k * p[0] - f64::from(offset[0]);
    let v = -k * p[1] - f64::from(offset[1]);
    if !(-2e-11..=1. + 2e-11).contains(&u) || !(-2e-11..=1. + 2e-11).contains(&v) {
        return Err("aperture quadrature escaped source bilinear reconstruction patch".into());
    }
    let u = u.clamp(0., 1.);
    let v = v.clamp(0., 1.);
    Ok([(1. - u) * (1. - v), u * (1. - v), u * v, (1. - u) * v])
}
// Symmetric positive degree-four triangle quadrature (area-normalized).
// Two triplets of barycentric permutations integrate every polynomial
// of total degree <=4, thus the product of the two bilinear bases.
const A: f64 = 0.445_948_490_915_965;
const B: f64 = 0.108_103_018_168_070;
const C: f64 = 0.091_576_213_509_771;
const D: f64 = 0.816_847_572_980_458;
const W1: f64 = 0.223_381_589_678_011;
const W2: f64 = 0.109_951_743_655_322;
const RULE: [([f64; 3], f64); 6] = [
    ([A, A, B], W1),
    ([A, B, A], W1),
    ([B, A, A], W1),
    ([C, C, D], W2),
    ([C, D, C], W2),
    ([D, C, C], W2),
];
#[derive(Debug)]
struct Weighted {
    offset: O,
    weight: f64,
}
#[derive(Debug)]
struct Joint {
    front: usize,
    back: usize,
    weight: f64,
}
#[derive(Debug)]
pub(super) struct Plan {
    front: Vec<Weighted>,
    back: Vec<Weighted>,
    joint: Vec<Joint>,
    shifts: [[P; 2]; 2],
    pub pupil_area: f64,
    pub partition_cells: usize,
    pub nonempty_cells: usize,
    pub front_weights: usize,
    pub back_weights: usize,
    pub joint_weights: usize,
    pub aperture_area_error: f64,
    pub max_cell_area_error: f64,
    pub first_moment_error: f64,
    pub max_weight_closure: f64,
    pub max_marginal_closure: f64,
}
pub(super) fn plan(pupil: &Pupil, front: f64, back: f64) -> Result<Plan, String> {
    validate_defocus(front, back)?;
    let x = events(pupil.bounds[0][0], pupil.bounds[1][0], [front, back])?;
    let y = events(pupil.bounds[0][1], pupil.bounds[1][1], [front, back])?;
    let cells = (x.len() - 1)
        .checked_mul(y.len() - 1)
        .filter(|n| *n <= MAX_CELLS)
        .ok_or("aperture pupil partition cell budget exceeded")?;
    // At most 16 sparse coefficient products per nonempty rectangle;
    // geometry is built once per frame, not repeated for every pixel.
    crate::resource_limits::reserve(
        cells
            .checked_mul(16 * 144 + 128)
            .ok_or("aperture sparse plan memory overflow")?,
    )?;
    let mut f = BTreeMap::<O, Sum>::new();
    let mut b = BTreeMap::<O, Sum>::new();
    let mut j = BTreeMap::<(O, O), Sum>::new();
    let mut clip_area = Sum::default();
    let mut tri_area = Sum::default();
    let mut total = Sum::default();
    let mut moment = [Sum::default(); 2];
    let mut nonempty = 0usize;
    let mut max_cell = 0f64;
    for yy in y.windows(2) {
        crate::guard::check();
        for xx in x.windows(2) {
            let v = rectangle(&pupil.v, [xx[0], xx[1]], [yy[0], yy[1]])?;
            if v.len() < 3 {
                continue;
            }
            let a = signed_area(&v);
            if !a.is_finite() || a < -CLOSURE * pupil.area {
                return Err("aperture clipped pupil area orientation unresolved".into());
            }
            if a <= 0. {
                continue;
            }
            nonempty += 1;
            clip_area.add(a);
            let mid = [(xx[0] + xx[1]) * 0.5, (yy[0] + yy[1]) * 0.5];
            let fo = sample_offsets(front, mid);
            let bo = sample_offsets(back, mid);
            let mut local = Sum::default();
            for k in 1..v.len() - 1 {
                let t = [v[0], v[k], v[k + 1]];
                let ar = orient(t[0], t[1], t[2]) * 0.5;
                if !ar.is_finite() || ar < -CLOSURE * pupil.area {
                    return Err("aperture clipped triangle orientation unresolved".into());
                }
                if ar <= 0. {
                    continue;
                }
                local.add(ar);
                tri_area.add(ar);
                for (lambda, w) in RULE {
                    let p = std::array::from_fn(|d| {
                        lambda[0] * t[0][d] + lambda[1] * t[1][d] + lambda[2] * t[2][d]
                    });
                    let w = w * ar / pupil.area;
                    let fw = basis(front, p, fo[0])?;
                    let bw = basis(back, p, bo[0])?;
                    total.add(w);
                    for d in 0..2 {
                        moment[d].add(w * p[d]);
                    }
                    for i in 0..4 {
                        if fw[i] > 0. {
                            f.entry(fo[i]).or_default().add(w * fw[i]);
                        }
                        if bw[i] > 0. {
                            b.entry(bo[i]).or_default().add(w * bw[i]);
                        }
                        if fw[i] == 0. {
                            continue;
                        }
                        for q in 0..4 {
                            if bw[q] > 0. {
                                j.entry((fo[i], bo[q])).or_default().add(w * fw[i] * bw[q]);
                            }
                        }
                    }
                }
            }
            max_cell = max_cell.max((local.get() - a).abs() / pupil.area);
        }
    }
    let area_error = ((clip_area.get() - pupil.area).abs() / pupil.area)
        .max((tri_area.get() - pupil.area).abs() / pupil.area);
    let weight = total.get();
    let moments = moment.map(Sum::get);
    let moment_error = (0..2)
        .map(|i| (moments[i] - pupil.moment[i] / pupil.area).abs())
        .fold(0., f64::max);
    if !weight.is_finite()
        || weight <= 0.
        || area_error > CLOSURE
        || max_cell > CLOSURE
        || moment_error > CLOSURE
        || (weight - 1.).abs() > CLOSURE
        || f.is_empty()
        || b.is_empty()
        || j.is_empty()
        || j.len() > MAX_JOINT
    {
        return Err(
            "aperture independent pupil area/first moment/sparse joint normalization unresolved"
                .into(),
        );
    }
    let shift_bounds = |k: f64| -> [P; 2] {
        let a = pupil.bounds[0].map(|x| -k * x);
        let b = pupil.bounds[1].map(|x| -k * x);
        [
            std::array::from_fn(|i| a[i].min(b[i])),
            std::array::from_fn(|i| a[i].max(b[i])),
        ]
    };
    let shifts = [shift_bounds(front), shift_bounds(back)];
    let front: Vec<_> = f
        .into_iter()
        .map(|(offset, w)| Weighted {
            offset,
            weight: w.get() / weight,
        })
        .collect();
    let back: Vec<_> = b
        .into_iter()
        .map(|(offset, w)| Weighted {
            offset,
            weight: w.get() / weight,
        })
        .collect();
    let fi: BTreeMap<_, _> = front
        .iter()
        .enumerate()
        .map(|(i, w)| (w.offset, i))
        .collect();
    let bi: BTreeMap<_, _> = back
        .iter()
        .enumerate()
        .map(|(i, w)| (w.offset, i))
        .collect();
    let mut fm = vec![Sum::default(); front.len()];
    let mut bm = vec![Sum::default(); back.len()];
    let mut jt = Sum::default();
    let mut joint = Vec::with_capacity(j.len());
    for ((fo, bo), w) in j {
        let (i, k) = (fi[&fo], bi[&bo]);
        let z = w.get() / weight;
        if !z.is_finite() || z <= 0. {
            return Err("aperture sparse joint weight nonpositive or nonfinite".into());
        }
        fm[i].add(z);
        bm[k].add(z);
        jt.add(z);
        joint.push(Joint {
            front: i,
            back: k,
            weight: z,
        });
    }
    let mut max_weight = (jt.get() - 1.).abs();
    let mut max_marginal = 0f64;
    for (m, weights) in [(&fm, &front), (&bm, &back)] {
        let mut sum = Sum::default();
        for (z, w) in m.iter().zip(weights) {
            if !w.weight.is_finite() || w.weight <= 0. {
                return Err("aperture sparse marginal weight nonpositive or nonfinite".into());
            }
            sum.add(w.weight);
            max_marginal = max_marginal.max((z.get() - w.weight).abs());
        }
        max_weight = max_weight.max((sum.get() - 1.).abs());
    }
    if max_marginal > CLOSURE || max_weight > CLOSURE {
        return Err("aperture joint visibility marginal/normalization closure unresolved".into());
    }
    Ok(Plan {
        front_weights: front.len(),
        back_weights: back.len(),
        joint_weights: joint.len(),
        front,
        back,
        joint,
        shifts,
        pupil_area: pupil.area,
        partition_cells: cells,
        nonempty_cells: nonempty,
        aperture_area_error: area_error,
        max_cell_area_error: max_cell,
        first_moment_error: moment_error,
        max_weight_closure: max_weight,
        max_marginal_closure: max_marginal,
    })
}
#[derive(Clone, Copy)]
pub(super) struct Plane<'a> {
    pub rgba: &'a [f32],
    pub valid: &'a [f32],
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub active_pixels: usize,
    pub protected_pixels: usize,
    pub work: usize,
    pub max_output_alpha: f64,
    pub min_output_alpha: Option<f64>,
    pub fully_opaque_active: usize,
    pub zero_alpha_active: usize,
}
fn rgba_ok(v: &[f32]) -> bool {
    v.iter().all(|x| x.is_finite()) && (0. ..=1.).contains(&v[3])
}
fn mask(v: &[f32], binary: bool) -> Result<f64, String> {
    if v[0] != v[1]
        || v[0] != v[2]
        || v[3] != 1.
        || !(0. ..=1.).contains(&v[0])
        || (binary && v[0] != 0. && v[0] != 1.)
    {
        return Err(if binary {
            "aperture actual source validity requires exact opaque canonical binary RGB masks"
        } else {
            "aperture repair region requires exact opaque canonical scalar RGB mask in [0,1]"
        }
        .into());
    }
    Ok(f64::from(v[0]))
}
fn associate(v: &[f32]) -> [f64; 4] {
    let a = f64::from(v[3]);
    if a == 0. {
        [0.; 4]
    } else {
        [
            f64::from(v[0]) * a,
            f64::from(v[1]) * a,
            f64::from(v[2]) * a,
            a,
        ]
    }
}
fn supports(plan: &Plan, x: usize, y: usize, w: usize, h: usize) -> bool {
    let xy = [x as f64, y as f64];
    let last = [(w - 1) as f64, (h - 1) as f64];
    plan.shifts
        .iter()
        .all(|s| (0..2).all(|i| xy[i] + s[0][i] >= 0. && xy[i] + s[1][i] <= last[i]))
}
fn gather(
    out: &mut [[f64; 4]],
    weights: &[Weighted],
    plane: Plane<'_>,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> Result<(), String> {
    for (q, weight) in out.iter_mut().zip(weights) {
        let xx = x as i64 + i64::from(weight.offset[0]);
        let yy = y as i64 + i64::from(weight.offset[1]);
        if !(0..w as i64).contains(&xx) || !(0..h as i64).contains(&yy) {
            return Err(
                "aperture positive contributor outside actual reviewed sample-center support"
                    .into(),
            );
        }
        let k = 4 * (yy as usize * w + xx as usize);
        if plane.valid[k] != 1. {
            return Err(format!("aperture pupil requires missing independently reviewed source support at ({xx},{yy})"));
        }
        *q = associate(&plane.rgba[k..k + 4]);
    }
    Ok(())
}
pub(super) fn render(
    plan: &Plan,
    front: Plane<'_>,
    back: Plane<'_>,
    base: &[f32],
    region: &[f32],
    w: usize,
    h: usize,
    budget: usize,
) -> Result<(Vec<f32>, Metrics), String> {
    let n = w
        .checked_mul(h)
        .filter(|n| *n > 0)
        .ok_or("aperture registered raster extent overflow")?;
    let len = n
        .checked_mul(4)
        .ok_or("aperture registered raster word extent overflow")?;
    if [front.rgba, front.valid, back.rgba, back.valid, base, region]
        .iter()
        .any(|v| v.len() != len)
    {
        return Err("aperture all roles require exact registered raster extent".into());
    }
    let mut active = 0usize;
    for k in 0..n {
        if k % 4096 == 0 {
            crate::guard::check();
        }
        let i = k * 4;
        if [front.rgba, back.rgba, base]
            .iter()
            .any(|r| !rgba_ok(&r[i..i + 4]))
        {
            return Err(format!(
                "aperture finite straight RGB and physical alpha required at ({},{})",
                k % w,
                k / w
            ));
        }
        mask(&front.valid[i..i + 4], true).map_err(|e| format!("{e} at ({},{})", k % w, k / w))?;
        mask(&back.valid[i..i + 4], true).map_err(|e| format!("{e} at ({},{})", k % w, k / w))?;
        let v =
            mask(&region[i..i + 4], false).map_err(|e| format!("{e} at ({},{})", k % w, k / w))?;
        if v > 0. {
            active += 1;
        }
    }
    let work = plan
        .front
        .len()
        .checked_add(plan.back.len())
        .and_then(|v| v.checked_add(plan.joint.len()))
        .and_then(|v| v.checked_mul(active))
        .and_then(|v| v.checked_add(n.checked_mul(6)?))
        .ok_or("aperture weighted contributor work overflow")?;
    if work > budget.min(MAX_WORK) {
        return Err("aperture coherent weighted contributor work budget exceeded".into());
    }
    crate::resource_limits::reserve(
        len.checked_mul(4)
            .and_then(|v| v.checked_add((plan.front.len() + plan.back.len()) * 32))
            .ok_or("aperture result and reusable gather memory overflow")?,
    )?;
    let mut output = Vec::new();
    output.try_reserve_exact(len).map_err(|e| e.to_string())?;
    output.extend_from_slice(base);
    let mut fg = vec![[0.; 4]; plan.front.len()];
    let mut bg = vec![[0.; 4]; plan.back.len()];
    let mut m = Metrics {
        active_pixels: active,
        protected_pixels: n - active,
        work,
        ..Default::default()
    };
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            if x % 16 == 0 {
                crate::guard::check();
            }
            let i = (y * w + x) * 4;
            let a = f64::from(region[i]);
            if a == 0. {
                continue;
            }
            let result=(||->Result<[f32;4],String>{
                if !supports(plan,x,y,w,h){return Err("aperture actual continuous ray exits reviewed sample-center support; no guessed backing or edge clamp".into());}
                gather(&mut fg,&plan.front,front,x,y,w,h)?;
                gather(&mut bg,&plan.back,back,x,y,w,h)?;
                let mut sum=[Sum::default();4];
                for (q,weight) in fg.iter().zip(&plan.front){
                    for c in 0..4{sum[c].add(q[c]*weight.weight);}
                }
                // (1-A_front) = sum_i basis_i * (1-alpha_i).
                // Correlate with the background basis at the same pupil
                // point before the aperture integral. All optical weights
                // and visibility deficits are nonnegative; RGB may be signed.
                for (k,q) in plan.joint.iter().enumerate(){
                    if k%1024==0 {crate::guard::check();}
                    let weight=q.weight*(1.-fg[q.front][3]);
                    for c in 0..4{sum[c].add(bg[q.back][c]*weight);}
                }
                let p=sum.map(Sum::get);
                if p.iter().any(|x|!x.is_finite())||p[3]<0.||p[3]>1.+CLOSURE{
                    return Err("aperture correlated associated coverage outside physical alpha".into());
                }
                // Aperture integrated associated result, blended with
                // visible associated base by the explicit scalar region.
                let b=associate(&base[i..i+4]);
                let v=std::array::from_fn::<_,4,_>(|c|b[c]*(1.-a)+p[c]*a);
                if v.iter().any(|x|!x.is_finite())||v[3]<0.||v[3]>1.+CLOSURE{
                    return Err("aperture blended associated coverage outside physical alpha".into());
                }
                m.max_output_alpha=m.max_output_alpha.max(v[3].min(1.));
                m.min_output_alpha=Some(m.min_output_alpha.map_or(v[3].min(1.),|x|x.min(v[3].min(1.))));
                if v[3]==0.{
                    if v[..3].iter().any(|x|*x!=0.){return Err("aperture zero-alpha nonrepresentable emission".into());}
                    m.zero_alpha_active+=1;return Ok([0.;4]);
                }
                let alpha=v[3].min(1.) as f32;
                if alpha==0.{return Err("aperture associated alpha underflows FLOAT32 output".into());}
                if alpha==1.{m.fully_opaque_active+=1;}
                let rgb:[f32;3]=std::array::from_fn(|c|(v[c]/v[3]) as f32);
                if rgb.iter().any(|v|!v.is_finite()) {return Err("aperture straight FLOAT32 reconstruction overflow".into());}
                Ok([rgb[0],rgb[1],rgb[2],alpha])
            })().map_err(|e|format!("aperture pixel ({x},{y}): {e}"))?;
            output[i..i + 4].copy_from_slice(&result);
        }
    }
    Ok((output, m))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square() -> Pupil {
        Pupil::new(&[[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]).unwrap()
    }
    fn fact(n: usize) -> f64 {
        (1..=n).fold(1., |a, b| a * b as f64)
    }
    #[test]
    fn positive_triangle_rule_and_independent_pupil_marginal_closure() {
        for a in 0..=4 {
            for b in 0..=4 - a {
                let got = RULE
                    .iter()
                    .map(|(l, w)| w * l[1].powi(a as i32) * l[2].powi(b as i32))
                    .sum::<f64>()
                    * 0.5;
                let truth = fact(a) * fact(b) / fact(a + b + 2);
                assert!((got - truth).abs() < 2e-15, "{a} {b}: {got} {truth}");
            }
        }
        let pupil = Pupil::new(&[
            [-1., -0.5],
            [0., -0.875],
            [1., -0.5],
            [1., 0.5],
            [0., 0.875],
            [-1., 0.5],
        ])
        .unwrap();
        for (f, b) in [(4., -3.), (1.5, -5.), (0., 0.), (24., -24.)] {
            let q = plan(&pupil, f, b).unwrap();
            assert!(
                q.aperture_area_error < 1e-12
                    && q.first_moment_error < 1e-12
                    && q.max_weight_closure < 1e-12
                    && q.max_marginal_closure < 1e-12
            );
            assert!(q.joint.iter().all(|w| w.weight > 0.));
        }
    }
    struct Fixture {
        f: Vec<f32>,
        b: Vec<f32>,
        fv: Vec<f32>,
        bv: Vec<f32>,
        base: Vec<f32>,
        region: Vec<f32>,
        w: usize,
        h: usize,
    }
    fn fixture() -> Fixture {
        let (w, h) = (7, 7);
        let n = w * h;
        let mut region = vec![[0., 0., 0., 1.]; n];
        region[3 * w + 3] = [1.; 4];
        Fixture {
            f: vec![[0., 0., 0., 0.]; n].into_flattened(),
            b: vec![[0., 0., 0., 1.]; n].into_flattened(),
            fv: vec![[1.; 4]; n].into_flattened(),
            bv: vec![[1.; 4]; n].into_flattened(),
            base: vec![[-0., -91., 75., 0.]; n].into_flattened(),
            region: region.into_flattened(),
            w,
            h,
        }
    }
    fn run(f: &Fixture, p: &Plan, budget: usize) -> Result<(Vec<f32>, Metrics), String> {
        render(
            p,
            Plane {
                rgba: &f.f,
                valid: &f.fv,
            },
            Plane {
                rgba: &f.b,
                valid: &f.bv,
            },
            &f.base,
            &f.region,
            f.w,
            f.h,
            budget,
        )
    }
    #[test]
    fn aperture_correlated_occlusion_not_blur_then_over() {
        let mut f = fixture();
        for y in 0..f.h {
            // Foreground opacity and backing red reconstruction share
            // the same triangular response t=1-|a_x| at the central
            // output sample, with opposite signed defocus.
            let k = 4 * (y * f.w + 3);
            f.f[k + 3] = 1.;
            f.b[k] = 1.;
        }
        let p = plan(&square(), 1., -1.).unwrap();
        let (v, m) = run(&f, &p, MAX_WORK).unwrap();
        let k = 4 * (3 * f.w + 3);
        // Exact analytic E[t(1-t)] = 1/6, not (1-E[t])*E[t]=1/4.
        assert!((v[k] - 1. / 6.).abs() < 2e-7 && (v[k] - 0.25).abs() > 0.08);
        assert_eq!(v[k + 3], 1.);
        assert_eq!((m.active_pixels, m.protected_pixels), (1, 48));
        for i in 0..v.len() {
            if !(k..k + 4).contains(&i) {
                assert_eq!(v[i].to_bits(), f.base[i].to_bits());
            }
        }
    }
    #[test]
    fn neutral_physical_alpha_signed_hdr_and_associated_region_blend() {
        let mut f = fixture();
        let k = 4 * (3 * f.w + 3);
        f.f[k..k + 4].copy_from_slice(&[2., -1., 4., 0.5]);
        f.b[k..k + 4].copy_from_slice(&[6., 3., -2., 0.25]);
        let p = plan(&square(), 0., 0.).unwrap();
        assert_eq!(
            (p.front_weights, p.back_weights, p.joint_weights),
            (1, 1, 1)
        );
        let (v, _) = run(&f, &p, MAX_WORK).unwrap();
        assert_eq!(&v[k..k + 4], &[2.8, -0.2, 2.8, 0.625]);
        f.base[k..k + 4].copy_from_slice(&[8., -3., 1., 0.25]);
        f.region[k..k + 3].fill(0.5);
        let (v, _) = run(&f, &p, MAX_WORK).unwrap();
        assert!((v[k] - 1.875 / 0.4375).abs() < 2e-7);
        assert_eq!(v[k + 1], -1.);
        assert!((v[k + 2] - 1. / 0.4375).abs() < 2e-7);
        assert_eq!(v[k + 3], 0.4375);
        // Fully opaque constant front, all real backing samples still
        // verified, but no background radiance can leak into output.
        for q in f.f.chunks_exact_mut(4) {
            q.copy_from_slice(&[-2., 8., 3., 1.]);
        }
        for q in f.b.chunks_exact_mut(4) {
            q.copy_from_slice(&[999., -777., 5., 1.]);
        }
        f.region[k..k + 3].fill(1.);
        let (v, _) = run(&f, &plan(&square(), 1.5, -2.).unwrap(), MAX_WORK).unwrap();
        assert_eq!(&v[k..k + 4], &[-2., 8., 3., 1.]);
    }
    #[test]
    fn strict_continuous_source_support_and_independent_validity() {
        let mut f = fixture();
        let p = plan(&square(), 1., -1.).unwrap();
        // Positive pupil weight accesses this actual backing contributor.
        f.bv[4 * (3 * f.w + 2)..4 * (3 * f.w + 2) + 3].fill(0.);
        assert!(run(&f, &p, MAX_WORK)
            .unwrap_err()
            .contains("missing independently reviewed source support"));
        f = fixture();
        f.fv[4 * (3 * f.w + 2)..4 * (3 * f.w + 2) + 3].fill(0.);
        assert!(run(&f, &p, MAX_WORK)
            .unwrap_err()
            .contains("missing independently reviewed source support"));
        f = fixture();
        f.region[0..3].fill(1.);
        assert!(run(&f, &p, MAX_WORK)
            .unwrap_err()
            .contains("continuous ray exits"));
        f = fixture();
        f.fv[0..3].fill(0.25);
        assert!(run(&f, &p, MAX_WORK)
            .unwrap_err()
            .contains("canonical binary"));
        f = fixture();
        f.f[3] = 1.5;
        assert!(run(&f, &p, MAX_WORK)
            .unwrap_err()
            .contains("physical alpha"));
        f = fixture();
        assert!(run(&f, &p, 1).unwrap_err().contains("work budget"));
    }
    #[test]
    fn pupil_topology_and_depth_order_refused() {
        assert!(Pupil::new(&[[-1., -1.], [-1., 1.], [1., 1.], [1., -1.]]).is_err());
        assert!(Pupil::new(&[[-1., -1.], [1., -1.], [0., 0.], [1., 1.], [-1., 1.]]).is_err());
        assert!(Pupil::new(&[[-1., -1.], [1., -1.], [1., -1.], [1., 1.], [-1., 1.]]).is_err());
        assert!(
            Pupil::new(&[[-1., -1.], [1., -1.], [1., -1. + 1e-14], [-1., -1. + 1e-14]]).is_err()
        );
        assert!(plan(&square(), -2., 1.).is_err());
        assert!(plan(&square(), 25., -1.).is_err());
        assert!(plan(&square(), f64::NAN, 0.).is_err());
    }
}
