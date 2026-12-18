//! Contour tracing: a set of tiling rectangles (e.g. `boolean::boolean_poly` output)
//! → merged, oriented rectilinear polygons.
//!
//! The boolean kernel returns the result as *rectangles tiling the region*. Edge-based
//! checks — via enclosure, spacing, and similar rules — instead need the **merged
//! boundary**, the oriented edges of the union. This module recovers that: outer rings
//! come out CCW (signed area > 0), holes CW (< 0), matching `boolean::signed_area2`.
//!
//! Method (all integer, exact for rectilinear input):
//! 1. Reduce every rectangle to signed edge intervals — a left edge contributes
//!    interior-to-the-right, a right edge interior-to-the-left; abutting opposite
//!    edges cancel. A signed sweep per column (per row) yields the union's boundary
//!    walls as **directed** maximal segments (interior on the left of travel).
//! 2. Split those segments at every shared vertex and stitch head-to-tail into
//!    closed rings. Each edge's successor is the leftmost turn at its head, chosen among
//!    all edges leaving that point, so at a point-touch junction the two shapes stay
//!    separate rings (not a figure-eight) whichever edge a walk starts on, and the output
//!    is the same on every call.
//!
//! Input rectangles may abut or share partial edges but must not overlap in area
//! (the `boolean_poly` output guarantees this).

use crate::geom::Rect;

/// Trace the boundary of the union of `rects` into closed, oriented rings.
/// Each ring is closed (first point == last). Outer rings are CCW, holes CW.
///
/// Flat sorted vectors throughout, no maps: a deck evaluator calls this once per merged polygon, hundreds of
/// thousands of times on a few tiles each, and per-line maps of small vectors made allocation the cost. The
/// walls are sorted before stitching, so the output does not depend on how they were grouped (the previous
/// map-based version is kept in the tests and must give the same rings).
pub fn trace_contours(rects: &[Rect]) -> Vec<Vec<(i32, i32)>> {
    // --- 1. boundary walls as directed maximal segments -----------------------
    // Every rectangle side as a signed interval on its line: (line, lo, hi, sign). Left and bottom sides +1,
    // right and top sides -1; abutting opposite sides cancel in the signed sweep along each line.
    let mut vwalls: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(rects.len() * 2);
    let mut hwalls: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(rects.len() * 2);
    for r in rects {
        if r.x0 == r.x1 || r.y0 == r.y1 {
            continue;
        }
        vwalls.push((r.x0, r.y0, r.y1, 1)); // left edge
        vwalls.push((r.x1, r.y0, r.y1, -1)); // right edge
        hwalls.push((r.y0, r.x0, r.x1, 1)); // bottom edge
        hwalls.push((r.y1, r.x0, r.x1, -1)); // top edge
    }
    vwalls.sort_unstable();
    hwalls.sort_unstable();

    let mut edges: Vec<[(i32, i32); 2]> = Vec::with_capacity(vwalls.len() + hwalls.len()); // directed [from, to]
    let mut ev: Vec<(i32, i32)> = Vec::new();
    let mut runs: Vec<(i32, i32, i32)> = Vec::new();
    for line in vwalls.chunk_by(|a, b| a.0 == b.0) {
        let x = line[0].0;
        signed_runs(line, &mut ev, &mut runs);
        for &(lo, hi, net) in &runs {
            match net {
                // union left wall: interior to the east → travel south (interior on left)
                1 => edges.push([(x, hi), (x, lo)]),
                // union right wall: interior to the west → travel north
                -1 => edges.push([(x, lo), (x, hi)]),
                _ => {} // |net| != 1 can't happen for non-overlapping input
            }
        }
    }
    for line in hwalls.chunk_by(|a, b| a.0 == b.0) {
        let y = line[0].0;
        signed_runs(line, &mut ev, &mut runs);
        for &(lo, hi, net) in &runs {
            match net {
                // union bottom wall: interior to the north → travel east (interior on left)
                1 => edges.push([(lo, y), (hi, y)]),
                // union top wall: interior to the south → travel west
                -1 => edges.push([(hi, y), (lo, y)]),
                _ => {}
            }
        }
    }

    // the walls in a fixed order, so the rings come out the same on every call
    edges.sort_unstable();

    // --- 2. split every segment at all vertices, then stitch ------------------
    // Every boundary vertex, sorted by its column (x, y) and by its row (y, x): splitting a maximal segment
    // binary-searches its own line's run of vertices.
    let mut col: Vec<(i32, i32)> = Vec::with_capacity(edges.len() * 2);
    let mut row: Vec<(i32, i32)> = Vec::with_capacity(edges.len() * 2);
    for e in &edges {
        for &(vx, vy) in e.iter() {
            col.push((vx, vy));
            row.push((vy, vx));
        }
    }
    col.sort_unstable();
    col.dedup();
    row.sort_unstable();
    row.dedup();

    let mut units: Vec<[(i32, i32); 2]> = Vec::with_capacity(edges.len());
    for e in &edges {
        let (a, b) = (e[0], e[1]);
        if a.0 == b.0 {
            // vertical: vertices on this column within [lo, hi]
            let x = a.0;
            let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
            let i0 = col.partition_point(|&v| v < (x, lo));
            let i1 = col.partition_point(|&v| v <= (x, hi));
            let going_up = b.1 > a.1;
            for w in col[i0..i1].windows(2) {
                if going_up {
                    units.push([(x, w[0].1), (x, w[1].1)]);
                } else {
                    units.push([(x, w[1].1), (x, w[0].1)]);
                }
            }
        } else {
            let y = a.1;
            let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
            let i0 = row.partition_point(|&v| v < (y, lo));
            let i1 = row.partition_point(|&v| v <= (y, hi));
            let going_right = b.0 > a.0;
            for w in row[i0..i1].windows(2) {
                if going_right {
                    units.push([(w[0].1, y), (w[1].1, y)]);
                } else {
                    units.push([(w[1].1, y), (w[0].1, y)]);
                }
            }
        }
    }

    stitch(&units)
}

