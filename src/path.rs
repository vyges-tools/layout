//! Centre-line paths (wires): their ends, and the outline they draw.
//!
//! [`crate::gds::Element::Path`] is a centre line with a full width and **flush** ends. A file can
//! also say that a path runs on past its end points; the readers move the end points out by that much
//! ([`extend_ends`]), so every user of the element sees the drawn length.

use crate::boolean::{boolean, Op};
use crate::contour::trace_contours;
use crate::geom::Rect;

/// Move the first point out by `start` and the last one by `end`, along their segments (a negative
/// amount moves them in). A path without two different points has no direction and stays as it is.
pub fn extend_ends(pts: &mut [(i32, i32)], start: i32, end: i32) {
    let n = pts.len();
    // the end point and the nearest different point give the direction
    let moved = |pts: &[(i32, i32)], at: usize, from: Option<&(i32, i32)>, by: i32| {
        let p = pts[at];
        let Some(&q) = from else { return p };
        let (dx, dy) = ((p.0 - q.0) as f64, (p.1 - q.1) as f64);
        let f = by as f64 / dx.hypot(dy);
        (p.0 + (dx * f).round() as i32, p.1 + (dy * f).round() as i32)
    };
    if n < 2 {
        return;
    }
    let first = moved(pts, 0, pts.iter().find(|q| **q != pts[0]), start);
    let last = moved(pts, n - 1, pts.iter().rev().find(|q| **q != pts[n - 1]), end);
    pts[0] = first;
    pts[n - 1] = last;
}

/// The closed outline of a path of full `width` whose segments are all horizontal or vertical, with
/// square corners at its bends. `None` when it draws nothing, has a slanted segment, or closes on
/// itself round a hole: one rectilinear outline cannot describe those.
///
/// An odd width cannot be centred on the grid; the extra unit goes to the upper or right side.
pub fn outline(width: i32, pts: &[(i32, i32)]) -> Option<Vec<(i32, i32)>> {
    let mut line: Vec<(i32, i32)> = pts.to_vec();
    line.dedup();
    if width <= 0 || line.len() < 2 || line.windows(2).any(|w| w[0].0 != w[1].0 && w[0].1 != w[1].1) {
        return None;
    }
    let (lo, hi) = (width / 2, width - width / 2);
    let last = line.len() - 2;
    let rects: Vec<Rect> = line
        .windows(2)
        .enumerate()
        .map(|(i, w)| {
            let (a, b) = (w[0], w[1]);
            // at a bend the segment runs on to the far side of the other one; at an end it stops
            let (at_a, at_b) = (i > 0, i < last);
            let span = |a: i32, b: i32| {
                let (low, low_bend, high, high_bend) = if a < b { (a, at_a, b, at_b) } else { (b, at_b, a, at_a) };
                (if low_bend { low - lo } else { low }, if high_bend { high + hi } else { high })
            };
            if a.1 == b.1 {
                let (x0, x1) = span(a.0, b.0);
                Rect { x0, y0: a.1 - lo, x1, y1: a.1 + hi }
            } else {
                let (y0, y1) = span(a.1, b.1);
                Rect { x0: a.0 - lo, y0, x1: a.0 + hi, y1 }
            }
        })
        .collect();
    if let [one] = rects[..] {
        return Some(one.as_boundary());
    }
    let mut rings = trace_contours(&boolean(&rects, &[], Op::Or));
    if rings.len() == 1 { rings.pop() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::bbox;

    fn area(pts: &[(i32, i32)]) -> i64 {
        let n = pts.len();
        let twice: i64 = (0..n)
            .map(|i| (pts[i], pts[(i + 1) % n]))
            .map(|(p, q)| p.0 as i64 * q.1 as i64 - q.0 as i64 * p.1 as i64)
            .sum();
        twice.abs() / 2
    }

    #[test]
    fn a_straight_path_is_a_box_with_flush_ends_whichever_way_it_runs() {
        let want = Rect { x0: 0, y0: -85, x1: 920, y1: 85 }.as_boundary();
        assert_eq!(outline(170, &[(0, 0), (920, 0)]), Some(want.clone()));
        assert_eq!(outline(170, &[(920, 0), (920, 0), (0, 0)]), Some(want));
        let up = outline(10, &[(0, 0), (0, 100)]).unwrap();
        assert_eq!(bbox(&up), Some(Rect { x0: -5, y0: 0, x1: 5, y1: 100 }));
    }

    #[test]
    fn a_bend_has_a_full_square_corner() {
        let l = outline(20, &[(0, 0), (100, 0), (100, 50)]).unwrap();
        assert_eq!(bbox(&l), Some(Rect { x0: 0, y0: -10, x1: 110, y1: 50 }));
        // 100 x 20 along, 20 x 50 up from the centre line, and the outer corner
        assert_eq!(area(&l), 110 * 20 + 20 * 40);
    }

    #[test]
    fn an_odd_width_keeps_its_width() {
        let p = outline(85, &[(0, 0), (100, 0)]).unwrap();
        assert_eq!(bbox(&p), Some(Rect { x0: 0, y0: -42, x1: 100, y1: 43 }));
    }

    #[test]
    fn what_one_outline_cannot_describe_is_refused() {
        assert_eq!(outline(10, &[(0, 0), (50, 50)]), None, "slanted");
        assert_eq!(outline(0, &[(0, 0), (50, 0)]), None, "no width");
        assert_eq!(outline(10, &[(5, 5), (5, 5)]), None, "no length");
        assert_eq!(outline(10, &[(0, 0), (100, 0), (100, 100), (0, 100), (0, 0)]), None, "a ring round a hole");
    }

    #[test]
    fn ends_move_along_their_own_segments() {
        let mut p = [(0, 0), (100, 0), (100, 50)];
        extend_ends(&mut p, 10, 7);
        assert_eq!(p, [(-10, 0), (100, 0), (100, 57)]);
        let mut p = [(0, 0), (0, 0), (100, 0)];
        extend_ends(&mut p, 10, -5);
        assert_eq!(p, [(-10, 0), (0, 0), (95, 0)]);
        let mut p = [(3, 3), (3, 3)];
        extend_ends(&mut p, 10, 10);
        assert_eq!(p, [(3, 3), (3, 3)]);
    }
}
