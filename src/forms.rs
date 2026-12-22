//! The drawings. Each one turns what is known about a process into dots.

use crate::grid::{digits_width, noise, Grid, ACCENT, DOT, DX, DY, FAINT, SOFT};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

const GOLDEN: f64 = 2.39996;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    Fill,
    Spiral,
    Ring,
    Capsule,
    Layers,
    Loop,
    Wave,
    Pulse,
    Tape,
    Number,
    Log,
}

impl Form {
    pub fn name(self) -> &'static str {
        match self {
            Form::Fill => "Fill",
            Form::Spiral => "Spiral",
            Form::Ring => "Ring",
            Form::Capsule => "Capsule",
            Form::Layers => "Layers",
            Form::Loop => "Loop",
            Form::Wave => "Wave",
            Form::Pulse => "Pulse",
            Form::Tape => "Tape",
            Form::Number => "Number",
            Form::Log => "Log",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Form::Fill => "each unit lands",
            Form::Spiral => "grows from the centre",
            Form::Ring => "a turn is all of it",
            Form::Capsule => "fills as it arrives",
            Form::Layers => "one for each step",
            Form::Loop => "no end in sight",
            Form::Wave => "how busy, over time",
            Form::Pulse => "a spike when it works",
            Form::Tape => "a face, and how busy",
            Form::Number => "readable from afar",
            Form::Log => "the latest output",
        }
    }
}

/// How far a job has got, when it says so.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    Count { done: f64, total: f64, unit: String },
    Percent(f64),
    Bytes { done: f64, total: f64 },
    Steps { now: usize, total: usize },
}