/// Stitch directed unit edges (interior on the left) head to tail into closed, simplified rings.
///
/// Each edge's successor is chosen at its head alone, among ALL the edges leaving that point:
/// the leftmost turn. Where two shapes touch at a point (two edges in, two out), the edges in
/// come from opposite sides, so the leftmost turns pair the two edges of each solid corner: the
/// pairing is one to one and keeps touching shapes apart (the minimum-coherence reading), and
/// it does not depend on which edge a walk starts from. Rings are then the cycles of that
/// pairing, walked in edge order.
fn stitch(units: &[[(i32, i32); 2]]) -> Vec<Vec<(i32, i32)>> {
    // the edges leaving each point: unit indices sorted by their start point
    let mut out_of: Vec<((i32, i32), usize)> = units.iter().enumerate().map(|(i, u)| (u[0], i)).collect();
    out_of.sort_unstable();
    let next: Vec<Option<usize>> = units
        .iter()
        .map(|e| {
            let din = dir(e[0], e[1]);
            let i0 = out_of.partition_point(|&(p, _)| p < e[1]);
            let i1 = out_of.partition_point(|&(p, _)| p <= e[1]);
            out_of[i0..i1].iter().map(|&(_, c)| c).min_by_key(|&c| (turn_rank(din, dir(units[c][0], units[c][1])), c))
        })
        .collect();
    let mut used = vec![false; units.len()];

    let mut rings: Vec<Vec<(i32, i32)>> = Vec::new();
    let mut ring: Vec<(i32, i32)> = Vec::new();
    for start in 0..units.len() {
        if used[start] {
            continue;
        }
        ring.clear();
        let mut ei = start;
        loop {
            used[ei] = true;
            ring.push(units[ei][0]);
            match next[ei] {
                Some(n) if !used[n] => ei = n,
                // back at `start` (any other used edge would mean the pairing is not one to one,
                // which a union boundary does not produce)
                _ => break,
            }
        }
        if let Some(&first) = ring.first() {
            ring.push(first); // close
        }
        let ring = simplify(&ring);
        if ring.len() >= 4 {
            rings.push(ring);
        }
    }
    rings
}

