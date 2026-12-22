//! The drawings. Each one turns what is known about a process into dots.

use crate::grid::{digits_width, noise, Grid, ACCENT, DOT, DX, DY, FAINT, SOFT};
use crate::plans::Run;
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
    Columns,
    Ripple,
    Ridges,
    Stars,
    Tunnel,
    Queue,
    Screen,
    Blocks,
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
            Form::Columns => "Columns",
            Form::Ripple => "Ripple",
            Form::Ridges => "Ridges",
            Form::Stars => "Stars",
            Form::Tunnel => "Tunnel",
            Form::Queue => "Queue",
            Form::Screen => "Screen",
            Form::Blocks => "Blocks",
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
            Form::Columns => "one for each part",
            Form::Ripple => "a ring for each rebuild",
            Form::Ridges => "its number, over time",
            Form::Stars => "one for each result",
            Form::Tunnel => "moves while it runs",
            Form::Queue => "who is waiting",
            Form::Screen => "what its window shows",
            Form::Blocks => "the time until it runs",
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
    /// Pieces that move side by side, from 0 to 1.
    pub parts: Vec<f64>,
    /// A number it reports, oldest first.
    pub values: Vec<f64>,
    pub value_name: String,
    /// Results in all, those that are bad, and what one is called.
    pub results: Option<(usize, usize, String)>,
    pub waiting: usize,
    /// Seconds since each of its latest bursts of work.
    pub bursts: Vec<f64>,
    /// Seconds until it runs, for what starts by itself.
    pub due: Option<u64>,
    pub past: Vec<Run>,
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
        Form::Columns => columns(g, x, f),
        Form::Ripple => ripple(g, x),
        Form::Ridges => ridges(g, x),
        Form::Stars => stars(g, x),
        Form::Tunnel => tunnel(g, x, f),
        Form::Queue => queue(g, x, f),
        Form::Blocks => blocks(g, x),
        Form::Number => number(g, x),
        Form::Log | Form::Screen => String::new(),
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

/// The size of one block, and what it is called.
fn block_size(left: u64) -> (u64, &'static str) {
    match left {
        0..=21_600 => (900, "15 minutes"),
        21_601..=86_400 => (3600, "an hour"),
        86_401..=2_073_600 => (86_400, "a day"),
        _ => (604_800, "a week"),
    }
}

