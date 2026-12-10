//! Polygon booleans (AND/OR/NOT/XOR) on polygons with edges at **any angle**, in exact integer
//! arithmetic.
//!
//! Rectilinear input takes the scanline in [`crate::boolean`] and the contour tracer (the fast path,
//! unchanged). Any other input runs the general method, called in order by [`boolean_general`]:
//!
//! 1. [`directed_edges`] — every polygon's edges, each polygon turned counter-clockwise, tagged with
//!    its operand (A or B).
//! 2. [`split_points`] — where edges meet: crossings, end points on another edge, and the ends of
//!    collinear overlaps. A crossing that falls off the database grid is **refused** (see below).
//! 3. [`fill_rule_free`] — a polygon that meets itself (other than at the vertex two consecutive
//!    edges share) is checked on its own: where its winding number is anything but 0 or 1 (a lobe
//!    wound the other way, or a part covered twice), whether that part is inside depends on a fill
//!    rule the formats do not fix (the scanline counts the winding sum, another tool any non-zero
//!    winding), so the boolean is **refused**. A keyhole (cut edges running over each other) and a
//!    polygon touching itself at a point pass.
//! 4. [`pieces`] — every edge cut at its split points; equal pieces are one piece, with the net
//!    count of A and B edges running along it (its multiplicity, in the piece's canonical direction:
//!    left to right, or upwards when vertical).
//! 5. [`windings`] — the winding number of A and of B on each side of every piece, from one sweep over
//!    x: between two event x values no pieces cross, so they stack in a fixed order and the winding
//!    above one is the winding below the next.
//! 6. [`kept_edges`] — a piece is on the result's boundary when the operation holds on one side and
//!    not the other; it is directed with the result on its left.
//! 7. [`rings`] — kept edges joined head to tail, each taking the leftmost turn at its head, so shapes
//!    touching at a corner point stay separate rings.
//! 8. [`polygons`] — rings sorted into hulls (counter-clockwise) with their holes (clockwise), collinear
//!    vertices dropped, each ring starting at its lowest-then-leftmost point.
//!
//! A point is inside an operand where that operand's winding number is above zero (each polygon is
//! counted counter-clockwise), the same reading as the scanline.
//!
//! Exactness: every decision is an integer comparison (vyges-geom `seg`). The one place a result would
//! need rounding is a crossing of two edges between grid points. How the reference tools snap such a
//! point is not public, so the boolean returns [`Refusal::OffGrid`] naming the point, rather than a
//! rounded answer. This is decided on every crossing of the inputs, including crossings that would not
//! appear on the result's outline: a conservative refusal, never a silently different result.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::boolean::Op;
use crate::geom::Rect;
use vyges_geom::seg::{self, Crossing};

/// A point in database units.
pub type Pt = (i32, i32);

/// A polygon with holes. Rings are closed (first point repeated last); the hull runs
/// counter-clockwise, each hole clockwise. Each ring starts at its lowest, then leftmost, point and
/// has no collinear vertices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Polygon {
    pub hull: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

/// Why a boolean was not computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Two edges cross at a point off the database grid: `(x / den, y / den)`.
    OffGrid { x: i128, y: i128, den: i128 },
    /// An input polygon winds `winding` times (not 0 or 1) on one side of its edge through `at`: a
    /// self-intersecting polygon, whose reading depends on a fill rule.
    SelfOverlap { at: Pt, winding: i32 },
    /// A coordinate lies beyond the range the exact arithmetic accepts (`vyges_geom::seg::COORD_LIMIT`).
    Range(Pt),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::OffGrid { x, y, den } => write!(f, "off-grid intersection at ({x}/{den}, {y}/{den})"),
            Refusal::SelfOverlap { at, winding } => {
                write!(f, "self-intersecting polygon (winding {winding} beside ({}, {}))", at.0, at.1)
            }
            Refusal::Range(p) => write!(f, "coordinate out of range at ({}, {})", p.0, p.1),
        }
    }
}