impl Progress {
    pub fn share(&self) -> f64 {
        let q = match self {
            Progress::Count { done, total, .. } | Progress::Bytes { done, total } => done / total,
            Progress::Percent(p) => p / 100.0,
            // The current step is still under way.
            Progress::Steps { now, total } => now.saturating_sub(1) as f64 / *total as f64,
        };
        if q.is_finite() {
            q.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// What a drawing is allowed to know.
#[derive(Clone, Default)]
pub struct Facts {
    pub seed: f64,
    pub progress: Option<Progress>,
    /// Activity for each second from 0 to 1, newest last.
    pub history: Vec<f32>,
    /// What one bar of history measures, for example "CPU use".
    pub measure: &'static str,
    pub lines: usize,
    pub big: String,
    pub big_note: String,
    pub left: Option<String>,
    pub live: bool,
    pub failed: bool,
    pub finished: bool,
}

impl Facts {
    /// Activity `back` seconds ago.
    fn at(&self, back: usize) -> Option<f64> {
        let n = self.history.len();
        (back < n).then(|| f64::from(self.history[n - 1 - back]).clamp(0.0, 1.0))
    }

    fn done_level(&self, i: f64) -> u8 {
        if noise(i, self.seed) < 0.28 {
            SOFT
        } else {
            DOT
        }
    }
}

/// Draws `form` and returns one sentence that says how to read it.
pub fn draw(form: Form, g: &mut Grid, x: &Facts, f: f64) -> String {
    if g.w < 4 || g.h < 4 {
        return String::new();
    }
    match form {
        Form::Fill => fill(g, x, f),
        Form::Spiral => spiral(g, x),
        Form::Ring => ring(g, x, f),
        Form::Capsule => capsule(g, x, f),
        Form::Layers => layers(g, x, f),
        Form::Loop => endless(g, x, f),
        Form::Wave => wave(g, x),
        Form::Pulse => pulse(g, x, f),
        Form::Tape => tape(g, x, f),
        Form::Number => number(g, x),
        Form::Log => String::new(),
    }
}

/// A shipping container, for one that has nothing else to show.
pub fn draw_crate(g: &mut Grid) {
    let (w, h) = (g.fw(), g.fh());
    let (l, r) = ((w * 0.12).round(), (w * 0.88).round());
    let (t, b) = ((h * 0.22).round(), (h * 0.84).round());
    let edge = if g.h > 70 { 2 } else { 1 };
    for i in 0..edge {
        let i = f64::from(i);
        g.line((l, t + i), (r, t + i), DOT, 1);
        g.line((l, b - i), (r, b - i), DOT, 1);
        g.line((l + i, t), (l + i, b), DOT, 1);
        g.line((r - i, t), (r - i, b), DOT, 1);
    }
    let ribs = ((r - l) / 4.0).floor().max(1.0);
    for k in 1..ribs as usize {
        let x = l + (r - l) * k as f64 / ribs;
        g.line((x, t + 3.0), (x, b - 3.0), SOFT, 1);
    }
}

fn round_up(x: f64) -> f64 {
    let mut base = 1.0;
    loop {
        for m in [1.0, 2.0, 5.0] {
            if base * m >= x {
                return base * m;
            }
        }
        base *= 10.0;
        if !base.is_finite() {
            return 1.0;
        }
    }
}

/// Total units, units done, and the words for one dot standing for `per` units.
fn counted(x: &Facts, room: f64) -> (usize, usize, String) {
    let room = room.max(1.0);
    match &x.progress {
        Some(Progress::Count { done, total, unit }) if *total >= 10.0 => {
            let per = round_up(total / room);
            let n = (total / per).ceil();
            let unit = if unit.is_empty() { "item" } else { unit };
            let words = if per > 1.0 {
                format!("{per} {unit}")
            } else {
                format!("one of {total} {unit}")
            };
            (n as usize, (done / per).floor().min(n) as usize, words)
        }
        Some(p) => {
            let n = if room >= 400.0 {
                400.0
            } else if room >= 200.0 {
                200.0
            } else {
                room.min(100.0).floor()
            };
            let words = format!("{:.2}", 100.0 / n);
            let words = words.trim_end_matches('0').trim_end_matches('.');
            (
                n as usize,
                (p.share() * n).floor() as usize,
                format!("{words}% of it"),
            )
        }
        None => (0, 0, String::new()),
    }
}

fn fill(g: &mut Grid, x: &Facts, f: f64) -> String {
    let room = |g: &Grid, s: usize| ((g.w / s) * (g.h / s)) as f64 * 0.82;
    let (n, done, words) = counted(x, room(g, 2));
    if n == 0 {
        return endless(g, x, f);
    }
    let mut s = 2;
    while s < 7 && room(g, s + 1) >= n as f64 {
        s += 1;
    }
    let b = if s > 2 { s - 1 } else { 1 };
    let cols = g.w / s;
    let cell = |g: &mut Grid, c: usize, y: f64, level| {
        g.block((c * s) as f64, y - (b as f64 - 1.0), b, b, level);
    };
    for i in 0..n {
        let level = if i < done {
            x.done_level(i as f64)
        } else if x.failed && i == done {
            ACCENT
        } else {
            FAINT
        };
        let y = g.fh() - 1.0 - ((i / cols) * s) as f64;
        cell(g, i % cols, y, level);
    }
    if x.live && done < n {
        let top = (g.fh() - 1.0 - ((done / cols) * s) as f64).max(4.0);
        for k in 0..7 {
            let k = k as f64;
            let fall = f * 1.7 + noise(k, 3.0) * top * 3.0;
            let c = noise(k + (fall / top).floor() * 7.0, 5.0) * cols as f64;
            cell(g, c as usize, fall % top, ACCENT);
        }
        return format!("One dot is {words}. Falling dots are arriving now.");
    }
    format!("One dot is {words}.")
}

fn spiral(g: &mut Grid, x: &Facts) -> String {
    let r = (g.fw() * DX).min(g.fh() * DY) / 2.0 - 3.0;
    let big = r > 150.0;
    let (n, done, words) = counted(x, (r / if big { 6.2 } else { 5.0 }).powi(2));
    if n == 0 {
        return endless(g, x, 0.0);
    }
    let c = r / (n as f64).sqrt();
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0);
    for i in 0..n {
        let a = i as f64 * GOLDEN;
        let q = c * (i as f64 + 0.5).sqrt();
        let (px, py) = (cx + a.cos() * q / DX, cy + a.sin() * q / DY);
        let head = i as f64 >= done as f64 * 0.86 && i < done;
        let level = if i < done {
            if x.live && head {
                ACCENT
            } else {
                x.done_level(i as f64)
            }
        } else if x.failed && i == done {
            ACCENT
        } else {
            FAINT
        };
        let size = if big && i < done { 2 } else { 1 };
        g.block(px, py, size, size, level);
    }
    format!("One dot is {words}, from the centre out.")
}

fn ring(g: &mut Grid, x: &Facts, f: f64) -> String {
    let r = (g.fw() * DX).min(g.fh() * DY) / 2.0 - 3.0;
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0);
    let big = r > 150.0;
    let spot = |g: &mut Grid, a: f64, q: f64, level| {
        g.put(cx + a.cos() * q / DX, cy + a.sin() * q / DY, level);
    };
    if let Some(p) = &x.progress {
        let q = p.share();
        let n = ((r * TAU / 9.0).floor() as usize).max(8);
        for k in 0..4 {
            let rr = r - k as f64 * if big { 14.0 } else { 9.0 };
            for i in (0..n).step_by(1 + k % 2) {
                let z = i as f64 / n as f64;
                let level = if z >= q {
                    FAINT
                } else if z >= q - 0.025 && (x.live || x.failed) {
                    ACCENT
                } else if k > 1 {
                    SOFT
                } else {
                    DOT
                };
                spot(g, z * TAU - PI / 2.0, rr, level);
            }
        }
        if x.live {
            for k in 0..6 {
                let level = if k == 0 { ACCENT } else { SOFT };
                spot(g, f * 0.09 - k as f64 * 0.22, r * 0.36, level);
            }
        }
        return "The lit part is what is done.".into();
    }
    let n = if big { 90 } else { 48 };
    for i in 0..n {
        let a = i as f64 / n as f64 * TAU - PI / 2.0;
        match x.at(n - 1 - i) {
            Some(v) => {
                let level = if i == n - 1 && x.live {
                    ACCENT
                } else if v < 0.3 {
                    SOFT
                } else {
                    DOT
                };
                let mut q = r * 0.5;
                while q <= r * 0.5 + r * 0.5 * v.max(0.06) {
                    spot(g, a, q, level);
                    q += 5.5;
                }
            }
            None => spot(g, a, r * 0.5, FAINT),
        }
    }
    g.arc(cx, cy, r * 0.36, FAINT, 9.0);
    if x.live {
        for k in 0..5 {
            let level = if k == 0 { ACCENT } else { SOFT };
            spot(g, f * 0.07 - k as f64 * 0.16, r * 0.36, level);
        }
    }
    format!(
        "One ray is one second of {}. Colour marks the newest.",
        x.measure
    )
}

fn capsule(g: &mut Grid, x: &Facts, f: f64) -> String {
    let Some(p) = &x.progress else {
        return endless(g, x, f);
    };
    let q = p.share();
    let big = g.h > 70;
    let mut top = 0.0;
    if let Some(s) = x.left.as_deref().filter(|_| g.h >= 24) {
        let k = (g.fh() * 0.26 / 7.0)
            .min(g.fw() * 0.5 / digits_width(s, 1).max(1) as f64)
            .floor()
            .max(1.0) as usize;
        g.digits(s, 0.0, 0.0, k, DOT);
        top = (7 * k + if big { 6 } else { 2 }) as f64;
    }
    let h = g.fh() - top;
    let (cx, cy) = (g.fw() / 2.0, top + h / 2.0);
    let len = (g.fw() * 2.15).min(h * 3.95);
    let r = len * 0.36;
    let (sa, ca) = 0.4f64.sin_cos();
    for y in top as usize..g.h {
        for xx in 0..g.w {
            let (px, py) = ((xx as f64 - cx) * DX, (y as f64 - cy) * DY);
            let (u, v) = (px * ca - py * sa, px * sa + py * ca);
            let c = u.clamp(-(len - r), len - r);
            let d = (u - c).hypot(v);
            if d > r {
                continue;
            }
            let z = (u + len) / (2.0 * len);
            let rim = d > r - if big { 6.0 } else { 5.2 };
            let level = if z < q {
                if (xx + y) % 2 != 0 && !rim {
                    continue;
                }
                if z > q - 0.05 && !x.finished {
                    ACCENT
                } else if v > r * 0.42 || noise((xx * 7 + y) as f64, 3.0) < 0.08 {
                    SOFT
                } else {
                    DOT
                }
            } else if rim {
                SOFT
            } else if xx % 3 == 0 && y % 3 == 0 {
                FAINT
            } else {
                continue;
            };
            g.put(xx as f64, y as f64, level);
        }
    }
    if x.live {
        for i in 0..6 {
            let i = i as f64;
            let z = 1.0 - ((f * 0.022 + i / 6.0) % 1.0) * (1.0 - q);
            let (u, v) = (
                (z * 2.0 - 1.0) * len * 0.96,
                (noise(i, 5.0) - 0.5) * r * 0.9,
            );
            g.put(
                cx + (u * ca + v * sa) / DX,
                cy + (-u * sa + v * ca) / DY,
                ACCENT,
            );
        }
    }
    if top > 0.0 {
        "The number is the time left. The capsule fills as it arrives.".into()
    } else {
        "The capsule fills as it arrives.".into()
    }
}

fn layers(g: &mut Grid, x: &Facts, f: f64) -> String {
    let (now, n) = match x.progress {
        Some(Progress::Steps { now, total }) if total > 0 => (now, total.min(12)),
        _ => return fill(g, x, f),
    };
    let big = g.h > 70;
    let cx = g.fw() / 2.0;
    let (sa, ca) = (if x.live { f * 0.018 } else { 0.0 } + 0.5).sin_cos();
    let w = (g.fw() * DX * 0.47).min(g.fh() * DY * if big { 0.5 } else { 0.6 });
    let sq = if big { 0.34 } else { 0.24 };
    let gap = (g.fh() * DY - w * sq * 2.0) / (n as f64 - 1.0 + if big { 0.6 } else { 0.1 });
    for i in 0..n {
        let cy = g.fh() * DY - w * sq - if big { gap * 0.45 } else { 2.0 } - gap * i as f64;
        let here = i + 1 == now && !x.finished;
        let level = if here {
            ACCENT
        } else if i < now || x.finished {
            DOT
        } else {
            FAINT
        };
        let at = |a: f64, b: f64, dy: f64| {
            let (px, pz) = (a * ca - b * sa, a * sa + b * ca);
            (cx + px * w / DX, (cy + pz * w * sq + dy) / DY)
        };
        let corners = [(-0.7, -0.7), (0.7, -0.7), (0.7, 0.7), (-0.7, 0.7)];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let step = if level == FAINT { 2 } else { 1 };
            g.line(at(a.0, a.1, 0.0), at(b.0, b.1, 0.0), level, step);
            if big {
                let th = gap * 0.28;
                g.line(at(a.0, a.1, th), at(b.0, b.1, th), level, 2);
                g.line(at(a.0, a.1, 0.0), at(a.0, a.1, th), level, 1);
            }
        }
        if level > FAINT {
            let (px, py) = at(0.0, 0.0, 0.0);
            g.put(px, py, level);
            if big && here && x.live {
                let z = ((f * 0.03) % 1.0) * 1.4 - 0.7;
                g.line(at(-0.7, z, 0.0), at(0.7, z, 0.0), ACCENT, 1);
            }
        }
    }
    "One layer is one step, built from the bottom up.".into()
}