/// Maximal runs of constant nonzero signed coverage over the signed intervals of one line, `(line, lo, hi,
/// sign)`, into `out` as `(lo, hi, net)` with adjacent equal-`net` runs merged. `ev` is scratch.
fn signed_runs(ivals: &[(i32, i32, i32, i32)], ev: &mut Vec<(i32, i32)>, out: &mut Vec<(i32, i32, i32)>) {
    ev.clear();
    out.clear();
    for &(_, lo, hi, s) in ivals {
        ev.push((lo, s));
        ev.push((hi, -s));
    }
    ev.sort_unstable();
    let mut acc = 0i32;
    let mut seg_start = 0i32;
    let mut i = 0;
    while i < ev.len() {
        let c = ev[i].0;
        if acc != 0 {
            // merge with the run before when it ends here with the same net value
            match out.last_mut() {
                Some(last) if last.1 == seg_start && last.2 == acc => last.1 = c,
                _ => out.push((seg_start, c, acc)),
            }
        }
        while i < ev.len() && ev[i].0 == c {
            acc += ev[i].1;
            i += 1;
        }
        seg_start = c;
    }
}

fn dir(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    ((b.0 - a.0).signum(), (b.1 - a.1).signum())
}

/// Preference for the outgoing direction relative to the incoming one, tracing with
/// interior on the left: left turn (sharpest counterclockwise) first, then straight,
/// then right, then a reversal last. At a point-touch junction this keeps a shape
/// hugging its own interior instead of fusing with the shape it merely touches.
/// Lower is preferred.
fn turn_rank(din: (i32, i32), dout: (i32, i32)) -> i32 {
    let right = (din.1, -din.0);
    let left = (-din.1, din.0);
    let rev = (-din.0, -din.1);
    if dout == left {
        0
    } else if dout == din {
        1
    } else if dout == right {
        2
    } else if dout == rev {
        3
    } else {
        4
    }
}

/// Drop collinear interior vertices from a closed ring.
fn simplify(ring: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if ring.len() < 4 {
        return ring.to_vec();
    }
    // work on the open sequence (drop the duplicated closing point)
    let pts = &ring[..ring.len() - 1];
    let n = pts.len();
    let mut keep: Vec<(i32, i32)> = Vec::with_capacity(n);
    for i in 0..n {
        let p = pts[(i + n - 1) % n];
        let c = pts[i];
        let q = pts[(i + 1) % n];
        // collinear if the cross product of (c-p) and (q-c) is zero
        let cross = (c.0 - p.0) as i64 * (q.1 - c.1) as i64 - (c.1 - p.1) as i64 * (q.0 - c.0) as i64;
        if cross != 0 {
            keep.push(c);
        }
    }
    if let Some(&first) = keep.first() {
        keep.push(first);
    }
    keep
}

/// The map-based version this replaced (2026-12-18), kept as the reference the faster one must match exactly.
#[cfg(test)]
mod reference {
    use std::collections::HashMap;

        use crate::geom::Rect;
        use super::{dir, turn_rank};