fn blocks(g: &mut Grid, x: &Facts) -> String {
    const ACROSS: usize = 8;
    const ALL: usize = 24;
    let (w, h) = (g.w, g.h);
    let k = ((w / digits_width(&x.big, 1).max(1)).min(h * 42 / 700)).max(1);
    g.digits(&x.big, 0.0, 0.0, k, DOT);
    let gap = if w > 90 { 2 } else { 1 };
    let bw = ((w + gap) / ACROSS).saturating_sub(gap).max(1);
    let top = 7 * k + h / 10;
    let strip = match h {
        _ if x.past.is_empty() => 0,
        0..=45 => 3,
        46..=70 => 5,
        _ => 8,
    };
    let room = h.saturating_sub(top + strip + strip.min(4)) / 3;
    let bh = room.saturating_sub(gap).min(bw * 85 / 100).max(2);
    let (size, name) = block_size(x.due.unwrap_or(0));
    let left = x.due.unwrap_or(0) as f64 / size as f64;
    let full = (left.ceil() as usize).min(ALL);
    for i in 0..ALL {
        let (px, py) = ((i % ACROSS) * (bw + gap), top + i / ACROSS * (bh + gap));
        let on = i >= ALL - full;
        let next = on && i == ALL - full;
        // The next block to go empties from the top.
        let gone = if next && left <= ALL as f64 {
            ((left.ceil() - left) * bh as f64).floor() as usize
        } else {
            0
        };
        for u in 0..bw {
            for v in 0..bh {
                let level = match (on, next) {
                    (true, true) if v >= gone => ACCENT,
                    (true, false) => DOT,
                    (false, _) if (u + v) % 2 == 0 => FAINT,
                    _ => continue,
                };
                g.put((px + u) as f64, (py + v) as f64, level);
            }
        }
    }
    let wide = if w > 90 { 2 } else { 1 };
    for (i, run) in x.past.iter().rev().enumerate() {
        let px = (w - 2).saturating_sub(i * (w - 2) / 13);
        let (tall, level) = match run {
            Run::Good => (strip, SOFT),
            Run::Failed => (strip, ACCENT),
            Run::Missed => (1, ACCENT),
        };
        g.block(px as f64, (h - tall) as f64, wide, tall, level);
    }
    let first = match x.due {
        Some(_) => format!("One block is {name}."),
        None => "Its timer does not say when it runs next.".into(),
    };
    let last = match (x.past.len(), x.past.iter().all(|r| *r == Run::Good)) {
        (0, _) => "",
        (_, true) => " Below, its last runs.",
        _ => " Below, its last runs. Colour went wrong.",
    };
    first + last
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

fn columns(g: &mut Grid, x: &Facts, f: f64) -> String {
    let s = if g.h > 70 { 3 } else { 2 };
    let (b, gap) = (s - 1, s * 2);
    let mut parts = x.parts.clone();
    if parts.is_empty() {
        return endless(g, x, f);
    }
    let room = ((g.w + gap) / (s + gap)).max(1);
    let crowded = parts.len() > room;
    if crowded {
        parts.sort_by(f64::total_cmp);
        parts.truncate(room);
    }
    let n = parts.len();
    let w = ((g.w.saturating_sub((n - 1) * gap)) / n / s).clamp(1, 12);
    let left = g.w.saturating_sub(n * w * s + (n - 1) * gap) / 2;
    let rows = g.h / s;
    for (c, q) in parts.iter().enumerate() {
        let x0 = left + c * (w * s + gap);
        let lit = (q * rows as f64).round() as usize;
        let cell = |g: &mut Grid, i: usize, j: usize, level| {
            let y = g.fh() - (j * s + b) as f64;
            g.block((x0 + i * s) as f64, y, b, b, level);
        };
        for j in 0..rows {
            for i in 0..w {
                if j < lit {
                    let level = if *q < 1.0 && j + 1 == lit {
                        ACCENT
                    } else if noise((i + j * 9) as f64, c as f64) < 0.12 {
                        SOFT
                    } else {
                        DOT
                    };
                    cell(g, i, j, level);
                } else if j % 2 == 0 {
                    cell(g, i, j, FAINT);
                }
            }
        }
        if x.live && *q < 1.0 {
            for k in 0..w.saturating_sub(1).max(2) {
                let (k, c) = (k as f64, c as f64);
                let u = (f * 0.035 * (1.0 + noise(k, c)) + noise(k, c + 9.0)) % 1.0;
                let top = (rows - 1) as f64;
                let j = (top - u * (top - lit as f64)).max(0.0).round() as usize;
                let i = (noise(k + (f * 0.03).floor(), c + 3.0) * w as f64) as usize;
                cell(g, i, j, ACCENT);
            }
        }
    }
    if crowded {
        format!("One column is one part. These {n} are the furthest behind.")
    } else {
        "One column is one part. Each fills on its own.".into()
    }
}

fn ripple(g: &mut Grid, x: &Facts) -> String {
    const FLAT: f64 = 0.56;
    /// Seconds for a ring to reach the edge.
    const REACH: f64 = 5.0;
    let edge = (g.fw() * 2.25 - 3.0).min(g.fh() * 2.5 / FLAT - 3.0);
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0);
    let step = match edge {
        r if r > 200.0 => 22.0,
        r if r > 110.0 => 19.0,
        _ => 17.0,
    };
    let mut r = step;
    while r < edge {
        // The nearest wave that has already passed here.
        let behind = x
            .bursts
            .iter()
            .map(|age| age * edge / REACH - r)
            .filter(|d| *d >= 0.0)
            .fold(f64::INFINITY, f64::min);
        let level = if behind < step {
            ACCENT
        } else if behind < edge * 0.38 {
            DOT
        } else if behind < edge * 0.72 {
            SOFT
        } else {
            FAINT
        };
        let lift = if behind < step * 3.0 {
            (1.0 - behind / (step * 3.0)) * if edge > 200.0 { 4.0 } else { 2.0 }
        } else {
            0.0
        };
        let gap = match level {
            FAINT => 16.0,
            SOFT => 10.0,
            _ => 6.5,
        };
        g.oval((cx, cy - lift), r, FLAT, r, level, gap);
        r += step;
    }
    let fresh = x.bursts.iter().any(|a| *a < REACH);
    g.block(cx, cy, 2, 1, if fresh { ACCENT } else { DOT });
    "One ring is one time it had work. Still water means it is waiting.".into()
}