fn endless(g: &mut Grid, x: &Facts, f: f64) -> String {
    let a = (g.fw() * 2.25 - 8.0).min(g.fh() * 5.7).max(6.0);
    let n = x.lines.min((a * a / 70.0).round() as usize);
    let big = g.h > 70;
    // A faint path keeps the shape readable before anything is printed.
    for i in 0..60 {
        let t = i as f64 / 60.0 * TAU;
        let s = 1.0 + t.sin().powi(2);
        let (px, py) = (a * t.cos() / s, a * 0.92 * t.sin() * t.cos() / s);
        g.put(g.fw() / 2.0 + px / DX, g.fh() / 2.0 + py / DY, FAINT);
    }
    for i in 0..n {
        let k = i as f64;
        let t = k * GOLDEN + f * 0.05 * (0.75 + 0.25 * noise(k, 4.0));
        let s = 1.0 + t.sin().powi(2);
        let j = (noise(k, 7.0) + noise(k, 8.0) - 1.0) * a * 0.2;
        let px = g.fw() / 2.0 + (a * t.cos() / s + j * t.sin() * 0.8) / DX;
        let py = g.fh() / 2.0 + (a * 0.92 * t.sin() * t.cos() / s + j) / DY;
        let level = if x.live && k > n as f64 * 0.91 {
            ACCENT
        } else {
            x.done_level(k)
        };
        let size = if big { 2 } else { 1 };
        g.block(px, py, size, size, level);
    }
    "One dot is one line it printed. There is no total to show.".into()
}

