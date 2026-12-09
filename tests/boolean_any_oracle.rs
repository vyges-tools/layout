//! Independent checks of the any-angle boolean (`boolean_any`).
//!
//! 1. Rectilinear input: the general method must give exactly the scanline's polygons (the fast path)
//!    on random layouts, so the two algorithms check each other.
//! 2. Angled input: membership. At sample points off every edge, a point is in the result exactly
//!    when the operation holds on the inputs' winding numbers there, computed directly from the input
//!    polygons (a different algorithm: a winding sum per point, no arrangement, no sweep).
//! 3. Every off-grid refusal names a point that lies on two input edges and is off the grid.

use vyges_layout::boolean::Op;
use vyges_layout::boolean_any::{boolean_any, boolean_general, Polygon, Pt, Refusal};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

const OPS: [Op; 4] = [Op::And, Op::Or, Op::Not, Op::Xor];

fn rect_poly(g: &mut Lcg, span: i32) -> Vec<Pt> {
    let (x0, y0) = (g.range(0, span), g.range(0, span));
    let (w, h) = (g.range(1, span / 2), g.range(1, span / 2));
    let r = vec![(x0, y0), (x0 + w, y0), (x0 + w, y0 + h), (x0, y0 + h)];
    if g.next().is_multiple_of(2) {
        r.into_iter().rev().collect()
    } else {
        r
    }
}

/// A random simple polygon: a star-shaped ring around a centre, vertices on random angles, some of
/// them on 45-degree and axis directions.
fn angled_poly(g: &mut Lcg, span: i32) -> Vec<Pt> {
    let (cx, cy) = (g.range(0, span), g.range(0, span));
    let n = g.range(3, 7) as usize;
    // sort random directions by angle (exact quadrant + cross product order)
    let mut dirs: Vec<(i32, i32)> = (0..n)
        .map(|_| loop {
            let d = (g.range(-span / 3, span / 3), g.range(-span / 3, span / 3));
            if d != (0, 0) {
                break d;
            }
        })
        .collect();
    let half = |d: &(i32, i32)| if d.1 > 0 || (d.1 == 0 && d.0 > 0) { 0 } else { 1 };
    dirs.sort_by(|a, b| half(a).cmp(&half(b)).then_with(|| (0i64).cmp(&(a.0 as i64 * b.1 as i64 - a.1 as i64 * b.0 as i64))));
    dirs.dedup_by(|a, b| a.0 as i64 * b.1 as i64 == a.1 as i64 * b.0 as i64 && half(a) == half(b));
    let mut r: Vec<Pt> = dirs.iter().map(|d| (cx + d.0, cy + d.1)).collect();
    if r.len() < 3 {
        r = vec![(cx, cy), (cx + 5, cy + 5), (cx - 3, cy + 7)];
    }
    if g.next().is_multiple_of(2) {
        r.reverse();
    }
    r
}

fn open(r: &[Pt]) -> &[Pt] {
    if r.len() >= 2 && r.first() == r.last() {
        &r[..r.len() - 1]
    } else {
        r
    }
}

/// Winding number of ring `r` (scaled by `k`) around point `p` (already scaled), or `None` when `p`
/// lies on the ring.
fn winding(p: (i128, i128), r: &[Pt], k: i128) -> Option<i32> {
    let r = open(r);
    let mut w = 0;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        let (ax, ay, bx, by) = (a.0 as i128 * k, a.1 as i128 * k, b.0 as i128 * k, b.1 as i128 * k);
        let c = (bx - ax) * (p.1 - ay) - (by - ay) * (p.0 - ax);
        if c == 0 && ax.min(bx) <= p.0 && p.0 <= ax.max(bx) && ay.min(by) <= p.1 && p.1 <= ay.max(by) {
            return None;
        }
        if ay <= p.1 && by > p.1 && c > 0 {
            w += 1;
        } else if ay > p.1 && by <= p.1 && c < 0 {
            w -= 1;
        }
    }
    Some(w)
}

/// Inside an operand: the sum of each polygon's winding, each polygon counted counter-clockwise.
fn inside_operand(p: (i128, i128), polys: &[Vec<Pt>], k: i128) -> Option<bool> {
    let mut sum = 0;
    for poly in polys {
        let w = winding(p, poly, k)?;
        sum += w.abs(); // a clockwise polygon counts as its counter-clockwise reading
    }
    Some(sum > 0)
}

fn inside_result(p: (i128, i128), res: &[Polygon], k: i128) -> Option<bool> {
    let mut sum = 0;
    for poly in res {
        sum += winding(p, &poly.hull, k)?;
        for h in &poly.holes {
            sum += winding(p, h, k)?;
        }
    }
    assert!((0..=1).contains(&sum), "result rings overlap: winding {sum}");
    Some(sum == 1)
}