fn ridges(g: &mut Grid, x: &Facts) -> String {
    let n = x.values.len();
    if n < 2 {
        return wave(g, x);
    }
    let most = match g.h {
        h if h > 70 => 9,
        h if h > 40 => 6,
        _ => 4,
    };
    let per = n.div_ceil(most).max(10).min(n);
    let rows: Vec<&[f64]> = x.values.rchunks(per).collect();
    let low = x.values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = x.values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = if high > low { high - low } else { 1.0 };
    let depth = rows.len() as f64;
    let tall = g.fh() * if rows.len() == 1 { 0.8 } else { 0.62 };
    let gap = (g.fh() - tall - 2.0) / depth;
    // Ridges in front hide what is behind them.
    let mut hidden = vec![f64::INFINITY; g.w];
    for (k, row) in rows.iter().enumerate() {
        let back = k as f64 / depth;
        let base = g.fh() - 1.0 - k as f64 * gap;
        let level = match back {
            _ if k == 0 => ACCENT,
            b if b < 0.5 => DOT,
            b if b < 0.8 => SOFT,
            _ => FAINT,
        };
        // The newest ridge grows from the left until it is full.
        let wide = (g.w as f64 * row.len() as f64 / per as f64).ceil() as usize;
        let mut last: Option<f64> = None;
        for (px, front) in hidden.iter_mut().enumerate().take(wide) {
            let at = px as f64 / g.w as f64 * per as f64 - 0.5;
            let i = (at.max(0.0) as usize).min(row.len() - 1);
            let next = row[(i + 1).min(row.len() - 1)];
            let v = row[i] + (next - row[i]) * (at - i as f64).clamp(0.0, 1.0);
            let y = base - (v - low) / span * tall;
            if y >= *front - 0.6 {
                last = None;
                continue;
            }
            match last {
                Some(p) => g.line((px as f64 - 1.0, p), (px as f64, y), level, 1),
                None => g.put(px as f64, y, level),
            }
            *front = y;
            last = Some(y);
        }
    }
    let name = &x.value_name;
    if rows.len() == 1 {
        format!("The line is {name}, from its first value to now.")
    } else {
        format!("One ridge is {per} values of {name}, newest in front.")
    }
}

