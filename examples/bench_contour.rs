//! Timing of `trace_contours` alone, on three kinds of input, with a fingerprint of the output so that two builds
//! can be compared for identical results as well as speed.
//!
//! Usage: `cargo run --release --example bench_contour`
//!
//! - small: 300 000 calls on a few tiles each, as a deck evaluator makes them per merged polygon
//! - grid:  one call on ~10^5 disjoint rectangles
//! - dense: one call on the union of 20 000 random overlapping rectangles

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use vyges_layout::boolean::{boolean, Op};
use vyges_layout::contour::trace_contours;
use vyges_layout::geom::Rect;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo) as u64) as i32
    }
    fn rects(&mut self, n: usize, bound: i32, max_w: i32) -> Vec<Rect> {
        (0..n)
            .map(|_| {
                let (x, y) = (self.range(0, bound), self.range(0, bound));
                Rect::new(x, y, x + self.range(1, max_w), y + self.range(1, max_w))
            })
            .collect()
    }
}

fn run(name: &str, inputs: &[Vec<Rect>]) {
    let t = Instant::now();
    let mut h = DefaultHasher::new();
    let mut rings = 0usize;
    for tiles in inputs {
        let r = trace_contours(tiles);
        rings += r.len();
        r.hash(&mut h);
    }
    println!("{name:<6} {:>8} call(s) {:>9} ring(s) {:>8.3} s  fingerprint {:016x}", inputs.len(), rings, t.elapsed().as_secs_f64(), h.finish());
}

fn main() {
    let mut g = Rng(0x9e3779b97f4a7c15);
    let empty: Vec<Rect> = Vec::new();
    let small: Vec<Vec<Rect>> = (0..300_000).map(|i| boolean(&g.rects(1 + i % 6, 40, 25), &empty, Op::Or)).collect();
    let grid: Vec<Rect> = (0..316).flat_map(|i| (0..316).map(move |j| Rect::new(i * 10, j * 10, i * 10 + 6, j * 10 + 6))).collect();
    let dense = boolean(&g.rects(20_000, 20_000, 400), &empty, Op::Or);
    for _ in 0..2 {
        run("small", &small);
        run("grid", std::slice::from_ref(&grid));
        run("dense", std::slice::from_ref(&dense));
    }
}