/// The points of a ring without a repeated closing point.
fn open(poly: &[Pt]) -> &[Pt] {
    if poly.len() >= 2 && poly.first() == poly.last() {
        &poly[..poly.len() - 1]
    } else {
        poly
    }
}

/// True when every edge of every polygon is horizontal or vertical.
pub fn is_rectilinear(polys: &[Vec<Pt>]) -> bool {
    polys.iter().all(|p| {
        let r = open(p);
        (0..r.len()).all(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            a.0 == b.0 || a.1 == b.1
        })
    })
}

/// The boolean `a op b` as polygons with holes. Rectilinear input runs the scanline (fast path);
/// any other input runs [`boolean_general`].
pub fn boolean_any(a: &[Vec<Pt>], b: &[Vec<Pt>], op: Op) -> Result<Vec<Polygon>, Refusal> {
    if is_rectilinear(a) && is_rectilinear(b) {
        let rects = crate::boolean::boolean_poly(a, b, op);
        return Ok(polygons_of_rects(&rects));
    }
    boolean_general(a, b, op)
}

/// The rectangles of the scanline (a tiling) as polygons with holes, in this module's form.
pub fn polygons_of_rects(rects: &[Rect]) -> Vec<Polygon> {
    let rings: Vec<Vec<Pt>> = crate::contour::trace_contours(rects).iter().map(|r| open(r).to_vec()).collect();
    polygons(rings)
}

/// The boolean `a op b` on polygons with holes (as this module returns them: hulls
/// counter-clockwise, holes clockwise; each ring keeps its role). Rectilinear operands run the
/// scanline, each polygon tiled as its hull less its holes.
pub fn boolean_polygons(a: &[Polygon], b: &[Polygon], op: Op) -> Result<Vec<Polygon>, Refusal> {
    if let (Some(ta), Some(tb)) = (tiles_of(a), tiles_of(b)) {
        return Ok(polygons_of_rects(&crate::boolean::boolean(&ta, &tb, op)));
    }
    let rings = |ps: &[Polygon]| -> Vec<(Vec<Pt>, bool)> {
        ps.iter().flat_map(|p| std::iter::once((p.hull.clone(), false)).chain(p.holes.iter().map(|h| (h.clone(), true)))).collect()
    };
    run(directed_edges(&rings(a), &rings(b))?, op)
}

/// The tiles (rectangles) of rectilinear polygons with holes, for the scanline's callers; `None` when
/// a ring has an angled edge.
pub fn tiles_of(ps: &[Polygon]) -> Option<Vec<Rect>> {
    let mut out = Vec::new();
    for p in ps {
        if !is_rectilinear(std::slice::from_ref(&p.hull)) || !is_rectilinear(&p.holes) {
            return None;
        }
        out.extend(crate::boolean::boolean_poly(std::slice::from_ref(&p.hull), &p.holes, Op::Not));
    }
    Some(out)
}

/// The general any-angle boolean (no rectilinear fast path): the stages in order.
pub fn boolean_general(a: &[Vec<Pt>], b: &[Vec<Pt>], op: Op) -> Result<Vec<Polygon>, Refusal> {
    let plain = |ps: &[Vec<Pt>]| -> Vec<(Vec<Pt>, bool)> { ps.iter().map(|p| (p.clone(), false)).collect() };
    run(directed_edges(&plain(a), &plain(b))?, op)
}

fn run(edges: Vec<DirEdge>, op: Op) -> Result<Vec<Polygon>, Refusal> {
    let (splits, suspects) = split_points(&edges)?;
    fill_rule_free(&edges, &suspects)?;
    let pieces = pieces(&edges, splits);
    let w = windings(&pieces);
    let kept = kept_edges(&pieces, &w, op);
    let rings = rings(&kept);
    Ok(polygons(rings))
}

/// One input edge, directed so that its own polygon lies on its left; `tag` 0 for A, 1 for B; `poly`
/// numbers the input polygon it belongs to.
#[derive(Debug, Clone, Copy)]
struct DirEdge {
    p: Pt,
    q: Pt,
    tag: usize,
    poly: usize,
}