fn stars(g: &mut Grid, x: &Facts) -> String {
    let Some((total, bad, unit)) = x.results.clone() else {
        return wave(g, x);
    };
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0);
    let (rx, ry) = (cx - 1.0, cy - 1.0);
    let k = match g.h {
        h if h > 70 => 4,
        h if h > 50 => 3,
        h if h >= 28 => 2,
        _ => 1,
    };
    let big = g.h > 70;
    let per = round_up(total as f64 / (rx * ry * 0.35).max(1.0));
    let n = (total as f64 / per).ceil() as usize;
    // A single bad result must never be rounded away.
    let marked = ((bad as f64 / per).ceil() as usize).min(n);
    for q in [0.5, 0.75, 1.0] {
        let m = (TAU * rx * q / 2.4).round().max(8.0) as usize;
        for i in 0..m {
            let a = i as f64 / m as f64 * TAU;
            g.put(cx + a.cos() * rx * q, cy + a.sin() * ry * q, FAINT);
        }
    }
    let every = n.checked_div(marked).unwrap_or(0);
    for i in 0..n {
        let z = i as f64;
        let a = z * GOLDEN;
        let r = 0.36 + 0.62 * ((z + 0.5) / n as f64).sqrt() + (noise(z, 3.0) - 0.5) * 0.05;
        let (px, py) = (cx + a.cos() * rx * r, cy + a.sin() * ry * r);
        if every > 0 && i % every == every / 2 && i / every < marked {
            let from = (cx + a.cos() * rx * 0.3, cy + a.sin() * ry * 0.3);
            g.line(from, (px, py), ACCENT, if big { 3 } else { 2 });
            let e = if big { 2 } else { 1 };
            for u in -e..=e {
                g.put(px + f64::from(u), py, ACCENT);
                g.put(px, py + f64::from(u), ACCENT);
            }
        } else {
            g.put(px, py, if noise(z, 5.0) < 0.4 { SOFT } else { DOT });
        }
    }
    let text = bad.to_string();
    let (w, h) = (digits_width(&text, k) as f64, (7 * k) as f64);
    g.wipe(
        cx - w / 2.0 - 2.0,
        cy - h / 2.0 - 2.0,
        cx + w / 2.0 + 2.0,
        cy + h / 2.0 + 1.0,
    );
    let at = ((cx - w / 2.0).round(), (cy - h / 2.0).round());
    g.digits(&text, at.0, at.1, k, DOT);
    let one = if per > 1.0 {
        format!("{per} {unit}s")
    } else {
        format!("one {unit}")
    };
    match bad {
        0 => format!("One star is {one}. All of them are good."),
        _ => format!("One star is {one}. Coloured stars need fixing."),
    }
}

fn tunnel(g: &mut Grid, x: &Facts, f: f64) -> String {
    const FLAT: f64 = 0.62;
    let (cx, cy) = (g.fw() / 2.0, g.fh() / 2.0);
    let far = (g.fw() * 2.25).max(g.fh() * 2.5) * FLAT;
    let on = if x.live { (f * 0.07) % 1.0 } else { 0.3 };
    for k in 0..12 {
        let z = 0.5 * 1.3f64.powf(f64::from(k) - on);
        let r = far / z;
        let level = if z < 1.25 {
            DOT
        } else if z < 3.0 {
            SOFT
        } else {
            FAINT
        };
        let gap = match level {
            DOT => 8.0,
            SOFT => 9.0,
            _ => 11.0,
        };
        let c = (
            cx + (f * 0.018).sin() * z * g.fw() * 0.035,
            cy + (f * 0.014).cos() * z * g.fh() * 0.02,
        );
        if r > 5.0 {
            g.oval(c, r, FLAT, 0.0, level, gap);
        }
    }
    let busy = (0..3).any(|s| x.at(s).is_some_and(|v| v > 0.02));
    if x.live && busy {
        for i in 0..9 {
            let out = i % 2 == 1;
            let u = (f * 0.03 + f64::from(i) / 9.0) % 1.0;
            let z = 0.5 * 8f64.powf(if out { u } else { 1.0 - u });
            let a = noise(f64::from(i), 4.0) * TAU;
            for q in 0..3 {
                let trail = f64::from(q) * if out { -0.07 } else { 0.07 };
                let r = far / (z + trail).max(0.4);
                g.put(cx + a.cos() * r / DX, cy + a.sin() * r * FLAT / DY, ACCENT);
            }
        }
    }
    "It moves while it runs. Colour means it is busy now.".into()
}