    /// Trace the boundary of the union of `rects` into closed, oriented rings.
    /// Each ring is closed (first point == last). Outer rings are CCW, holes CW.
    pub(super) fn trace_contours(rects: &[Rect]) -> Vec<Vec<(i32, i32)>> {
        // --- 1. boundary walls as directed maximal segments -----------------------
        // Vertical walls: group left(+1)/right(-1) edges by x.
        let mut vcol: HashMap<i32, Vec<(i32, i32, i32)>> = HashMap::new(); // x -> [(ylo,yhi,sign)]
        // Horizontal walls: group bottom(+1)/top(-1) edges by y.
        let mut hrow: HashMap<i32, Vec<(i32, i32, i32)>> = HashMap::new(); // y -> [(xlo,xhi,sign)]
        for r in rects {
            if r.x0 == r.x1 || r.y0 == r.y1 {
                continue;
            }
            vcol.entry(r.x0).or_default().push((r.y0, r.y1, 1)); // left edge
            vcol.entry(r.x1).or_default().push((r.y0, r.y1, -1)); // right edge
            hrow.entry(r.y0).or_default().push((r.x0, r.x1, 1)); // bottom edge
            hrow.entry(r.y1).or_default().push((r.x0, r.x1, -1)); // top edge
        }

        let mut edges: Vec<[(i32, i32); 2]> = Vec::new(); // directed [from, to]
        for (&x, ivals) in &vcol {
            for (lo, hi, net) in signed_runs(ivals) {
                match net {
                    // union left wall: interior to the east → travel south (interior on left)
                    1 => edges.push([(x, hi), (x, lo)]),
                    // union right wall: interior to the west → travel north
                    -1 => edges.push([(x, lo), (x, hi)]),
                    _ => {} // |net| != 1 can't happen for non-overlapping input
                }
            }
        }
        for (&y, ivals) in &hrow {
            for (lo, hi, net) in signed_runs(ivals) {
                match net {
                    // union bottom wall: interior to the north → travel east (interior on left)
                    1 => edges.push([(lo, y), (hi, y)]),
                    // union top wall: interior to the south → travel west
                    -1 => edges.push([(hi, y), (lo, y)]),
                    _ => {}
                }
            }
        }

        // the walls in a fixed order, so the rings come out the same on every call
        edges.sort_unstable();

        // --- 2. split every segment at all vertices, then stitch ------------------
        // Index every boundary vertex by its supporting line once, so splitting a
        // maximal segment binary-searches only its own line's vertices (O(log N) per
        // segment) instead of filtering the global vertex list (O(N) per segment).
        let mut col_ys: HashMap<i32, Vec<i32>> = HashMap::new(); // x -> sorted, deduped ys
        let mut row_xs: HashMap<i32, Vec<i32>> = HashMap::new(); // y -> sorted, deduped xs
        for e in &edges {
            for &(vx, vy) in e.iter() {
                col_ys.entry(vx).or_default().push(vy);
                row_xs.entry(vy).or_default().push(vx);
            }
        }
        for ys in col_ys.values_mut() {
            ys.sort_unstable();
            ys.dedup();
        }
        for xs in row_xs.values_mut() {
            xs.sort_unstable();
            xs.dedup();
        }

        let mut units: Vec<[(i32, i32); 2]> = Vec::new();
        for e in &edges {
            let (a, b) = (e[0], e[1]);
            if a.0 == b.0 {
                // vertical: vertices on this column within [lo, hi] (binary-searched range)
                let x = a.0;
                let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
                let col = &col_ys[&x];
                let i0 = col.partition_point(|&vy| vy < lo);
                let i1 = col.partition_point(|&vy| vy <= hi);
                let ys = &col[i0..i1];
                let going_up = b.1 > a.1;
                for w in ys.windows(2) {
                    if going_up {
                        units.push([(x, w[0]), (x, w[1])]);
                    } else {
                        units.push([(x, w[1]), (x, w[0])]);
                    }
                }
            } else {
                let y = a.1;
                let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
                let row = &row_xs[&y];
                let i0 = row.partition_point(|&vx| vx < lo);
                let i1 = row.partition_point(|&vx| vx <= hi);
                let xs = &row[i0..i1];
                let going_right = b.0 > a.0;
                for w in xs.windows(2) {
                    if going_right {
                        units.push([(w[0], y), (w[1], y)]);
                    } else {
                        units.push([(w[1], y), (w[0], y)]);
                    }
                }
            }
        }

        stitch(&units)
    }