fn area2(r: &[Pt]) -> i128 {
    (0..r.len())
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            a.0 as i128 * b.1 as i128 - b.0 as i128 * a.1 as i128
        })
        .sum()
}

/// Stage 1: the directed edges of both operands, each ring counted counter-clockwise, or clockwise
/// when it is a hole (`true` beside it).
fn directed_edges(a: &[(Vec<Pt>, bool)], b: &[(Vec<Pt>, bool)]) -> Result<Vec<DirEdge>, Refusal> {
    let mut out = Vec::new();
    let mut n = 0;
    for (tag, polys) in [a, b].into_iter().enumerate() {
        for (poly, hole) in polys {
            n += 1;
            let r = open(poly);
            if r.len() < 3 {
                continue;
            }
            if let Some(&p) = r.iter().find(|p| !seg::in_range(**p)) {
                return Err(Refusal::Range(p));
            }
            let ccw = (area2(r) >= 0) != *hole;
            for i in 0..r.len() {
                let (p, q) = (r[i], r[(i + 1) % r.len()]);
                if p == q {
                    continue;
                }
                out.push(if ccw { DirEdge { p, q, tag, poly: n } } else { DirEdge { p: q, q: p, tag, poly: n } });
            }
        }
    }
    Ok(out)
}

/// Stage 2: for each edge, the points where it must be cut (its own ends included); and the polygons
/// that meet themselves other than at a shared vertex of consecutive edges.
fn split_points(edges: &[DirEdge]) -> Result<(Vec<Vec<Pt>>, BTreeSet<usize>), Refusal> {
    let mut suspects = BTreeSet::new();
    let mut splits: Vec<Vec<Pt>> = edges.iter().map(|e| vec![e.p, e.q]).collect();
    let xr = |e: &DirEdge| (e.p.0.min(e.q.0), e.p.0.max(e.q.0));
    let yr = |e: &DirEdge| (e.p.1.min(e.q.1), e.p.1.max(e.q.1));
    let mut order: Vec<usize> = (0..edges.len()).collect();
    order.sort_by_key(|&i| (xr(&edges[i]).0, i));
    // sweep over x: an edge is compared with every active edge whose x range reaches it
    let mut active: Vec<usize> = Vec::new();
    for &i in &order {
        let (xlo, _) = xr(&edges[i]);
        active.retain(|&j| xr(&edges[j]).1 >= xlo);
        let (ylo, yhi) = yr(&edges[i]);
        for &j in &active {
            let (jlo, jhi) = yr(&edges[j]);
            if jhi < ylo || jlo > yhi {
                continue;
            }
            let c = seg::intersection((edges[i].p, edges[i].q), (edges[j].p, edges[j].q));
            match c {
                Crossing::None => {}
                _ if edges[i].poly == edges[j].poly && !consecutive(&edges[i], &edges[j], &c) => {
                    suspects.insert(edges[i].poly);
                }
                _ => {}
            }
            match c {
                Crossing::Point(p) => match p.on_grid() {
                    Some(g) => {
                        splits[i].push(g);
                        splits[j].push(g);
                    }
                    None => return Err(Refusal::OffGrid { x: p.x, y: p.y, den: p.den }),
                },
                Crossing::Overlap(lo, hi) => {
                    splits[i].extend([lo, hi]);
                    splits[j].extend([lo, hi]);
                }
                Crossing::None => {}
            }
        }
        active.push(i);
    }
    Ok((splits, suspects))
}

/// Stage 3: every polygon that meets itself is read on its own, and must wind 0 or 1 times
/// everywhere (then every fill rule reads it alike).
fn fill_rule_free(edges: &[DirEdge], suspects: &BTreeSet<usize>) -> Result<(), Refusal> {
    for &poly in suspects {
        let own: Vec<DirEdge> = edges.iter().filter(|e| e.poly == poly).map(|e| DirEdge { tag: 0, ..*e }).collect();
        let (splits, _) = split_points(&own)?;
        let pcs = pieces(&own, splits);
        for (pc, w) in pcs.iter().zip(windings(&pcs)) {
            for side in [w.left[0], w.right[0]] {
                if !(0..=1).contains(&side) {
                    return Err(Refusal::SelfOverlap { at: pc.p, winding: side });
                }
            }
        }
    }
    Ok(())
}