fn queue(g: &mut Grid, x: &Facts, f: f64) -> String {
    let wide = (g.fw() * 0.6).floor();
    let s = ((wide * g.fh() / 44.0).sqrt().floor() as usize).max(3);
    let b = s - ((s as f64 * 0.25).round() as usize).max(1);
    let (cols, rows) = (wide as usize / s, ((g.h + 1) / s).max(1));
    let room = (cols * rows).max(1);
    let per = round_up(x.waiting as f64 / room as f64);
    let n = (x.waiting as f64 / per).ceil() as usize;
    let y0 = (g.h.saturating_sub(rows * s) / 2) as f64;
    for i in 0..n {
        // The line folds back and forth, with its head next to the worker.
        let (col, down) = (i / rows, i % rows);
        let down = if col % 2 == 1 { rows - 1 - down } else { down };
        let px = wide - ((col + 1) * s) as f64;
        if px >= 0.0 {
            let level = if i == 0 { ACCENT } else { DOT };
            g.block(px, y0 + (down * s) as f64, b, b, level);
        }
    }
    let (cx, cy) = (g.fw() * 0.8, g.fh() / 2.0);
    let r = (g.fw() * 0.17 * DX).min(g.fh() * 2.2);
    g.arc(cx, cy, r, SOFT, 7.0);
    g.arc(cx, cy, r * 0.72, FAINT, 9.0);
    if x.live {
        for i in 0..9 {
            let a = f * 0.16 - f64::from(i) * 0.13;
            g.put(cx + a.cos() * r / DX, cy + a.sin() * r / DY, ACCENT);
        }
    }
    let half = b as f64 / 2.0;
    g.block(cx - half, cy - half, b, b, DOT);
    if per > 1.0 {
        format!("One square is {per} waiting. The ring is the worker.")
    } else {
        "One square is one waiting. The ring is the worker.".into()
    }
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
    /// It started a moment ago and is not ready yet.
    Starting,
    /// It waits before it tries again. Holds the share of the wait that is left.
    Retries(f64),
    /// It finished, with warnings.
    Warned,
    /// It could not start because something is in its way.
    Blocked,
    /// It has run for days and done nearly nothing.
    Forgotten,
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
            Mood::Starting => "It is running, but not ready yet.",
            Mood::Retries(_) => "The bar is the time until it tries again.",
            Mood::Warned => "It worked. The marks stand for its warnings.",
            Mood::Blocked => "Something else is in its way.",
            Mood::Forgotten => "It gathers cobwebs. It has done nearly nothing for days.",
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
        Mood::Starting => {
            let u = (f * 0.9) % (w + 14.0);
            g.remap(|x, y, _| {
                let d = u - x;
                let level = match d {
                    d if (0.0..2.0).contains(&d) => ACCENT,
                    d if (2.0..9.0).contains(&d) => DOT,
                    d if (9.0..14.0).contains(&d) => SOFT,
                    _ => FAINT,
                };
                Some((x, y, level))
            });
            for y in (0..g.h).step_by(2) {
                g.put(u, y as f64, ACCENT);
            }
        }
        Mood::Retries(left) => {
            let b = if big { 10.0 } else { 5.0 };
            g.remap(|x, y, l| {
                // Every strip slips sideways, like a picture that lost its signal.
                let r = noise((y / b).floor(), (f / 7.0).floor());
                let slip = if r < 0.45 {
                    0.0
                } else {
                    ((r - 0.7) * w * 0.42).round()
                };
                let level = match l {
                    FAINT => FAINT,
                    _ if slip != 0.0 => SOFT,
                    _ => DOT,
                };
                ((y - cy).abs() > 4.0).then_some((x + slip, y, level))
            });
            let n = 9;
            for i in 0..n {
                let on = f64::from(i) < left * f64::from(n);
                let x = cx + f64::from(i * 4 - n * 2);
                g.block(x, cy, 2, 2, if on { ACCENT } else { FAINT });
            }
        }
        Mood::Blocked => {
            let wall = (w * 0.64).round();
            g.remap(|x, y, l| {
                if x < wall && l > FAINT {
                    let nx = wall - 2.0 - (1.0 - x / wall).powf(1.7) * (wall - 2.0);
                    Some((nx, y, DOT))
                } else {
                    (x > wall + 3.0).then_some((x, y, FAINT))
                }
            });
            for y in 0..g.h {
                for i in 0..2 {
                    if (y + i) % 6 != 5 {
                        g.put(wall + i as f64, y as f64, ACCENT);
                    }
                }
            }
        }
        Mood::Forgotten => {
            let size = (w * 0.5).min(h * 0.95);
            g.remap(|x, y, l| {
                let web = x.hypot(y / 0.95) < size + 2.0;
                let stays = !web && noise(x * 3.0 + y * 13.0, 9.0) >= 0.42;
                stays.then_some((x, y, l.min(SOFT)))
            });
            let spokes = [0.04f64, 0.42, 0.8, 1.17, 1.53];
            let at = |a: f64, q: f64| (a.cos() * size * q, a.sin() * size * q * 0.95);
            for a in spokes {
                g.line((0.0, 0.0), at(a, 1.0), SOFT, if big { 1 } else { 2 });
            }
            let rings: &[f64] = if big {
                &[0.28, 0.46, 0.64, 0.82, 1.0]
            } else {
                &[0.42, 0.72, 1.0]
            };
            for q in rings {
                for s in spokes.windows(2) {
                    let mid = at((s[0] + s[1]) / 2.0, q * 0.86);
                    g.line(at(s[0], *q), mid, DOT, 1);
                    g.line(mid, at(s[1], *q), DOT, 1);
                }
            }
            // The spider hangs next to its web.
            let sx = (size * 1.12).round();
            let sy = (h * 0.5 + (f * 0.05).sin() * h * 0.12).round();
            g.line((sx, 0.0), (sx, sy), SOFT, 2);
            g.block(sx - 1.0, sy, 3, 3, DOT);
            for d in [-3.0, 3.0] {
                g.put(sx + d, sy - 1.0, DOT);
                g.put(sx + d * 0.67, sy, DOT);
                g.put(sx + d * 0.67, sy + 2.0, DOT);
                g.put(sx + d, sy + 3.0, DOT);
            }
        }
        Mood::Warns | Mood::Warned => {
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

    const ALL: [Form; 17] = [
        Form::Fill,
        Form::Spiral,
        Form::Ring,
        Form::Capsule,
        Form::Layers,
        Form::Loop,
        Form::Wave,
        Form::Pulse,
        Form::Tape,
        Form::Columns,
        Form::Ripple,
        Form::Ridges,
        Form::Stars,
        Form::Tunnel,
        Form::Queue,
        Form::Blocks,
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
            Some(Mood::Starting),
            Some(Mood::Retries(0.5)),
            Some(Mood::Warned),
            Some(Mood::Blocked),
            Some(Mood::Forgotten),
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
                            parts: vec![1.0, 0.2, 0.6],
                            values: (1..90).map(|i| 1.0 / f64::from(i)).collect(),
                            results: Some((9000, 3, "test".into())),
                            waiting: 34,
                            bursts: vec![1.0, 9.0],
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
    fn one_bad_result_among_thousands_is_still_marked() {
        let accents = |bad| {
            let mut g = Grid::new(27, 9);
            let x = Facts {
                results: Some((90_000, bad, "test".into())),
                ..Facts::default()
            };
            draw(Form::Stars, &mut g, &x, 0.0);
            (0..g.h)
                .flat_map(|y| (0..g.w).map(move |x| (x, y)))
                .filter(|&(x, y)| g.get(x, y) == ACCENT)
                .count()
        };
        assert_eq!(accents(0), 0);
        assert!(accents(1) > 0);
        assert!(accents(9000) > accents(1));
    }

    #[test]
    fn new_drawings_fall_back_when_there_is_nothing_to_draw() {
        for form in [Form::Columns, Form::Ridges, Form::Stars] {
            let mut g = Grid::new(27, 9);
            draw(form, &mut g, &Facts::default(), 0.0);
            assert!(lit(&g) > 4, "{form:?}");
        }
    }

    #[test]
    fn a_current_step_is_not_counted_as_done() {
        assert_eq!(Progress::Steps { now: 3, total: 5 }.share(), 0.4);
        assert_eq!(Progress::Steps { now: 0, total: 0 }.share(), 0.0);
    }
}
