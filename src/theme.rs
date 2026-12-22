//! Colours. One accent, used only for what is happening now, what failed and what needs the user.

use crate::{
    config::{Accent, Background, Config, Dots},
    grid,
};
use ratatui::style::{Color, Style};

#[derive(Clone, Copy)]
pub struct Theme {
    pub ground: Color,
    pub card: Color,
    pub key: Color,
    pub text: Color,
    pub muted: Color,
    pub dim: Color,
    pub grey: Color,
    pub dot: Color,
    pub accent: Color,
    pub ink: Color,
    /// Characters instead of braille.
    pub plain: bool,
}

impl Theme {
    pub fn new(c: &Config) -> Theme {
        let set = |v: &str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
        let full = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
        let dumb = std::env::var("TERM").is_ok_and(|v| v == "dumb");
        Theme::with(c, !set("NO_COLOR") && !dumb, full)
    }

    pub fn with(c: &Config, colour: bool, full: bool) -> Theme {
        let paint = |hex: u32| {
            let (r, g, b) = ((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
            match (colour, full) {
                (false, _) => Color::Reset,
                (true, true) => Color::Rgb(r, g, b),
                (true, false) => Color::Indexed(nearest(r, g, b)),
            }
        };
        let paper = c.background == Background::Paper;
        let accent = match (c.accent, paper) {
            (Accent::Violet, false) => 0xA99DF8,
            (Accent::Violet, true) => 0x5342BE,
            (Accent::Ember, false) => 0xFF5B22,
            (Accent::Ember, true) => 0xB83404,
            (Accent::Amber, false) => 0xFFB800,
            (Accent::Amber, true) => 0x755000,
            (Accent::Rose, false) => 0xFF5C93,
            (Accent::Rose, true) => 0xB01E55,
            (Accent::Ice, false) => 0x8CCBF7,
            (Accent::Ice, true) => 0x175C8A,
            (Accent::Lime, false) => 0xB9E04A,
            (Accent::Lime, true) => 0x486400,
        };
        let [ground, card, key, text, muted, dim, grey, dot, ink] = if paper {
            [
                0xD9DADC, 0xEEEFF0, 0xC6C8CB, 0x141416, 0x505257, 0xC2C4C8, 0x7D8086, 0x17171A,
                0xFFFFFF,
            ]
        } else {
            [
                0x070708, 0x131315, 0x29292D, 0xEFEFEC, 0xA0A0A6, 0x3A3A41, 0x85858C, 0xF4F4F1,
                0x0A0A0B,
            ]
        };
        Theme {
            ground: paint(ground),
            card: paint(card),
            key: paint(key),
            text: paint(text),
            muted: paint(muted),
            dim: paint(dim),
            grey: paint(grey),
            dot: paint(dot),
            accent: paint(accent),
            ink: paint(ink),
            plain: !colour || c.dots == Dots::Plain,
        }
    }

    pub fn level(&self, level: u8) -> Color {
        match level {
            grid::ACCENT => self.accent,
            grid::DOT => self.dot,
            grid::SOFT => self.grey,
            _ => self.dim,
        }
    }

    pub fn on(&self, bg: Color) -> Style {
        Style::new().fg(self.text).bg(bg)
    }
}

/// The closest of the 256 fixed colours, for older terminals.
fn nearest(r: u8, g: u8, b: u8) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let far = |x: [i32; 3]| {
        (x[0] - i32::from(r)).pow(2) + (x[1] - i32::from(g)).pow(2) + (x[2] - i32::from(b)).pow(2)
    };
    let step = |v: u8| {
        (0..6)
            .min_by_key(|&i| (STEPS[i] - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let (x, y, z) = (step(r), step(g), step(b));
    let grey = ((i32::from(r) + i32::from(g) + i32::from(b)) / 3 - 8).clamp(0, 230) / 10;
    let shade = 8 + grey * 10;
    if far([shade; 3]) < far([STEPS[x], STEPS[y], STEPS[z]]) {
        232 + grey as u8
    } else {
        (16 + 36 * x + 6 * y + z) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_terminals_get_a_close_colour() {
        assert_eq!(nearest(0, 0, 0), 16);
        assert_eq!(nearest(255, 255, 255), 231);
        assert_eq!(nearest(0x13, 0x13, 0x15), 233);
    }

    #[test]
    fn without_colour_nothing_depends_on_it() {
        let t = Theme::with(&Config::default(), false, true);
        assert!(t.plain);
        assert_eq!(t.accent, Color::Reset);
    }
}