/// True when two edges of one polygon meet only at the vertex one ends and the other starts at.
fn consecutive(a: &DirEdge, b: &DirEdge, c: &Crossing) -> bool {
    match c {
        Crossing::Point(p) => p.on_grid().is_some_and(|g| (a.q == b.p && g == a.q) || (b.q == a.p && g == b.q)),
        _ => false,
    }
}

/// A piece of the arrangement, in canonical direction `p -> q` (`p < q` by x, then y), with the net
/// count of A and B edges running `p -> q` along it.
#[derive(Debug, Clone, Copy)]
struct Piece {
    p: Pt,
    q: Pt,
    m: [i32; 2],
}

/// Stage 3: every edge cut at its split points; equal pieces merged with their multiplicities.
fn pieces(edges: &[DirEdge], splits: Vec<Vec<Pt>>) -> Vec<Piece> {
    let mut by_key: BTreeMap<(Pt, Pt), [i32; 2]> = BTreeMap::new();
    for (e, mut pts) in edges.iter().zip(splits) {
        let along = |p: &Pt| seg::dot(e.p, e.q, *p);
        pts.sort_by_key(along);
        pts.dedup();
        for w in pts.windows(2) {
            let (s, t) = (w[0], w[1]);
            let (key, sign) = if s < t { ((s, t), 1) } else { ((t, s), -1) };
            by_key.entry(key).or_insert([0, 0])[e.tag] += sign;
        }
    }
    by_key.into_iter().filter(|(_, m)| *m != [0, 0]).map(|((p, q), m)| Piece { p, q, m }).collect()
}

/// Winding numbers of A and B on the left and right of a piece (left of its canonical direction:
/// above a non-vertical piece, west of a vertical one). `left = right + m`.
#[derive(Debug, Clone, Copy, Default)]
struct Sides {
    left: [i32; 2],
    right: [i32; 2],
}

fn add(w: [i32; 2], m: [i32; 2]) -> [i32; 2] {
    [w[0] + m[0], w[1] + m[1]]
}

/// `2 * dx * y(x2 / 2)` for a non-vertical piece (dx > 0): its height at the half-integer abscissa
/// `x2 / 2`, scaled by `2 dx` so it is an integer.
fn y_scaled(pc: &Piece, x2: i128) -> i128 {
    let (x1, y1) = (pc.p.0 as i128, pc.p.1 as i128);
    let (dx, dy) = (pc.q.0 as i128 - x1, pc.q.1 as i128 - y1);
    2 * y1 * dx + (x2 - 2 * x1) * dy
}

/// Order of two non-vertical pieces at abscissa `x2 / 2` (both span it): by height there.
fn below(a: &Piece, b: &Piece, x2: i128) -> std::cmp::Ordering {
    let (dxa, dxb) = ((a.q.0 - a.p.0) as i128, (b.q.0 - b.p.0) as i128);
    (y_scaled(a, x2) * dxb).cmp(&(y_scaled(b, x2) * dxa))
}

