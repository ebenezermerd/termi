//! A canvas of braille dots. Each character cell holds two dots across and four down.

use std::f64::consts::TAU;

/// How strongly a dot is drawn. The highest level in a cell decides its colour.
pub const FAINT: u8 = 1;
pub const SOFT: u8 = 2;
pub const DOT: u8 = 3;
pub const ACCENT: u8 = 4;

/// Real cells are 9 by 20 pixels, so a dot step is 4.5 across and 5 down.
pub const DX: f64 = 4.5;
pub const DY: f64 = 5.0;

pub struct Grid {
    pub w: usize,
    pub h: usize,
    dots: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub ch: char,
    pub level: u8,
}

/// A repeatable pseudo random number from 0 to 1.
pub fn noise(i: f64, seed: f64) -> f64 {
    let x = (i * 127.1 + seed * 311.7).sin() * 43758.5453;
    x - x.floor()
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Self {
        Grid {
            w: cols * 2,
            h: rows * 4,
            dots: vec![0; cols * rows * 8],
        }
    }

    pub fn fw(&self) -> f64 {
        self.w as f64
    }

    pub fn fh(&self) -> f64 {
        self.h as f64
    }

    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.dots[y * self.w + x]
    }

    pub fn put(&mut self, x: f64, y: f64, level: u8) {
        let (x, y) = (x.round(), y.round());
        if !(x >= 0.0 && y >= 0.0 && x < self.fw() && y < self.fh()) {
            return;
        }
        let k = y as usize * self.w + x as usize;
        self.dots[k] = self.dots[k].max(level);
    }

    pub fn block(&mut self, x: f64, y: f64, w: usize, h: usize, level: u8) {
        for i in 0..w {
            for j in 0..h {
                self.put(x + i as f64, y + j as f64, level);
            }
        }
    }

    pub fn line(&mut self, a: (f64, f64), b: (f64, f64), level: u8, gap: usize) {
        let n = (b.0 - a.0)
            .abs()
            .max((b.1 - a.1).abs())
            .ceil()
            .clamp(1.0, 4000.0) as usize;
        for i in (0..=n).step_by(gap.max(1)) {
            let q = i as f64 / n as f64;
            self.put(a.0 + (b.0 - a.0) * q, a.1 + (b.1 - a.1) * q, level);
        }
    }

    pub fn arc(&mut self, cx: f64, cy: f64, r: f64, level: u8, gap: f64) {
        let n = (TAU * r / gap).round().max(8.0) as usize;
        for i in 0..n {
            let a = i as f64 / n as f64 * TAU;
            self.put(cx + a.cos() * r / DX, cy + a.sin() * r / DY, level);
        }
    }

    /// A circle seen at a slant. `flat` is its height as a share of its width.
    pub fn oval(&mut self, c: (f64, f64), r: f64, flat: f64, turn: f64, level: u8, gap: f64) {
        let n = (TAU * r / gap).round().max(8.0) as usize;
        for i in 0..n {
            let a = turn + i as f64 / n as f64 * TAU;
            self.put(c.0 + a.cos() * r / DX, c.1 + a.sin() * r * flat / DY, level);
        }
    }

    pub fn wipe(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        for y in y0.max(0.0) as usize..self.h {
            for x in x0.max(0.0) as usize..self.w {
                if x as f64 <= x1 && y as f64 <= y1 {
                    self.dots[y * self.w + x] = 0;
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.dots.fill(0);
    }

    /// Moves every dot. Returning `None` drops it.
    pub fn remap(&mut self, f: impl Fn(f64, f64, u8) -> Option<(f64, f64, u8)>) {
        let old = std::mem::replace(&mut self.dots, vec![0; self.w * self.h]);
        for y in 0..self.h {
            for x in 0..self.w {
                let level = old[y * self.w + x];
                if level == 0 {
                    continue;
                }
                if let Some((nx, ny, nl)) = f(x as f64, y as f64, level) {
                    self.put(nx, ny, nl);
                }
            }
        }
    }

    /// Draws text in large dot digits, `k` dots for each point. Returns the width.
    pub fn digits(&mut self, text: &str, x: f64, y: f64, k: usize, level: u8) -> usize {
        let b = if k > 2 { k - 1 } else { k };
        for (c, ch) in text.chars().enumerate() {
            for (j, row) in glyph(ch).iter().enumerate() {
                for i in 0..5 {
                    if row >> (4 - i) & 1 == 1 {
                        let px = x + ((c * 6 + i) * k) as f64;
                        self.block(px, y + (j * k) as f64, b, b, level);
                    }
                }
            }
        }
        digits_width(text, k)
    }

    pub fn rows(&self) -> usize {
        self.h / 4
    }

    pub fn cols(&self) -> usize {
        self.w / 2
    }

    pub fn cell(&self, col: usize, row: usize) -> Cell {
        const BITS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
        let mut top = 0;
        for j in 0..4 {
            for i in 0..2 {
                top = top.max(self.get(col * 2 + i, row * 4 + j));
            }
        }
        let mut bits = 0;
        for (j, pair) in BITS.iter().enumerate() {
            for (i, bit) in pair.iter().enumerate() {
                let level = self.get(col * 2 + i, row * 4 + j);
                // Background dots give way to anything stronger in the same cell.
                if level > 0 && (level > FAINT || top == FAINT) {
                    bits |= bit;
                }
            }
        }
        let ch = if bits == 0 {
            ' '
        } else {
            char::from_u32(0x2800 + bits).unwrap_or(' ')
        };
        Cell { ch, level: top }
    }

    /// The same cell for terminals without braille.
    pub fn plain_cell(&self, col: usize, row: usize) -> Cell {
        let cell = self.cell(col, row);
        let n = (cell.ch as u32).saturating_sub(0x2800).count_ones();
        let ch = match (cell.level, n) {
            (0, _) => ' ',
            (FAINT, _) => '.',
            (ACCENT, _) => '@',
            (_, 0..=1) => '-',
            (_, 2..=3) => '+',
            (_, 4..=5) => '*',
            _ => '#',
        };
        Cell { ch, ..cell }
    }
}

pub fn digits_width(text: &str, k: usize) -> usize {
    (text.chars().count() * 6).saturating_sub(1) * k
}

fn glyph(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '.' => [0, 0, 0, 0, 0, 0, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0, 0x04],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        'd' => [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stronger_dots_hide_background_dots() {
        let mut g = Grid::new(1, 1);
        g.put(0.0, 0.0, FAINT);
        assert_eq!(
            g.cell(0, 0),
            Cell {
                ch: '⠁',
                level: FAINT
            }
        );
        g.put(1.0, 3.0, ACCENT);
        assert_eq!(
            g.cell(0, 0),
            Cell {
                ch: '⢀',
                level: ACCENT
            }
        );
    }

    #[test]
    fn dots_outside_the_canvas_are_ignored() {
        let mut g = Grid::new(2, 2);
        g.put(-1.0, 0.0, DOT);
        g.put(99.0, 99.0, DOT);
        g.put(f64::NAN, 1.0, DOT);
        assert!((0..2).all(|c| (0..2).all(|r| g.cell(c, r).ch == ' ')));
    }
}