    /// Stitch directed unit edges (interior on the left) head to tail into closed, simplified rings.
    ///
    /// Each edge's successor is chosen at its head alone, among ALL the edges leaving that point:
    /// the leftmost turn. Where two shapes touch at a point (two edges in, two out), the edges in
    /// come from opposite sides, so the leftmost turns pair the two edges of each solid corner: the
    /// pairing is one to one and keeps touching shapes apart (the minimum-coherence reading), and
    /// it does not depend on which edge a walk starts from. Rings are then the cycles of that
    /// pairing, walked in edge order.
    fn stitch(units: &[[(i32, i32); 2]]) -> Vec<Vec<(i32, i32)>> {
        // adjacency: start point -> unit-edge indices
        let mut out_of: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, u) in units.iter().enumerate() {
            out_of.entry(u[0]).or_default().push(i);
        }
        let next: Vec<Option<usize>> = units
            .iter()
            .map(|e| {
                let din = dir(e[0], e[1]);
                let cands = out_of.get(&e[1])?;
                cands.iter().copied().min_by_key(|&c| (turn_rank(din, dir(units[c][0], units[c][1])), c))
            })
            .collect();
        let mut used = vec![false; units.len()];

        let mut rings: Vec<Vec<(i32, i32)>> = Vec::new();
        for start in 0..units.len() {
            if used[start] {
                continue;
            }
            let mut ring: Vec<(i32, i32)> = Vec::new();
            let mut ei = start;
            loop {
                used[ei] = true;
                ring.push(units[ei][0]);
                match next[ei] {
                    Some(n) if !used[n] => ei = n,
                    // back at `start` (any other used edge would mean the pairing is not one to one,
                    // which a union boundary does not produce)
                    _ => break,
                }
            }
            if let Some(&first) = ring.first() {
                ring.push(first); // close
            }
            let ring = super::simplify(&ring);
            if ring.len() >= 4 {
                rings.push(ring);
            }
        }
        rings
    }

    /// Maximal runs of constant nonzero signed coverage over a set of signed intervals.
    /// Returns `(lo, hi, net)` with adjacent equal-`net` runs merged.
    fn signed_runs(ivals: &[(i32, i32, i32)]) -> Vec<(i32, i32, i32)> {
        let mut ev: Vec<(i32, i32)> = Vec::with_capacity(ivals.len() * 2);
        for &(lo, hi, s) in ivals {
            ev.push((lo, s));
            ev.push((hi, -s));
        }
        ev.sort_unstable();
        let mut raw: Vec<(i32, i32, i32)> = Vec::new();
        let mut acc = 0i32;
        let mut seg_start = 0i32;
        let mut i = 0;
        while i < ev.len() {
            let c = ev[i].0;
            if acc != 0 {
                raw.push((seg_start, c, acc));
            }
            while i < ev.len() && ev[i].0 == c {
                acc += ev[i].1;
                i += 1;
            }
            seg_start = c;
        }
        // merge adjacent runs with the same net value
        let mut out: Vec<(i32, i32, i32)> = Vec::new();
        for (lo, hi, net) in raw {
            if let Some(last) = out.last_mut() {
                if last.1 == lo && last.2 == net {
                    last.1 = hi;
                    continue;
                }
            }
            out.push((lo, hi, net));
        }
        out
    }

}