fn wave(g: &mut Grid, x: &Facts) -> String {
    let m = g.fh() / 2.0;
    let n = g.w / 2;
    let step = if g.h > 60 { 2 } else { 1 };
    for i in 0..n {
        let px = (i * 2) as f64;
        let Some(v) = x.at(n - 1 - i) else {
            g.put(px, m, FAINT);
            continue;
        };
        let level = if i + 2 >= n && x.live {
            ACCENT
        } else if v < 0.28 {
            SOFT
        } else {
            DOT
        };
        for y in (0..=(v * m * 0.95) as usize).step_by(step) {
            g.put(px, m - y as f64, level);
            g.put(px, m + y as f64, level);
        }
    }
    format!(
        "One bar is one second of {}. The coloured end is now.",
        x.measure
    )
}

fn pulse(g: &mut Grid, x: &Facts, f: f64) -> String {
    const SLOT: usize = 11;
    let m = g.fh() * 0.62;
    let head = if x.live {
        (f * 1.2) % g.fw()
    } else {
        g.fw() - 1.0
    };
    let mut py = m;
    for px in 0..g.w {
        let back = (g.w - 1 - px) / SLOT;
        let u = SLOT - 1 - (g.w - 1 - px) % SLOT;
        let sample = x.at(back);
        let v = sample.unwrap_or(0.0);
        let e = if v < 0.02 {
            0.0
        } else {
            match u {
                3 => -0.12,
                5 => -1.0,
                6 => 0.42,
                7 => -0.1,
                _ => 0.0,
            }
        };
        let y = m + e * g.fh() * 0.55 * (0.3 + v * 0.7);
        let gap = (px as f64 - head + g.fw()) % g.fw();
        let level = if sample.is_none() {
            FAINT
        } else if x.live && gap > g.fw() - 7.0 {
            ACCENT
        } else if gap > g.fw() * 0.55 {
            DOT
        } else {
            SOFT
        };
        g.line((px as f64 - 1.0, py), (px as f64, y), level, 1);
        py = y;
    }
    format!("One spike is one second with {}.", x.measure)
}

