//! The user's own board: up to four programs that are always in the same place.

use super::*;
use crate::config::{Layout, Tile};

impl App {
    pub(super) fn show_board(&mut self) {
        self.home();
        self.board = true;
        let first = self.config.board.tiles.first().cloned();
        self.selected = first.and_then(|t| Some(self.on_tile(&t)?.key.clone()));
    }

    fn on_tile(&self, t: &Tile) -> Option<&Item> {
        // The list has what matters most first, such as a run that is going on now.
        self.items.iter().find(|i| fits(t, i))
    }

    /// Puts the open program on the board, or takes it off.
    pub(super) fn pin(&mut self) {
        let Some(i) = self.current().cloned() else {
            return;
        };
        let mut tiles = self.config.board.tiles.clone();
        let text = if tiles.iter().any(|t| fits(t, &i)) {
            tiles.retain(|t| !fits(t, &i));
            format!("{} is no longer on your board.", i.name)
        } else if tiles.len() >= Layout::MOST {
            return self.say("Your board is full. Press p on one of its programs to take it off.");
        } else {
            tiles.push(Tile {
                program: i.name.clone(),
                project: i.project.clone(),
                view: None,
            });
            format!("{} is on your board. Press b to see it.", i.name)
        };
        self.say(text);
        self.change(|c| {
            let layout = &mut c.board.layout;
            // Room for all of them, and no holes.
            if tiles.len() > layout.count() || tiles.len() < 2 {
                *layout = Layout::for_count(tiles.len());
            }
            c.board.tiles = tiles.clone();
        });
    }

    pub(super) fn pinned(&self, i: &Item) -> bool {
        self.config.board.tiles.iter().any(|t| fits(t, i))
    }

    pub(super) fn board_key(&mut self, code: KeyCode) {
        let tiles = self.config.board.tiles.iter();
        let places = tiles.take(self.config.board.layout.count());
        let keys: Vec<Option<String>> =
            places.map(|t| Some(self.on_tile(t)?.key.clone())).collect();
        let at = keys.iter().position(|k| k.is_some() && *k == self.selected);
        let four = self.config.board.layout == Layout::Four;
        let step = match code {
            KeyCode::Up if four => -2,
            KeyCode::Down if four => 2,
            KeyCode::Left | KeyCode::Up | KeyCode::BackTab => -1,
            KeyCode::Right | KeyCode::Down | KeyCode::Tab => 1,
            KeyCode::Enter => {
                if let Some(key) = at.and_then(|n| keys[n].clone()) {
                    self.act(Do::Open(key));
                }
                return;
            }
            KeyCode::Esc | KeyCode::Char('a' | 'b') => return self.act(Do::Home),
            KeyCode::Char('m') => return self.act(Do::Map),
            _ => return,
        };
        let Some(n) = at else {
            self.selected = keys.into_iter().flatten().next();
            return;
        };
        // Places whose program is not running are stepped over.
        let mut to = n as isize + step;
        while let Some(key) = usize::try_from(to).ok().and_then(|t| keys.get(t)) {
            if key.is_some() {
                self.selected = key.clone();
                return;
            }
            to += step;
        }
    }

    pub(super) fn draw_board(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let board = self.config.board.clone();
        if board.tiles.is_empty() {
            let text = vec![
                Line::from("Your board is empty.").bold(),
                Line::default(),
                Line::from("Open a program and press p to put it here. Up to four fit.")
                    .fg(t.muted),
            ];
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), r);
            return;
        }
        for (area, tile) in areas(board.layout, r).into_iter().zip(&board.tiles) {
            if area.width < 8 || area.height < 3 {
                continue;
            }
            if let Some(i) = self.on_tile(tile).cloned() {
                self.shape = tile.view;
                self.card(f, area, &i);
                self.shape = None;
                self.hits.push((area, Do::Open(i.key.clone())));
                continue;
            }
            f.render_widget(Block::new().style(t.on(t.card)), area);
            let inner = Rect::new(area.x + 2, area.y + 1, area.width - 4, area.height - 2);
            let text = vec![
                Line::from(tile.program.clone()).bold(),
                Line::from(if self.ready {
                    "Not running now."
                } else {
                    "Looking for it."
                })
                .fg(t.muted),
            ];
            f.render_widget(Paragraph::new(text), inner);
        }
    }
}

pub(super) fn fits(t: &Tile, i: &Item) -> bool {
    i.name == t.program && (t.project.is_none() || t.project == i.project)
}

fn areas(layout: Layout, r: Rect) -> Vec<Rect> {
    let (wide, tall) = (
        r.width.saturating_sub(GAP) / 2,
        r.height.saturating_sub(GAP) / 2,
    );
    let (right, low) = (r.x + wide + GAP, r.y + tall + GAP);
    match layout {
        Layout::One => vec![r],
        Layout::Side => vec![
            Rect::new(r.x, r.y, wide, r.height),
            Rect::new(right, r.y, wide, r.height),
        ],
        Layout::Stacked => vec![
            Rect::new(r.x, r.y, r.width, tall),
            Rect::new(r.x, low, r.width, tall),
        ],
        Layout::Four => vec![
            Rect::new(r.x, r.y, wide, tall),
            Rect::new(right, r.y, wide, tall),
            Rect::new(r.x, low, wide, tall),
            Rect::new(right, low, wide, tall),
        ],
    }
}