#[cfg(test)]
mod tests {
    /// The flat-vector version gives exactly the rings the map-based version gave, ring for ring and point for
    /// point, on random unions (the tiles a boolean returns), abutting tiles split at random, checkerboards (every
    /// cell touches four others at a point) and degenerate rectangles.
    #[test]
    fn same_rings_as_the_map_based_version() {
        let mut g: u64 = 0x2545f4914f6cdd1d;
        let mut rnd = |lo: i32, hi: i32| {
            g ^= g << 13;
            g ^= g >> 7;
            g ^= g << 17;
            lo + (g % (hi - lo) as u64) as i32
        };
        let mut cases: Vec<Vec<Rect>> = vec![vec![], vec![r(0, 0, 0, 5)], vec![r(0, 0, 5, 0), r(1, 1, 4, 4)]];
        for n in 1..400usize {
            let raw: Vec<Rect> = (0..n % 40 + 1)
                .map(|_| {
                    let (x, y) = (rnd(0, 60), rnd(0, 60));
                    r(x, y, x + rnd(1, 30), y + rnd(1, 30))
                })
                .collect();
            cases.push(crate::boolean::boolean(&raw, &[], crate::boolean::Op::Or));
            // one rectangle cut into abutting strips at random points
            let (x0, y0, x1, y1) = (rnd(0, 20), rnd(0, 20), rnd(30, 60), rnd(30, 60));
            let mut cuts: Vec<i32> = (0..n % 7).map(|_| rnd(x0 + 1, x1)).collect();
            cuts.extend([x0, x1]);
            cuts.sort_unstable();
            cuts.dedup();
            cases.push(cuts.windows(2).map(|w| r(w[0], y0, w[1], y1)).collect());
        }
        for side in 1..12 {
            cases.push((0..side).flat_map(|i| (0..side).filter(move |j| (i + j) % 2 == 0).map(move |j| r(i * 10, j * 10, i * 10 + 10, j * 10 + 10))).collect());
        }
        for (k, c) in cases.iter().enumerate() {
            assert_eq!(trace_contours(c), super::reference::trace_contours(c), "case {k}: {c:?}");
        }
    }

    use super::*;

    fn r(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
        Rect { x0, y0, x1, y1 }
    }

    /// 2× signed area of a closed ring (CCW > 0).
    fn area2(ring: &[(i32, i32)]) -> i64 {
        let n = ring.len() - 1; // last == first
        let mut a = 0i64;
        for i in 0..n {
            let (x1, y1) = ring[i];
            let (x2, y2) = ring[i + 1];
            a += x1 as i64 * y2 as i64 - x2 as i64 * y1 as i64;
        }
        a
    }

    fn net_area2(rings: &[Vec<(i32, i32)>]) -> i64 {
        rings.iter().map(|r| area2(r)).sum()
    }

    fn input_area2(rects: &[Rect]) -> i64 {
        rects.iter().map(|r| 2 * r.area()).sum()
    }