/// Stage 4: the winding numbers on both sides of every piece, by one sweep over x.
fn windings(pieces: &[Piece]) -> Vec<Sides> {
    let mut sides = vec![Sides::default(); pieces.len()];
    let mut xs: Vec<i32> = pieces.iter().flat_map(|p| [p.p.0, p.q.0]).collect();
    xs.sort_unstable();
    xs.dedup();
    let mut starts: HashMap<i32, Vec<usize>> = HashMap::new();
    let mut ends: HashMap<i32, Vec<usize>> = HashMap::new();
    let mut verticals: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, pc) in pieces.iter().enumerate() {
        if pc.p.0 == pc.q.0 {
            verticals.entry(pc.p.0).or_default().push(i);
        } else {
            starts.entry(pc.p.0).or_default().push(i);
            ends.entry(pc.q.0).or_default().push(i);
        }
    }
    // active: non-vertical pieces spanning the current slab, bottom to top
    let mut active: Vec<usize> = Vec::new();
    for k in 0..xs.len() {
        let x = xs[k];
        if let Some(es) = ends.get(&x) {
            // remove by position in the previous slab, where every active piece is ordered
            let x2 = x as i128 + xs[k - 1] as i128;
            for &e in es {
                let pos = active.partition_point(|&j| below(&pieces[j], &pieces[e], x2) == std::cmp::Ordering::Less);
                debug_assert_eq!(active.get(pos), Some(&e));
                active.remove(pos);
            }
        }
        if let Some(ss) = starts.get(&x) {
            let x2 = x as i128 + xs[k + 1] as i128;
            let mut ss = ss.clone();
            ss.sort_by(|&a, &b| below(&pieces[a], &pieces[b], x2));
            for s in ss {
                let pos = active.partition_point(|&j| below(&pieces[j], &pieces[s], x2) == std::cmp::Ordering::Less);
                let under = if pos == 0 { [0, 0] } else { sides[active[pos - 1]].left };
                sides[s] = Sides { right: under, left: add(under, pieces[s].m) };
                active.insert(pos, s);
            }
        }
        if let Some(vs) = verticals.get(&x) {
            for &v in vs {
                // the winding just east of the piece's midpoint is the slab's winding at that height
                let (y0, y1) = (pieces[v].p.1 as i128, pieces[v].q.1 as i128);
                let x2 = 2 * x as i128;
                let pos = active.partition_point(|&j| {
                    let pc = &pieces[j];
                    let dx = (pc.q.0 - pc.p.0) as i128;
                    // 2 y_j(x) < y0 + y1, scaled by dx > 0
                    y_scaled(pc, x2) < (y0 + y1) * dx
                });
                let east = if pos == 0 { [0, 0] } else { sides[active[pos - 1]].left };
                sides[v] = Sides { right: east, left: add(east, pieces[v].m) };
            }
        }
    }
    sides
}

fn holds(op: Op, w: [i32; 2]) -> bool {
    let (a, b) = (w[0] > 0, w[1] > 0);
    match op {
        Op::And => a && b,
        Op::Or => a || b,
        Op::Not => a && !b,
        Op::Xor => a != b,
    }
}

/// Stage 5: the pieces on the result's boundary, directed with the result on their left.
fn kept_edges(pieces: &[Piece], sides: &[Sides], op: Op) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    for (pc, s) in pieces.iter().zip(sides) {
        match (holds(op, s.left), holds(op, s.right)) {
            (true, false) => out.push((pc.p, pc.q)),
            (false, true) => out.push((pc.q, pc.p)),
            _ => {}
        }
    }
    out
}

/// Half of the turn circle a direction lies in, counted counter-clockwise from `r`: 0 for angles in
/// [0, 180) degrees, 1 for [180, 360).
fn half(r: (i64, i64), v: (i64, i64)) -> u8 {
    let c = r.0 as i128 * v.1 as i128 - r.1 as i128 * v.0 as i128;
    let d = r.0 as i128 * v.0 as i128 + r.1 as i128 * v.1 as i128;
    if c > 0 || (c == 0 && d > 0) {
        0
    } else {
        1
    }
}

