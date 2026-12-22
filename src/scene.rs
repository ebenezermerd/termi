//! Pictures of many programs at once: the star map, and the cubes of a family.

use crate::grid::{noise, Grid, ACCENT, DOT, DX, DY, FAINT, SOFT};

const GOLDEN: f64 = 2.39996;
/// Size of a character in pixels.
const CW: f64 = 9.0;
const CH: f64 = 20.0;

/// A group of stars, with its centre in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cluster {
    pub x: f64,
    pub y: f64,
    pub n: usize,
    /// Space between stars.
    pub gap: f64,
}

impl Cluster {
    fn radius(&self) -> f64 {
        self.gap * (self.n as f64).sqrt() + 9.0
    }

    /// Where a star is, in dots.
    pub fn star(&self, i: usize) -> (f64, f64) {
        let a = i as f64 * GOLDEN + self.n as f64;
        let r = self.gap * (i as f64 + 0.6).sqrt();
        ((self.x + a.cos() * r) / DX, (self.y + a.sin() * r) / DY)
    }

    /// The character row for its name.
    pub fn label_row(&self) -> usize {
        ((self.y + self.radius()) / CH).ceil() as usize
    }
}

/// Finds room for each group. `names` are lengths in characters. Groups that do not fit are left
/// out from the end.
pub fn arrange(groups: &[(usize, usize)], cols: usize, rows: usize) -> Vec<Cluster> {
    let mut count = groups.len();
    while count > 0 {
        let mut gap = 30.0;
        while gap >= 9.0 {
            if let Some(all) = place(&groups[..count], cols, rows, gap) {
                return all;
            }
            gap *= 0.88;
        }
        count -= 1;
    }
    Vec::new()
}

fn place(groups: &[(usize, usize)], cols: usize, rows: usize, gap: f64) -> Option<Vec<Cluster>> {
    let (w, h) = (cols as f64 * CW, rows as f64 * CH);
    // Left, top, right and bottom of what is taken, with the name below each circle.
    let mut taken: Vec<[f64; 4]> = Vec::new();
    let mut all = Vec::new();
    for (n, name) in groups {
        let mut c = Cluster {
            x: 0.0,
            y: 0.0,
            n: *n,
            gap,
        };
        let r = c.radius();
        let half = r.max((*name as f64 + 2.0) * CW / 2.0);
        let mut best: Option<(f64, [f64; 4])> = None;
        for row in 0..rows {
            for col in 0..cols {
                let (x, y) = (col as f64 * CW, row as f64 * CH);
                let b = [x - half, y - r, x + half, y + r + CH * 1.6];
                let fits = b[0] >= 0.0 && b[1] >= 0.0 && b[2] <= w && b[3] <= h;
                let free = taken
                    .iter()
                    .all(|t| b[2] <= t[0] || b[0] >= t[2] || b[3] <= t[1] || b[1] >= t[3]);
                let off = ((x - w / 2.0) / w).hypot((y - h / 2.0) / h);
                if fits && free && best.is_none_or(|(d, _)| off < d) {
                    best = Some((off, b));
                    (c.x, c.y) = (x, y);
                }
            }
        }
        taken.push(best?.1);
        all.push(c);
    }
    Some(all)
}