    #[test]
    fn single_rect_one_ccw_ring() {
        let rects = [r(0, 0, 10, 6)];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].len(), 5, "4 corners + close");
        assert!(area2(&rings[0]) > 0, "outer ring is CCW");
        assert_eq!(net_area2(&rings), input_area2(&rects));
    }

    #[test]
    fn two_abutting_rects_merge_to_one_ring() {
        // share the edge x=10 fully -> a single 20x6 rectangle, 4 corners
        let rects = [r(0, 0, 10, 6), r(10, 0, 20, 6)];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].len(), 5, "collinear join dropped");
        assert_eq!(net_area2(&rings), input_area2(&rects));
    }

    #[test]
    fn l_shape_from_two_rects() {
        // vertical bar + horizontal foot sharing a partial edge (T-junction)
        let rects = [r(0, 0, 4, 12), r(4, 0, 12, 4)];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].len(), 7, "6 corners + close");
        assert!(area2(&rings[0]) > 0);
        assert_eq!(net_area2(&rings), input_area2(&rects));
    }

    #[test]
    fn donut_outer_ccw_hole_cw() {
        // a ring of rects around a central hole (a 30x30 square minus its 10x10 core)
        let rects = [
            r(0, 0, 30, 10),  // bottom band
            r(0, 20, 30, 30), // top band
            r(0, 10, 10, 20), // left band
            r(20, 10, 30, 20), // right band
        ];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 2, "outer boundary + hole");
        let (mut outer, mut hole) = (0i64, 0i64);
        for ring in &rings {
            let a = area2(ring);
            if a > 0 {
                outer = a;
            } else {
                hole = a;
            }
        }
        assert!(outer > 0 && hole < 0, "outer CCW, hole CW");
        assert_eq!(outer + hole, input_area2(&rects), "annulus area preserved");
        assert_eq!(outer, 2 * 30 * 30);
        assert_eq!(hole, -2 * 10 * 10);
    }

    #[test]
    fn corner_touch_gives_two_rings() {
        // two squares meeting only at the point (10,10): must not fuse
        let rects = [r(0, 0, 10, 10), r(10, 10, 20, 20)];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 2, "point-touch stays two rings");
        for ring in &rings {
            assert_eq!(ring.len(), 5);
            assert!(area2(ring) > 0);
        }
        assert_eq!(net_area2(&rings), input_area2(&rects));
    }

    /// The unit edges of a CCW rectangle, starting at the corner `start` (0..4, counterclockwise
    /// from the lower left).
    fn rect_units(x0: i32, y0: i32, x1: i32, y1: i32, start: usize) -> Vec<[(i32, i32); 2]> {
        let p = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        (0..4).map(|i| [p[(start + i) % 4], p[(start + i + 1) % 4]]).collect()
    }

    #[test]
    fn a_ring_started_at_a_point_contact_stays_apart() {
        // two squares meeting only at (10,10); the walk starts on an edge leaving that point,
        // first from one square, then from the other
        let a = rect_units(0, 0, 10, 10, 2);
        let b = rect_units(10, 10, 20, 20, 0);
        for units in [[a.clone(), b.clone()].concat(), [b, a].concat()] {
            let rings = stitch(&units);
            assert_eq!(rings.len(), 2, "{rings:?}");
            assert!(rings.iter().all(|r| r.len() == 5), "{rings:?}");
        }
    }

    #[test]
    fn point_contacts_trace_the_same_every_time() {
        // two stairs touching at one point along a line, and two squares touching at a corner:
        // the same rings in the same order on every call
        let rects = [
            r(0, 0, 30, 15),
            r(15, 15, 45, 45),
            r(-30, 15, 0, 30),
            r(-45, 30, 0, 45),
            r(-45, 45, -15, 60),
            r(100, 0, 110, 10),
            r(110, 10, 120, 20),
        ];
        let first = trace_contours(&rects);
        assert_eq!(first.len(), 4, "{first:?}");
        for _ in 0..64 {
            assert_eq!(trace_contours(&rects), first);
        }
    }

    #[test]
    fn a_pocket_touching_the_outside_at_a_point_is_one_ring() {
        // a 3x3 block of 10-cells without the centre and the top-right cell: the pocket meets the
        // outside only at (20,20). Minimum coherence keeps ONE ring through that point twice (no
        // hole), and both visits turn left: each solid corner there stays convex
        let cells = [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2), (1, 2)];
        let rects: Vec<Rect> = cells.iter().map(|&(x, y)| r(x * 10, y * 10, x * 10 + 10, y * 10 + 10)).collect();
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 1, "{rings:?}");
        let ring = &rings[0];
        let n = ring.len() - 1;
        let at: Vec<usize> = (0..n).filter(|&i| ring[i] == (20, 20)).collect();
        assert_eq!(at.len(), 2, "{ring:?}");
        for i in at {
            let (p, c, q) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let cross = (c.0 - p.0) as i64 * (q.1 - c.1) as i64 - (c.1 - p.1) as i64 * (q.0 - c.0) as i64;
            assert!(cross > 0, "a left turn at {c:?}: {ring:?}");
        }
        assert_eq!(net_area2(&rings), input_area2(&rects));
    }

    #[test]
    fn staircase_area_preserved() {
        // an irregular staircase of stacked rects of varying width
        let rects = [
            r(0, 0, 30, 5),
            r(0, 5, 22, 10),
            r(0, 10, 14, 15),
            r(0, 15, 6, 20),
        ];
        let rings = trace_contours(&rects);
        assert_eq!(rings.len(), 1);
        assert_eq!(net_area2(&rings), input_area2(&rects));
        assert!(area2(&rings[0]) > 0);
    }
}