fn tape(g: &mut Grid, x: &Facts, f: f64) -> String {
    let r = (g.fh() * DY * 0.27).min(g.fw() * 0.9);
    let (cx, cy) = (g.fw() / 2.0, r / DY + 1.0);
    g.arc(cx, cy, r, DOT, 7.0);
    let look = (f * 0.03).sin() * r * 0.22 / DX;
    let open = x.live && f as i64 % 46 >= 3;
    let w = (r * 0.11 / DX).round().max(1.0) as i32;
    let h = if open {
        (r * 0.1 / DY).round().max(1.0) as i32
    } else {
        0
    };
    for side in [-1.0, 1.0] {
        for ex in -w..=w {
            for ey in -h..=h {
                let level = if x.live { ACCENT } else { SOFT };
                g.put(
                    cx + side * r * 0.36 / DX + look + f64::from(ex),
                    cy + f64::from(ey),
                    level,
                );
            }
        }
    }
    let (m, tall) = (g.fh() * 0.8, g.fh() * 0.19);
    let n = g.w / 2;
    for i in 0..n {
        let v = x.at(n - 1 - i);
        let q = v.unwrap_or(0.0);
        let level = match v {
            None => FAINT,
            Some(_) if i + 3 > n && x.live => ACCENT,
            Some(v) if v < 0.1 => SOFT,
            Some(_) => DOT,
        };
        for y in 0..=(q * tall) as usize {
            g.put((i * 2) as f64, m - y as f64, level);
            g.put((i * 2) as f64, m + y as f64, level);
        }
    }
    format!("One bar is one second of {}. Taller means more.", x.measure)
}