fn holds(op: Op, a: bool, b: bool) -> bool {
    match op {
        Op::And => a && b,
        Op::Or => a || b,
        Op::Not => a && !b,
        Op::Xor => a != b,
    }
}

/// Rule: on rectilinear input the general method and the scanline give the same polygons.
#[test]
fn general_equals_scanline_on_random_rectilinear() {
    let mut g = Lcg(7);
    for case in 0..300 {
        let a: Vec<Vec<Pt>> = (0..g.range(1, 5)).map(|_| rect_poly(&mut g, 40)).collect();
        let b: Vec<Vec<Pt>> = (0..g.range(0, 5)).map(|_| rect_poly(&mut g, 40)).collect();
        for op in OPS {
            let fast = boolean_any(&a, &b, op).unwrap();
            let gen = boolean_general(&a, &b, op).unwrap();
            assert_eq!(gen, fast, "case {case} {op:?}\nA={a:?}\nB={b:?}");
        }
    }
}

/// Rule: on angled input the result holds exactly the points where the operation holds, and every
/// refusal is a true off-grid crossing.
#[test]
fn angled_membership_matches_winding_sums() {
    let mut g = Lcg(11);
    let (mut ran, mut refused) = (0, 0);
    // sample points at (x + 1/3, y + 1/5): scale every coordinate by 15
    let k = 15i128;
    for case in 0..400 {
        let span = if case % 2 == 0 { 30 } else { 12 };
        let a: Vec<Vec<Pt>> = (0..g.range(1, 3)).map(|_| angled_poly(&mut g, span)).collect();
        let b: Vec<Vec<Pt>> = (0..g.range(0, 3)).map(|_| angled_poly(&mut g, span)).collect();
        for op in OPS {
            match boolean_any(&a, &b, op) {
                Ok(res) => {
                    ran += 1;
                    for x in -span..2 * span {
                        for y in -span..2 * span {
                            let p = (x as i128 * k + 5, y as i128 * k + 3);
                            let (Some(ia), Some(ib)) = (inside_operand(p, &a, k), inside_operand(p, &b, k)) else { continue };
                            let Some(ir) = inside_result(p, &res, k) else { continue };
                            assert_eq!(ir, holds(op, ia, ib), "case {case} {op:?} at ({x}+1/3, {y}+1/5)\nA={a:?}\nB={b:?}\n{res:?}");
                        }
                    }
                }
                Err(Refusal::OffGrid { x, y, den }) => {
                    refused += 1;
                    assert!(den > 1 && (x % den != 0 || y % den != 0));
                    // the point lies on an edge of A or B twice over (two edges meet there)
                    let on = a.iter().chain(&b).flat_map(|r| {
                        let r = open(r);
                        (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()]))
                    });
                    let hits = on
                        .filter(|(s, t)| {
                            let (sx, sy, tx, ty) = (s.0 as i128 * den, s.1 as i128 * den, t.0 as i128 * den, t.1 as i128 * den);
                            (tx - sx) * (y - sy) - (ty - sy) * (x - sx) == 0
                                && sx.min(tx) <= x
                                && x <= sx.max(tx)
                                && sy.min(ty) <= y
                                && y <= sy.max(ty)
                        })
                        .count();
                    assert!(hits >= 2, "refused point ({x}/{den}, {y}/{den}) is not a crossing");
                }
                Err(Refusal::SelfOverlap { .. }) => refused += 1,
                Err(e) => panic!("{e}"),
            }
        }
    }
    assert!(ran > 200, "too few cases ran ({ran}, refused {refused})");
    eprintln!("angled oracle: {ran} ran, {refused} refused off-grid");
}

/// Rule: 45-degree work on even coordinates crosses only on the grid, so it always runs.
#[test]
fn even_45_degree_work_always_runs() {
    let mut g = Lcg(3);
    for _ in 0..200 {
        let mut one = || {
            let (cx, cy, r) = (2 * g.range(0, 20), 2 * g.range(0, 20), 2 * g.range(1, 8));
            if g.next().is_multiple_of(2) {
                vec![(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)]
            } else {
                vec![(cx - r, cy - r), (cx + r, cy - r), (cx + r, cy + r), (cx - r, cy + r)]
            }
        };
        let a: Vec<Vec<Pt>> = (0..3).map(|_| one()).collect();
        let b: Vec<Vec<Pt>> = (0..3).map(|_| one()).collect();
        for op in OPS {
            assert!(boolean_any(&a, &b, op).is_ok());
        }
    }
}