/// Stage 6: kept edges joined into closed rings. At each head the walk takes the outgoing edge
/// first clockwise from the way it came in (the leftmost turn), so the result on its left stays one
/// sector: shapes meeting only at a point are separate rings.
fn rings(kept: &[(Pt, Pt)]) -> Vec<Vec<Pt>> {
    let mut from: HashMap<Pt, Vec<usize>> = HashMap::new();
    for (i, e) in kept.iter().enumerate() {
        from.entry(e.0).or_default().push(i);
    }
    let dir = |e: &(Pt, Pt)| ((e.1 .0 - e.0 .0) as i64, (e.1 .1 - e.0 .1) as i64);
    let next = |i: usize| -> usize {
        let (dx, dy) = dir(&kept[i]);
        let r = (-dx, -dy);
        let cands = &from[&kept[i].1];
        // largest counter-clockwise angle from r = first clockwise from r
        *cands
            .iter()
            .max_by(|&&a, &&b| {
                let (va, vb) = (dir(&kept[a]), dir(&kept[b]));
                let (ha, hb) = (half(r, va), half(r, vb));
                ha.cmp(&hb).then_with(|| {
                    // same half: a before b counter-clockwise when cross(va, vb) > 0
                    let c = va.0 as i128 * vb.1 as i128 - va.1 as i128 * vb.0 as i128;
                    0.cmp(&c)
                })
            })
            .expect("a boundary edge's head has an outgoing edge")
    };
    let mut seen = vec![false; kept.len()];
    let mut out = Vec::new();
    for start in 0..kept.len() {
        if seen[start] {
            continue;
        }
        let mut ring = Vec::new();
        let mut i = start;
        while !seen[i] {
            seen[i] = true;
            ring.push(kept[i].0);
            i = next(i);
        }
        out.push(ring);
    }
    out
}

#[derive(PartialEq, Eq)]
enum Place {
    Inside,
    Outside,
    Boundary,
}

/// Where the point `(px2 / 2, py2 / 2)` lies relative to the ring (crossing count, exact).
fn place(px2: i64, py2: i64, ring: &[Pt]) -> Place {
    let n = ring.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (ax, ay, bx, by) = (2 * a.0 as i64, 2 * a.1 as i64, 2 * b.0 as i64, 2 * b.1 as i64);
        let c = (bx - ax) as i128 * (py2 - ay) as i128 - (by - ay) as i128 * (px2 - ax) as i128;
        if c == 0 && ax.min(bx) <= px2 && px2 <= ax.max(bx) && ay.min(by) <= py2 && py2 <= ay.max(by) {
            return Place::Boundary;
        }
        if (ay > py2) != (by > py2) {
            // the edge crosses the horizontal line through the point: right of it?
            let right = if by > ay { c > 0 } else { c < 0 };
            if right {
                inside = !inside;
            }
        }
    }
    if inside {
        Place::Inside
    } else {
        Place::Outside
    }
}

/// A ring with collinear vertices dropped, starting at its lowest-then-leftmost point, closed.
fn normal(ring: &[Pt]) -> Vec<Pt> {
    let n = ring.len();
    let mut v: Vec<Pt> = (0..n)
        .filter(|&i| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            seg::orient(a, b, c) != 0 || seg::dot(b, a, c) > 0
        })
        .map(|i| ring[i])
        .collect();
    if let Some(k) = (0..v.len()).min_by_key(|&i| (v[i].1, v[i].0)) {
        v.rotate_left(k);
    }
    if let Some(&f) = v.first() {
        v.push(f);
    }
    v
}