/// Draws the map. `marked` holds the group and star of what stands out.
pub fn stars(
    g: &mut Grid,
    all: &[Cluster],
    marked: &[(usize, usize)],
    chosen: Option<usize>,
    f: f64,
) {
    for (q, c) in all.iter().enumerate() {
        let on = chosen == Some(q);
        let r = c.radius();
        let (cx, cy) = (c.x / DX, c.y / DY);
        let gap = if on { 7.0 } else { 10.0 };
        g.arc(cx, cy, r, if on { DOT } else { FAINT }, gap);
        if on {
            for i in 0..12 {
                let a = f * 0.05 - f64::from(i) * 0.05;
                g.put(cx + a.cos() * r / DX, cy + a.sin() * r / DY, ACCENT);
            }
        }
        for i in 0..c.n {
            let (x, y) = c.star(i);
            let z = i as f64;
            let glints = noise(z + ((f + z * 7.0) / 16.0).floor(), q as f64) > 0.86;
            let level = match chosen {
                Some(_) if on => DOT,
                Some(_) => FAINT,
                None if glints => DOT,
                None => SOFT,
            };
            let size = if c.gap > 18.0 { 2 } else { 1 };
            g.block(x, y, size, size, level);
            if on || (glints && chosen.is_none()) {
                g.put(x + 1.0, y, level);
            }
        }
    }
    for (n, (q, i)) in marked.iter().enumerate() {
        let Some(c) = all.get(*q) else { continue };
        let (x, y) = c.star(*i);
        let (x, y) = (x.round(), y.round());
        g.wipe(x - 3.0, y - 3.0, x + 4.0, y + 4.0);
        g.block(x, y, 2, 2, ACCENT);
        g.arc(x + 0.5, y + 0.5, 14.0, ACCENT, 5.5);
        let beat = (f + n as f64 * 6.0) % 30.0;
        if beat < 14.0 {
            g.arc(x + 0.5, y + 0.5, 14.0 + beat * 3.0, ACCENT, 14.0);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    Plain,
    Chosen,
    /// It would notice if the chosen one stopped.
    Hit,
}

/// The middle of each cube in pixels. What others use stands below what uses it.
pub fn seats(low: &[bool], cols: usize, rows: usize) -> Vec<(f64, f64)> {
    let (w, h) = (cols as f64 * CW, rows as f64 * CH);
    let n = low.len();
    let mixed = low.iter().any(|l| *l) && !low.iter().all(|l| *l);
    let below = |i: usize| {
        if mixed {
            low[i]
        } else {
            n > 3 && i >= n.div_ceil(2)
        }
    };
    let two = (0..n).any(below);
    let mut at = [0usize; 2];
    let total = [
        (0..n).filter(|i| !below(*i)).count(),
        (0..n).filter(|i| below(*i)).count(),
    ];
    (0..n)
        .map(|i| {
            let r = usize::from(below(i));
            at[r] += 1;
            // Every second one sits a little lower, so that lines do not run into each other.
            let dip = if total[r] > 2 && at[r].is_multiple_of(2) {
                h * 0.06
            } else {
                0.0
            };
            let x = w * (at[r] as f64 - 0.5) / total[r] as f64;
            let y = match (two, r) {
                (false, _) => 0.44,
                (true, 0) => 0.2,
                _ => 0.68,
            };
            (x, h * y + dip)
        })
        .collect()
}

pub fn cubes(g: &mut Grid, seats: &[(f64, f64)], looks: &[Look], links: &[(usize, usize)], f: f64) {
    let small = g.w < 120;
    let (w, h) = if small { (44.0, 26.0) } else { (74.0, 44.0) };
    for (e, (a, b)) in links.iter().enumerate() {
        let (Some(p), Some(q)) = (seats.get(*a), seats.get(*b)) else {
            continue;
        };
        let at = |z: f64| ((p.0 + (q.0 - p.0) * z) / DX, (p.1 + (q.1 - p.1) * z) / DY);
        g.line(at(0.0), at(1.0), SOFT, 3);
        let hit = looks[*b] == Look::Chosen;
        for k in 0..3 {
            let u = (f * 0.016 + f64::from(k) / 3.0 + e as f64 * 0.13) % 1.0;
            for s in 0..if hit { 4 } else { 2 } {
                let (x, y) = at((u + f64::from(s) * 0.012).min(1.0));
                g.put(x, y, if hit { ACCENT } else { DOT });
            }
        }
    }
    for (i, ((x, y), look)) in seats.iter().zip(looks).enumerate() {
        g.wipe(
            (x - w * 0.8) / DX,
            (y - h) / DY,
            (x + w * 0.8) / DX,
            (y + h) / DY,
        );
        let (sin, cos) = (f * 0.012 + i as f64 * 0.7).sin_cos();
        let at = |u: f64, v: f64, z: f64| {
            (
                (x + (u * cos - v * sin) * w * 0.7) / DX,
                (y + (u * sin + v * cos) * w * 0.25 - z) / DY,
            )
        };
        let (level, gap) = match look {
            Look::Hit => (ACCENT, 2),
            _ => (DOT, 1),
        };
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            for z in [h / 2.0, -h / 2.0] {
                g.line(at(a.0, a.1, z), at(b.0, b.1, z), level, gap);
            }
            g.line(at(a.0, a.1, h / 2.0), at(a.0, a.1, -h / 2.0), level, gap);
        }
        if *look == Look::Chosen {
            for u in -3..=3 {
                for v in -3..=3 {
                    let (px, py) = at(f64::from(u) * 0.25, f64::from(v) * 0.25, h / 2.0);
                    g.put(px, py, ACCENT);
                }
            }
        }
    }
}

/// A face in the middle. It sleeps while there is nothing to watch.
pub fn face(g: &mut Grid, sleeps: bool, f: f64) {
    for i in 0..46 {
        let i = f64::from(i);
        let (x, y) = (noise(i, 1.0) * g.fw(), noise(i, 2.0) * g.fh());
        if (x - g.fw() / 2.0).abs() > g.fh() * 0.45 {
            let shines = noise(i + (f / 20.0).floor(), 3.0) > 0.8;
            g.put(x, y, if shines { SOFT } else { FAINT });
        }
    }
    let r = (g.fh() * DY * 0.42).min(g.fw() * DX * 0.3);
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0 + (f * 0.05).sin() * 0.8);
    g.arc(cx, cy, r, DOT, 7.0);
    g.arc(cx, cy, r * 0.84, FAINT, 11.0);
    let wide = (r * 0.11 / DX).round().max(1.0);
    let blinks = f % 46.0 < 3.0;
    let tall = if sleeps || blinks {
        0.0
    } else {
        (r * 0.1 / DY).round().max(1.0)
    };
    let look = if sleeps {
        0.0
    } else {
        (f * 0.03).sin() * r * 0.2 / DX
    };
    for side in [-1.0, 1.0] {
        let ex = cx + side * r * 0.36 / DX + look;
        let level = if sleeps { SOFT } else { ACCENT };
        let size = (2.0 * wide + 1.0, 2.0 * tall + 1.0);
        g.block(
            ex - wide,
            cy - tall,
            size.0 as usize,
            size.1 as usize,
            level,
        );
        if sleeps {
            // The corners of a closed eye turn up.
            g.put(ex - wide, cy - 1.0, SOFT);
            g.put(ex + wide, cy - 1.0, SOFT);
        }
    }
    if sleeps {
        for k in 0..3 {
            let u = (f * 0.012 + f64::from(k) / 3.0) % 1.0;
            let x = cx + r * (0.75 + u * 0.7) / DX;
            let y = cy - r * (0.7 + u * 0.8) / DY + 2.0;
            let n = (2.0 + u * 4.0).round().max(3.0);
            let level = if u > 0.8 { FAINT } else { SOFT };
            g.line((x, y), (x + n, y), level, 1);
            g.line((x + n, y), (x, y + n), level, 1);
            g.line((x, y + n), (x + n, y + n), level, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_never_overlap_and_the_largest_stay() {
        let groups = [
            (84, 5),
            (52, 6),
            (41, 11),
            (33, 10),
            (31, 7),
            (28, 10),
            (24, 13),
            (19, 8),
        ];
        for (cols, rows) in [(88, 34), (50, 20), (120, 40)] {
            let all = arrange(&groups, cols, rows);
            assert!(!all.is_empty(), "{cols} by {rows}");
            for (i, a) in all.iter().enumerate() {
                assert_eq!(a.n, groups[i].0);
                assert!(a.label_row() < rows);
                for b in &all[..i] {
                    let d = (a.x - b.x).hypot(a.y - b.y);
                    assert!(d > (a.radius() + b.radius()) * 0.7, "{a:?} {b:?}");
                }
            }
        }
        assert_eq!(arrange(&groups, 88, 34).len(), 8);
        assert!(arrange(&groups, 3, 2).is_empty());
    }

    #[test]
    fn what_is_used_stands_below() {
        let s = seats(&[false, true, false], 88, 34);
        assert!(s[1].1 > s[0].1 && s[1].1 > s[2].1);
        assert_eq!(seats(&[], 88, 34), []);
    }
}