fn number(g: &mut Grid, x: &Facts) -> String {
    let s = &x.big;
    let k = ((g.fw() + 1.0) / digits_width(s, 1).max(1) as f64)
        .min(g.fh() / 9.0)
        .floor()
        .max(1.0) as usize;
    let lift = if x.progress.is_some() { k as f64 } else { 0.0 };
    let y0 = ((g.fh() - (7 * k) as f64) / 2.0 - lift).max(0.0).floor();
    g.digits(s, 0.0, y0, k, DOT);
    if let Some(p) = &x.progress {
        let n = g.w / 2;
        let q = p.share() * n as f64;
        for i in 0..n {
            let z = i as f64;
            let level = if z >= q {
                FAINT
            } else if z >= q - 2.0 && (x.live || x.failed) {
                ACCENT
            } else {
                DOT
            };
            g.put((i * 2) as f64, g.fh() - 2.0, level);
            g.put((i * 2) as f64, g.fh() - 4.0, level);
        }
    }
    x.big_note.clone()
}

/// Something that happened to a process, drawn over whatever form it uses.
#[derive(Clone, PartialEq, Debug)]
pub enum Mood {
    /// It asked a question and will not go on alone.
    Asks,
    /// It has printed nothing for a while.
    Quiet(String),
    /// It stopped with an error.
    Failed,
    /// It stops and starts again and again.
    Restarts,
    /// It runs, but reports that something is wrong.
    Warns,
    /// It finished. Holds the time it took and how many frames ago that was.
    Done(String, f64),
}

impl Mood {
    /// How to read the drawing once the mood is on it.
    pub fn note(&self) -> &'static str {
        match self {
            Mood::Asks => "It stands still until you answer.",
            Mood::Quiet(_) => "The number is how long it has been silent.",
            Mood::Failed => "It broke off here. Its last lines are under Log.",
            Mood::Restarts => "It keeps falling apart and starting again.",
            Mood::Warns => "It runs, but its own health check fails.",
            Mood::Done(..) => "Finished. The number is how long it took.",
        }
    }
}

