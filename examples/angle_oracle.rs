//! Writes random angled boolean cases and this crate's results as text, for a comparison against
//! another tool's boolean (an external oracle run; see `angle_oracle_klayout.py` beside it).
//!
//! `cargo run --release --example angle_oracle -- SEED COUNT OUT.txt`
//!
//! Format, one record per line: `case N`, `A x,y x,y ...` and `B ...` (one line per input polygon),
//! then per operation `op NAME` followed by `refused REASON` or `P x,y ...` (a hull) and `H x,y ...`
//! (a hole of the hull before it).
use std::io::Write;

use vyges_layout::boolean::Op;
use vyges_layout::boolean_any::{boolean_any, Pt};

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

/// A star-shaped polygon around a random centre: random directions sorted by angle.
fn star(g: &mut Lcg, span: i32, diag: bool) -> Vec<Pt> {
    let (cx, cy) = (g.range(0, span), g.range(0, span));
    let n = g.range(3, 8) as usize;
    let mut dirs: Vec<(i32, i32)> = Vec::new();
    while dirs.len() < n {
        let d = if diag {
            // axis and 45-degree directions only
            let r = g.range(1, span / 3);
            [(r, 0), (r, r), (0, r), (-r, r), (-r, 0), (-r, -r), (0, -r), (r, -r)][g.range(0, 7) as usize]
        } else {
            (g.range(-span / 3, span / 3), g.range(-span / 3, span / 3))
        };
        if d != (0, 0) {
            dirs.push(d);
        }
    }
    let half = |d: &(i32, i32)| if d.1 > 0 || (d.1 == 0 && d.0 > 0) { 0 } else { 1 };
    dirs.sort_by(|a, b| half(a).cmp(&half(b)).then_with(|| (0i64).cmp(&(a.0 as i64 * b.1 as i64 - a.1 as i64 * b.0 as i64))));
    dirs.dedup_by(|a, b| a.0 as i64 * b.1 as i64 == a.1 as i64 * b.0 as i64 && half(a) == half(b));
    let r: Vec<Pt> = dirs.iter().map(|d| (cx + d.0, cy + d.1)).collect();
    if r.len() < 3 {
        vec![(cx, cy), (cx + 4, cy), (cx + 4, cy + 4)]
    } else {
        r
    }
}

fn pts(r: &[Pt]) -> String {
    r.iter().map(|p| format!("{},{}", p.0, p.1)).collect::<Vec<_>>().join(" ")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let out = args.get(3).cloned().unwrap_or_else(|| "angle_oracle.txt".into());
    let mut g = Lcg(seed);
    let mut f = std::io::BufWriter::new(std::fs::File::create(&out).expect("create output"));
    let (mut ran, mut refused) = (0, 0);
    for case in 0..count {
        let span = [12, 30, 200, 5000][case % 4];
        let diag = case % 3 == 0;
        let a: Vec<Vec<Pt>> = (0..g.range(1, 4)).map(|_| star(&mut g, span, diag)).collect();
        let b: Vec<Vec<Pt>> = (0..g.range(0, 4)).map(|_| star(&mut g, span, diag)).collect();
        writeln!(f, "case {case}").unwrap();
        for p in &a {
            writeln!(f, "A {}", pts(p)).unwrap();
        }
        for p in &b {
            writeln!(f, "B {}", pts(p)).unwrap();
        }
        for (name, op) in [("and", Op::And), ("or", Op::Or), ("not", Op::Not), ("xor", Op::Xor)] {
            writeln!(f, "op {name}").unwrap();
            match boolean_any(&a, &b, op) {
                Ok(polys) => {
                    ran += 1;
                    for p in polys {
                        writeln!(f, "P {}", pts(&p.hull[..p.hull.len() - 1])).unwrap();
                        for h in &p.holes {
                            writeln!(f, "H {}", pts(&h[..h.len() - 1])).unwrap();
                        }
                    }
                }
                Err(e) => {
                    refused += 1;
                    writeln!(f, "refused {e}").unwrap();
                }
            }
        }
    }
    eprintln!("{count} cases: {ran} booleans ran, {refused} refused");
}