/// Stage 7: rings sorted into hulls with their holes. A hole belongs to the smallest hull holding it,
/// tested at the midpoint of one of its edges that is not on that hull's outline.
fn polygons(rings: Vec<Vec<Pt>>) -> Vec<Polygon> {
    let (mut hulls, mut holes): (Vec<Vec<Pt>>, Vec<Vec<Pt>>) = (Vec::new(), Vec::new());
    for r in rings {
        if r.len() < 3 {
            continue;
        }
        match area2(&r) {
            a if a > 0 => hulls.push(r),
            a if a < 0 => holes.push(r),
            _ => {}
        }
    }
    let areas: Vec<i128> = hulls.iter().map(|h| area2(h)).collect();
    let mut own: Vec<Vec<Vec<Pt>>> = vec![Vec::new(); hulls.len()];
    for h in holes {
        let mut best: Option<usize> = None;
        for (k, hull) in hulls.iter().enumerate() {
            let inside = (0..h.len()).find_map(|i| {
                let (a, b) = (h[i], h[(i + 1) % h.len()]);
                match place(a.0 as i64 + b.0 as i64, a.1 as i64 + b.1 as i64, hull) {
                    Place::Inside => Some(true),
                    Place::Outside => Some(false),
                    Place::Boundary => None,
                }
            });
            if inside == Some(true) && best.is_none_or(|b| areas[k] < areas[b]) {
                best = Some(k);
            }
        }
        if let Some(k) = best {
            own[k].push(normal(&h));
        }
    }
    let mut out: Vec<Polygon> = hulls
        .iter()
        .zip(own)
        .map(|(h, mut hs)| {
            hs.sort();
            Polygon { hull: normal(h), holes: hs }
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(a: Pt, b: Pt, c: Pt) -> Vec<Pt> {
        vec![a, b, c]
    }
    fn sq(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<Pt> {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }
    fn area(ps: &[Polygon]) -> i128 {
        ps.iter().map(|p| area2(open(&p.hull)) + p.holes.iter().map(|h| area2(open(h))).sum::<i128>()).sum()
    }

    /// Rule: two 45-degree triangles whose diagonals cross on the grid intersect in the exact
    /// diamond between them.
    #[test]
    fn diagonal_triangles_and() {
        let a = vec![tri((0, 0), (10, 0), (0, 10))]; // below x + y = 10
        let b = vec![tri((10, 10), (0, 10), (10, 0))]; // above x + y = 10: touches a along the diagonal
        assert_eq!(boolean_any(&a, &b, Op::And).unwrap(), vec![]);
        let u = boolean_any(&a, &b, Op::Or).unwrap();
        assert_eq!(u, vec![Polygon { hull: vec![(0, 0), (10, 0), (10, 10), (0, 10), (0, 0)], holes: vec![] }]);
        // a square rotated 45 degrees AND the box [0,10]^2 around the same centre
        let d = vec![vec![(5, -3), (13, 5), (5, 13), (-3, 5)]];
        let s = vec![sq(0, 0, 10, 10)];
        let r = boolean_any(&d, &s, Op::And).unwrap();
        assert_eq!(
            r,
            vec![Polygon {
                hull: vec![(2, 0), (8, 0), (10, 2), (10, 8), (8, 10), (2, 10), (0, 8), (0, 2), (2, 0)],
                holes: vec![]
            }]
        );
        assert_eq!(area(&r), 2 * (100 - 4 * 2));
    }

    /// Rule: a crossing off the grid is refused by name, never rounded.
    #[test]
    fn off_grid_crossing_is_refused() {
        let a = vec![tri((0, 0), (10, 10), (0, 10))];
        let b = vec![tri((0, 3), (10, -7), (10, 3))];
        let e = boolean_any(&a, &b, Op::And).unwrap_err();
        assert_eq!(e, Refusal::OffGrid { x: 3, y: 3, den: 2 });
        assert_eq!(e.to_string(), "off-grid intersection at (3/2, 3/2)");
    }

    /// Rule: NOT of an angled shape leaves a hole (clockwise ring inside the counter-clockwise hull);
    /// XOR of a shape with itself is empty; clockwise input reads the same as counter-clockwise.
    #[test]
    fn holes_orientation_and_self_xor() {
        let s = vec![sq(0, 0, 20, 20)];
        let d = vec![vec![(10, 4), (16, 10), (10, 16), (4, 10)]];
        let r = boolean_any(&s, &d, Op::Not).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].holes, vec![vec![(10, 4), (4, 10), (10, 16), (16, 10), (10, 4)]]);
        assert_eq!(boolean_any(&d, &d, Op::Xor).unwrap(), vec![]);
        let mut cw = d[0].clone();
        cw.reverse();
        assert_eq!(boolean_any(&s, &[cw], Op::Not).unwrap(), r);
    }

    /// Rule: a polygon whose own edges cross is refused by name (its clockwise lobe is inside under one
    /// fill rule and outside under another); one touching itself at a vertex, or a keyhole whose cut
    /// edges run over each other, is read.
    #[test]
    fn self_crossing_polygon_is_refused() {
        let bow = vec![vec![(10, 5), (9, 5), (9, 2), (8, 1)]];
        let e = boolean_any(&bow, &[], Op::Or).unwrap_err();
        assert!(matches!(e, Refusal::SelfOverlap { winding: -1, .. }), "{e:?}");
        assert!(e.to_string().starts_with("self-intersecting polygon (winding -1 beside"));
        // no transversal crossing: the boundary passes through its own vertex (6, -3) on the closing
        // edge, and the lobe beyond it winds the other way
        let t = vec![vec![(4, -3), (6, -2), (6, -3), (8, -4), (11, -3)]];
        assert!(matches!(boolean_any(&t, &[], Op::Or).unwrap_err(), Refusal::SelfOverlap { winding: -1, .. }));
        // a polygon touching itself at one point with both lobes the same way round is read
        let pinch = vec![vec![(0, 0), (10, 0), (5, 5), (10, 10), (0, 10), (5, 5)]];
        assert_eq!(boolean_any(&pinch, &[], Op::Or).unwrap().len(), 2);
        // a square with a diamond hole cut in through a keyhole along y = 10
        let key = vec![vec![(0, 0), (20, 0), (20, 10), (16, 10), (10, 4), (4, 10), (10, 16), (16, 10), (20, 10), (20, 20), (0, 20)]];
        let r = boolean_any(&key, &[], Op::Or).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].holes.len(), 1);
    }

    /// Rule: polygon-with-hole operands keep their holes (a hole ring is not turned into a hull).
    #[test]
    fn polygons_with_holes_as_operands() {
        let ring = boolean_any(&[sq(0, 0, 20, 20)], &[vec![(10, 4), (16, 10), (10, 16), (4, 10)]], Op::Not).unwrap();
        // a diamond inside the hole touches nothing of the ring
        let inner = boolean_any(&[vec![(10, 7), (13, 10), (10, 13), (7, 10)]], &[], Op::Or).unwrap();
        assert_eq!(boolean_polygons(&ring, &inner, Op::And).unwrap(), vec![]);
        assert_eq!(boolean_polygons(&ring, &inner, Op::Or).unwrap().len(), 2);
        // rectilinear rings with holes take the scanline and agree with the general method
        let frame = boolean_any(&[sq(0, 0, 30, 30)], &[sq(10, 10, 20, 20)], Op::Not).unwrap();
        let bar = boolean_any(&[sq(5, 12, 25, 18)], &[], Op::Or).unwrap();
        let fast = boolean_polygons(&frame, &bar, Op::Xor).unwrap();
        let gen = boolean_general(&[sq(0, 0, 30, 30)], &[sq(10, 10, 20, 20)], Op::Not).unwrap();
        assert_eq!(gen, frame);
        let frame4 = [sq(0, 0, 10, 30), sq(20, 0, 30, 30), sq(0, 0, 30, 10), sq(0, 20, 30, 30)];
        assert_eq!(fast, boolean_general(&frame4, &[sq(5, 12, 25, 18)], Op::Xor).unwrap());
        assert_eq!(fast.len(), 2, "the hole grows round an island of the bar");
        assert_eq!(tiles_of(&frame).unwrap().iter().map(|t| t.area()).sum::<i64>(), 800);
        assert!(tiles_of(&ring).is_none());
    }

    /// Rule: shapes meeting at one corner point stay two polygons.
    #[test]
    fn corner_touch_is_two_polygons() {
        let a = vec![tri((0, 0), (10, 0), (10, 10)), tri((10, 10), (20, 10), (20, 20))];
        let r = boolean_any(&a, &[], Op::Or).unwrap();
        assert_eq!(r.len(), 2);
    }

    /// Rule: the general method gives exactly the scanline's polygons on rectilinear input.
    #[test]
    fn general_equals_scanline_on_rectilinear() {
        let a = vec![sq(0, 0, 60, 40), sq(20, 30, 90, 80), sq(70, 0, 100, 50)];
        let b = vec![sq(30, 10, 80, 70), sq(0, 50, 40, 100), sq(45, 45, 55, 55)];
        for op in [Op::And, Op::Or, Op::Not, Op::Xor] {
            assert_eq!(boolean_general(&a, &b, op).unwrap(), boolean_any(&a, &b, op).unwrap(), "{op:?}");
        }
    }
}