pub fn apply(mood: &Mood, g: &mut Grid, f: f64) {
    let (w, h) = (g.fw(), g.fh());
    let (cx, cy) = (w / 2.0, h / 2.0);
    let big = g.h > 70;
    if g.w < 24 || g.h < 12 {
        return;
    }
    let k = if big {
        6
    } else if g.h > 40 {
        4
    } else if g.h >= 28 {
        3
    } else {
        1
    };
    let kf = k as f64;
    match mood {
        Mood::Asks => {
            let gap = (kf * 4.6).min(cx - 4.0);
            g.remap(|x, y, l| {
                let side = if x < cx { -1.0 } else { 1.0 };
                let nx = cx + side * (gap + (x - cx).abs() * (1.0 - gap / cx));
                (l > FAINT).then_some((nx, y, DOT))
            });
            g.wipe(cx - gap + 1.0, 0.0, cx + gap - 1.0, h);
            let bob = ((f * 0.12).sin() * 1.2).round();
            g.digits(
                "?",
                (cx - 2.5 * kf).round(),
                (cy - 3.5 * kf).round() + bob,
                k,
                ACCENT,
            );
        }
        Mood::Quiet(time) => {
            g.remap(|x, y, l| {
                if l == FAINT {
                    return (noise(x, y) >= 0.5).then_some((x, y, FAINT));
                }
                let r = noise(x * 3.0 + y * 11.0, 6.0);
                let fallen = h - 1.0 - (h - 1.0 - y) * (0.06 + r * 0.2);
                Some(if r < 0.2 {
                    (x, y, SOFT)
                } else {
                    (x + (noise(x, y + 3.0) - 0.5) * 3.0, fallen, SOFT)
                })
            });
            let k = (k - 1).max(1);
            let half = digits_width(time, k) as f64 / 2.0;
            let y0 = (h * 0.16).round();
            g.wipe(
                cx - half - 3.0,
                0.0,
                cx + half + 3.0,
                y0 + (7 * k) as f64 + 2.0,
            );
            g.digits(time, (cx - half).round(), y0, k, ACCENT);
        }
        Mood::Failed => {
            let (bx, by) = (w * 0.74, h * 0.2);
            let r = (w * 2.1).min(h * 2.9);
            g.remap(|x, y, l| {
                let (px, py) = ((x - bx) * DX, (y - by) * DY);
                let d = px.hypot(py) + ((y - by).atan2(x - bx) * 9.0).sin() * 5.0;
                let level = if l == FAINT {
                    FAINT
                } else if d < r + 9.0 {
                    ACCENT
                } else {
                    SOFT
                };
                (d >= r).then_some((x, y, level))
            });
            for i in 0..if big { 26 } else { 13 } {
                let q = (f * 0.008 + noise(f64::from(i), 2.0)) % 1.0;
                let a = noise(f64::from(i), 3.0) * TAU;
                let d = r * (0.2 + q * 0.65);
                let level = if i % 3 == 0 { ACCENT } else { SOFT };
                g.put(bx + a.cos() * d / DX, by + a.sin() * d / DY, level);
            }
        }
        Mood::Restarts => {
            let u = (f % 44.0) / 44.0;
            let burst = ((u - 0.55) / 0.45).max(0.0);
            g.remap(|x, y, l| {
                if burst == 0.0 {
                    let edge = u / 0.5;
                    let level = if x / w > edge - 0.05 { ACCENT } else { DOT };
                    return match l {
                        FAINT => Some((x, y, FAINT)),
                        _ => (x / w < edge).then_some((x, y, level)),
                    };
                }
                let a = (y - cy).atan2(x - cx) + (noise(x, y) - 0.5) * 0.9;
                let d = burst * (10.0 + noise(x * 5.0 + y, 1.0) * w * 0.42);
                let level = if burst < 0.65 { ACCENT } else { SOFT };
                let stays = l > FAINT && noise(x + y * 7.0, 4.0) >= burst * 0.55;
                stays.then_some((x + a.cos() * d, y + a.sin() * d, level))
            });
        }
        Mood::Warns => {
            g.remap(|x, y, _| Some((x, y, DOT)));
            let r = if big { 9.0 } else { 5.0 };
            let q = if big { 2 } else { 1 };
            for (a, b) in [(0.24, 0.34), (0.7, 0.68), (0.62, 0.24)] {
                let (x, y) = ((w * a).round(), (h * b).round());
                g.wipe(x - r, y - r + 1.0, x + r, y + r - 1.0);
                let qf = q as f64;
                g.digits("!", x - 2.0 * qf, y - 3.0 * qf, q, ACCENT);
            }
        }
        Mood::Done(time, age) if *age < 16.0 => {
            let u = age / 16.0;
            g.remap(|x, y, _| {
                let a = ((y - cy) * DY).atan2((x - cx) * DX) + (noise(x, y) - 0.5) * 0.5;
                let d = u * (20.0 + noise(x * 7.0 + y, 2.0) * w * 0.7);
                let level = if noise(x, y + 1.0) < 0.5 { ACCENT } else { DOT };
                (noise(x + y * 3.0, 5.0) >= u * 0.6).then_some((
                    x + a.cos() * d,
                    y + a.sin() * d * 0.9,
                    level,
                ))
            });
            let _ = time;
        }
        Mood::Done(time, _) => {
            g.clear();
            let k = (w * 0.8 / digits_width(time, 1).max(1) as f64)
                .min(h * 0.5 / 7.0)
                .floor()
                .max(1.0) as usize;
            let half = digits_width(time, k) as f64 / 2.0;
            let y0 = (h * 0.12).round();
            g.digits(time, (cx - half).round(), y0, k, DOT);
            let y1 = y0 + (7 * k) as f64 + if big { 14.0 } else { 4.0 };
            let z = (h - y1 - 3.0).min(if big { 26.0 } else { 10.0 });
            for q in 0..if big { 5 } else { 2 } {
                let q = f64::from(q);
                let mid = (cx - z * 0.3, y1 + z * 0.9 + q);
                g.line((cx - z * 0.95, y1 + z * 0.45 + q), mid, ACCENT, 1);
                g.line(mid, (cx + z * 1.05, y1 + q), ACCENT, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Form; 10] = [
        Form::Fill,
        Form::Spiral,
        Form::Ring,
        Form::Capsule,
        Form::Layers,
        Form::Loop,
        Form::Wave,
        Form::Pulse,
        Form::Tape,
        Form::Number,
    ];

    fn progress_cases() -> Vec<Option<Progress>> {
        let count = |done, total| {
            Some(Progress::Count {
                done,
                total,
                unit: "files".into(),
            })
        };
        vec![
            None,
            count(0.0, 1.0),
            count(412.0, 676.0),
            count(9e9, 9e12),
            Some(Progress::Percent(37.0)),
            Some(Progress::Bytes {
                done: 1e9,
                total: 4e9,
            }),
            Some(Progress::Steps { now: 3, total: 5 }),
            Some(Progress::Steps { now: 0, total: 0 }),
        ]
    }

    fn lit(g: &Grid) -> usize {
        (0..g.rows())
            .flat_map(|r| (0..g.cols()).map(move |c| (c, r)))
            .filter(|&(c, r)| g.cell(c, r).ch != ' ')
            .count()
    }

    #[test]
    fn every_drawing_works_at_every_size() {
        let moods = [
            None,
            Some(Mood::Asks),
            Some(Mood::Quiet("6m".into())),
            Some(Mood::Failed),
            Some(Mood::Restarts),
            Some(Mood::Warns),
            Some(Mood::Done("1:48".into(), 5.0)),
            Some(Mood::Done("1:48".into(), 99.0)),
        ];
        for (cols, rows) in [(1, 1), (12, 3), (27, 9), (76, 29), (200, 60)] {
            for progress in progress_cases() {
                for form in ALL {
                    for mood in &moods {
                        let x = Facts {
                            progress: progress.clone(),
                            history: vec![0.4; 90],
                            lines: 420,
                            big: "37%".into(),
                            left: Some("2:03".into()),
                            live: true,
                            measure: "CPU use",
                            ..Facts::default()
                        };
                        let mut g = Grid::new(cols, rows);
                        draw(form, &mut g, &x, 62.0);
                        if let Some(m) = mood {
                            apply(m, &mut g, 62.0);
                        }
                        if cols >= 27 {
                            assert!(lit(&g) > 4, "{form:?} {progress:?} {mood:?} is empty");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_job_without_a_total_never_shows_one() {
        let x = Facts {
            lines: 30,
            live: true,
            ..Facts::default()
        };
        for form in [Form::Fill, Form::Spiral, Form::Capsule, Form::Layers] {
            let note = draw(form, &mut Grid::new(27, 9), &x, 0.0);
            assert!(note.contains("no total"), "{form:?}: {note}");
        }
    }

    #[test]
    fn a_current_step_is_not_counted_as_done() {
        assert_eq!(Progress::Steps { now: 3, total: 5 }.share(), 0.4);
        assert_eq!(Progress::Steps { now: 0, total: 0 }.share(), 0.0);
    }
}
