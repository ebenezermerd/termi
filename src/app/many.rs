//! Screens that show many programs at once: the star map, a family, and the plain list.

use super::*;
use crate::{links, plans::Plan, scene};

/// Groups past this many are too small to tell apart.
const MOST_GROUPS: usize = 12;
const MOST_PARTS: usize = 8;
const FILTERS: [&str; 4] = ["Worth a look", "Busiest", "Forgotten", "Open to others"];

#[derive(Default)]
pub struct Map {
    pub on: bool,
    filter: usize,
    group: Option<String>,
    row: usize,
    /// The last layout, and what it was made for.
    layout: Option<(Sizes, Vec<scene::Cluster>)>,
}

type Sizes = (Vec<(usize, usize)>, u16, u16);

/// The connections as last read, and when that began.
#[derive(Clone, Default)]
pub struct Links(Arc<Mutex<Reading>>);

type Reading = (Option<Instant>, Found);

/// The outer one is empty before the first reading, the inner one when it did not work.
type Found = Option<Option<Vec<links::Link>>>;

impl Links {
    /// Reads them again in the background when they are old.
    pub fn refresh(&self) {
        let mut l = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if l.0.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        l.0 = Some(Instant::now());
        let shared = self.clone();
        thread::spawn(move || {
            let found = links::read();
            shared.0.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(found);
        });
    }

    fn get(&self) -> Found {
        let l = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        l.1.clone()
    }
}

fn group(i: &Item) -> String {
    i.project.clone().unwrap_or_else(|| "No project".into())
}

/// Whether an item belongs under a filter.
fn passes(filter: usize, i: &Item, now: u64) -> bool {
    let st = view::state(i, now);
    match filter {
        0 => {
            i.plan.as_ref().is_some_and(Plan::trouble)
                || st.calls()
                || matches!(st, State::Quiet | State::Warned | State::Retries)
        }
        1 => i.running() && i.cpu >= 1.0,
        2 => st == State::Forgotten,
        _ => i.ports.iter().any(|p| p.open),
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl App {
    pub(super) fn show_map(&mut self) {
        self.home();
        self.map.on = true;
        self.focus = false;
        self.family = false;
        self.search.clear();
        self.typing = false;
    }

    pub(super) fn filter(&mut self, n: usize) {
        self.map.filter = n % FILTERS.len();
        self.map.group = None;
        self.map.row = 0;
    }

    pub(super) fn group(&mut self, name: String) {
        self.map.row = 0;
        self.map.group = (self.map.group.as_ref() != Some(&name)).then_some(name);
    }

    pub(super) fn map_key(&mut self, code: KeyCode) {
        let rows = self.standing_out();
        match code {
            KeyCode::Tab | KeyCode::Right => self.filter(self.map.filter + 1),
            KeyCode::BackTab | KeyCode::Left => self.filter(self.map.filter + FILTERS.len() - 1),
            KeyCode::Char(c @ '1'..='4') => self.filter(c as usize - '1' as usize),
            KeyCode::Down => self.map.row = (self.map.row + 1).min(rows.len().saturating_sub(1)),
            KeyCode::Up => self.map.row = self.map.row.saturating_sub(1),
            KeyCode::Enter => {
                if let Some(key) = rows.get(self.map.row).cloned() {
                    self.act(Do::Open(key));
                }
            }
            KeyCode::Esc if self.map.group.is_some() => self.map.group = None,
            KeyCode::Esc | KeyCode::Char('m' | 'a') => self.act(Do::Home),
            KeyCode::Char('b') => self.act(Do::Board),
            _ => {}
        }
    }

    /// The items in the list next to the map.
    fn standing_out(&self) -> Vec<String> {
        let now = job::now();
        let mut all: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| match &self.map.group {
                Some(g) => group(i) == *g,
                None => passes(self.map.filter, i, now),
            })
            .collect();
        if self.map.group.is_none() && self.map.filter == 1 {
            all.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
            all.truncate(5);
        }
        all.iter().map(|i| i.key.clone()).collect()
    }

    pub(super) fn draw_map(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let now = job::now();
        let mut x = 0;
        for (n, name) in FILTERS.iter().enumerate() {
            let on = self.map.group.is_none() && self.map.filter == n;
            let s = Span::from(format!(" {name} "));
            let w = s.width() as u16;
            if x + w > r.width {
                break;
            }
            put(
                f,
                r,
                x,
                if on {
                    s.bg(t.text).fg(t.ground)
                } else {
                    s.bg(t.key)
                },
            );
            self.hit(r, x, w, Do::Filter(n));
            x += w + 1;
        }
        let r = Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2));
        if r.height < 4 {
            return;
        }
        let wide = r.width >= 86;
        let sky = if wide {
            Rect::new(r.x, r.y, r.width * 66 / 100, r.height)
        } else {
            Rect::new(r.x, r.y, r.width, r.height * 55 / 100)
        };
        f.render_widget(Block::new().style(t.on(t.card)), sky);

        let mut groups: Vec<(String, Vec<&Item>)> = Vec::new();
        for i in &self.items {
            let name = group(i);
            match groups.iter_mut().find(|g| g.0 == name) {
                Some(g) => g.1.push(i),
                None => groups.push((name, vec![i])),
            }
        }
        groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        let label = |g: &(String, Vec<&Item>)| format!("{} {}", cut(&g.0, 18), g.1.len());
        let sizes: Vec<(usize, usize)> = groups
            .iter()
            .take(MOST_GROUPS)
            .map(|g| (g.1.len(), label(g).chars().count()))
            .collect();
        // Finding room takes time, and the groups should not move around on their own.
        let made_for = (sizes, sky.width, sky.height);
        let all = match &self.map.layout {
            Some((m, all)) if *m == made_for => all.clone(),
            _ => scene::arrange(&made_for.0, sky.width as usize, sky.height as usize),
        };
        let hidden = groups.len() - all.len();
        let rows = self.standing_out();
        let marked: Vec<(usize, usize)> = groups
            .iter()
            .enumerate()
            .flat_map(|(q, g)| g.1.iter().enumerate().map(move |(n, i)| (q, n, i)))
            .filter(|(_, _, i)| self.map.group.is_none() && rows.contains(&i.key))
            .map(|(q, n, _)| (q, n))
            .collect();
        let chosen = self
            .map
            .group
            .as_ref()
            .and_then(|n| groups.iter().position(|g| g.0 == *n));
        let mut g = Grid::new(sky.width as usize, sky.height as usize);
        scene::stars(&mut g, &all, &marked, chosen, self.frame);
        self.dots(f, sky, &g);
        let names: Vec<(String, String)> = groups.iter().map(|g| (g.0.clone(), label(g))).collect();
        self.map.layout = Some((made_for, all.clone()));
        for (q, (c, (name, text))) in all.iter().zip(names).enumerate() {
            let row = c.label_row() as u16;
            let w = text.chars().count() as u16;
            let x = ((c.x / 9.0) as u16)
                .saturating_sub(w / 2)
                .min(sky.width.saturating_sub(w));
            if row < sky.height {
                let line = Rect::new(sky.x, sky.y + row, sky.width, 1);
                let color = if chosen == Some(q) { t.text } else { t.muted };
                put(f, line, x, Span::from(text).fg(color));
                self.hit(line, x, w, Do::Group(name));
            }
        }

        let side = if wide {
            let x = sky.x + sky.width + 2;
            Rect::new(x, r.y + 1, (r.x + r.width).saturating_sub(x), r.height - 1)
        } else {
            let y = sky.y + sky.height + 1;
            Rect::new(r.x + 1, y, r.width - 2, (r.y + r.height).saturating_sub(y))
        };
        let mut at = Down { r: side, y: 0 };
        let found = rows.len();
        let (title, sub) = match (&self.map.group, self.map.filter) {
            (Some(g), _) => (g.clone(), plural(found, "program")),
            (_, 0) if found == 0 => (
                "All is well".into(),
                "Nothing failed, went quiet or waits for you.".into(),
            ),
            (_, 0) => (
                format!("{found} worth a look"),
                format!("Out of {}. The rest are fine.", self.items.len()),
            ),
            (_, 1) if found == 0 => ("All is calm".into(), "Nothing uses much right now.".into()),
            (_, 1) => ("The busiest".into(), "By processor use right now.".into()),
            (_, 2) if found == 0 => (
                "Nothing forgotten".into(),
                "No program has sat idle for three days. Containers are not checked.".into(),
            ),
            (_, 2) => {
                let held: u64 = self
                    .items
                    .iter()
                    .filter(|i| rows.contains(&i.key))
                    .map(|i| i.memory)
                    .sum();
                (
                    format!("{found} you may have forgotten"),
                    format!("Together they hold {} of memory.", view::size(held as f64)),
                )
            }
            (_, _) if found == 0 => (
                "Nothing is open to others".into(),
                "Only this computer can reach your programs.".into(),
            ),
            _ => (
                format!("{found} open to your network"),
                "Other devices may be able to reach these.".into(),
            ),
        };
        at.text(f, Line::from(title).bold());
        at.text(f, Line::from(sub).fg(t.muted));
        if hidden > 0 {
            let text = format!("{} not on the map.", plural(hidden, "smaller group"));
            at.text(f, Line::from(text).fg(t.muted));
        }
        at.y += 1;
        self.map.row = self.map.row.min(found.saturating_sub(1));
        // Each entry takes three rows. The chosen one is always in sight.
        let room = (side.height.saturating_sub(at.y) / 3).max(1) as usize;
        let from = (self.map.row + 1).saturating_sub(room);
        for (n, key) in rows.iter().enumerate().skip(from).take(room) {
            let Some(i) = self.item(key).cloned() else {
                continue;
            };
            let (Some(top), low) = (at.row(), at.row()) else {
                return;
            };
            at.y += 1;
            let on = n == self.map.row;
            let fact = match self.map.filter {
                _ if self.map.group.is_some() => view::side(&i, now),
                1 => format!("{:.0}%", i.cpu),
                2 => view::long(now.saturating_sub(i.start)),
                3 => i
                    .ports
                    .iter()
                    .find(|p| p.open)
                    .map_or_else(String::new, |p| format!(":{}", p.number)),
                _ if i.plan.is_some() => "see its runs".into(),
                _ => view::state(&i, now).word().to_lowercase(),
            };
            let w = (top.width as usize).saturating_sub(fact.len() + 3);
            if on {
                f.render_widget(Block::new().style(t.on(t.key)), top);
            }
            let mark = if on && t.plain { ">" } else { " " };
            put(
                f,
                top,
                0,
                Span::from(format!("{mark}{}", cut(&i.name, w))).bold(),
            );
            let end = top.width.saturating_sub(fact.len() as u16 + 1);
            put(f, top, end, Span::from(fact));
            self.hit(top, 0, top.width, Do::Open(key.clone()));
            if let Some(low) = low {
                let text = format!(" {}, {}", group(&i), view::size(i.memory as f64));
                put(
                    f,
                    low,
                    0,
                    Span::from(cut(&text, low.width as usize)).fg(t.muted),
                );
            }
        }
    }

    /// The family of the open item, cut to what fits.
    pub(super) fn parts(&self) -> Vec<Item> {
        let Some(i) = self.current() else {
            return Vec::new();
        };
        let i = self.elder.as_ref().and_then(|k| self.item(k)).unwrap_or(i);
        links::family(&self.items, i).into_iter().cloned().collect()
    }

    pub(super) fn show_family(&mut self) {
        self.elder = None;
        if self.parts().len() < 2 {
            return self.say("Nothing else belongs to it.");
        }
        self.elder = self.selected.clone();
        self.confirm = None;
        self.family = true;
        self.links.refresh();
    }

    pub(super) fn step_part(&mut self, by: isize) {
        let parts = self.parts();
        let n = parts.len().min(MOST_PARTS) as isize;
        let at = parts
            .iter()
            .position(|i| Some(&i.key) == self.selected.as_ref());
        if n > 0 {
            let to = (at.unwrap_or(0) as isize + by).rem_euclid(n);
            self.selected = Some(parts[to as usize].key.clone());
        }
        self.confirm = None;
    }

    pub(super) fn draw_family(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        self.links.refresh();
        let known = self.links.get();
        let parts = self.parts();
        let hidden = parts.len().saturating_sub(MOST_PARTS);
        let mut shown: Vec<Item> = parts.iter().take(MOST_PARTS).cloned().collect();
        if let (Some(i), false) = (
            self.current().cloned(),
            shown.iter().any(|i| Some(&i.key) == self.selected.as_ref()),
        ) {
            shown.pop();
            shown.push(i);
        }
        let Some(me) = shown
            .iter()
            .position(|i| Some(&i.key) == self.selected.as_ref())
        else {
            return;
        };
        let links = links::between(
            &shown,
            known.as_ref().and_then(|k| k.as_deref()).unwrap_or(&[]),
        );
        let started: Vec<(usize, usize)> = (0..shown.len())
            .flat_map(|a| (0..shown.len()).map(move |b| (a, b)))
            .filter(|(a, b)| a != b && links::started(&shown[*b], &shown[*a]))
            .collect();
        let used_by: Vec<usize> = links.iter().filter(|l| l.1 == me).map(|l| l.0).collect();
        let uses: Vec<usize> = links.iter().filter(|l| l.0 == me).map(|l| l.1).collect();
        let boss = started.iter().find(|l| l.0 == me).map(|l| l.1);
        let helpers = started.iter().filter(|l| l.1 == me).count();
        let lines: Vec<(usize, usize)> = links.iter().chain(&started).copied().collect();
        let low: Vec<bool> = (0..shown.len())
            .map(|n| links.iter().any(|l| l.1 == n))
            .collect();
        let looks: Vec<scene::Look> = (0..shown.len())
            .map(|n| match n {
                n if n == me => scene::Look::Chosen,
                n if used_by.contains(&n) => scene::Look::Hit,
                _ => scene::Look::Plain,
            })
            .collect();

        let wide = r.width >= 86;
        let room = if wide {
            Rect::new(r.x, r.y, r.width * 66 / 100, r.height)
        } else {
            Rect::new(r.x, r.y, r.width, r.height * 55 / 100)
        };
        f.render_widget(Block::new().style(t.on(t.card)), room);
        let seats = scene::seats(&low, room.width as usize, room.height as usize);
        let mut g = Grid::new(room.width as usize, room.height as usize);
        scene::cubes(&mut g, &seats, &looks, &lines, self.frame);
        self.dots(f, room, &g);
        let deep = if g.w < 120 { 36.0 } else { 62.0 };
        for (n, (i, (x, y))) in shown.iter().zip(&seats).enumerate() {
            let most = (room.width as usize / shown.len().min(4)).clamp(6, 24);
            let mark = if n == me && t.plain { ">" } else { " " };
            let text = format!("{mark}{} ", cut(&i.name, most - 2));
            let w = text.chars().count() as u16;
            let row = ((y + deep) / 20.0).round() as u16;
            let x = ((x / 9.0) as u16)
                .saturating_sub(w / 2)
                .min(room.width.saturating_sub(w));
            if row < room.height {
                let line = Rect::new(room.x, room.y + row, room.width, 1);
                let s = Span::from(text);
                let s = if n == me {
                    s.bg(t.text).fg(t.ground)
                } else {
                    s.bg(t.key).fg(t.text)
                };
                put(f, line, x, s);
                self.hit(line, x, w, Do::Part(i.key.clone()));
            }
        }

        let side = if wide {
            let x = room.x + room.width + 2;
            Rect::new(x, r.y + 1, (r.x + r.width).saturating_sub(x), r.height - 1)
        } else {
            let y = room.y + room.height + 1;
            Rect::new(r.x + 1, y, r.width - 2, (r.y + r.height).saturating_sub(y))
        };
        let mut at = Down { r: side, y: 0 };
        let i = &shown[me];
        at.text(f, Line::from(i.name.clone()).bold());
        at.text(f, Line::from(view::say(i, job::now())));
        at.y += 1;
        if let Some(c) = self.confirm.as_ref().filter(|c| !c.all.is_empty()) {
            let names: Vec<String> = c
                .all
                .iter()
                .filter_map(|k| self.item(k))
                .map(|i| i.name.clone())
                .collect();
            let text = format!("Stop all {} of these?", names.len());
            at.text(f, Line::from(text).bold());
            at.text(f, Line::from(names.join(", ")));
            if c.force {
                let text = "Those that did not listen before are forced, and cannot save first.";
                at.text(f, Line::from(text).bold());
            }
            let kept = parts.iter().filter(|i| i.kind == Kind::Editor).count();
            if kept > 0 {
                let text = "Editors stay open, because they may hold unsaved work.";
                at.text(f, Line::from(text).fg(t.muted));
            }
            at.y += 1;
            if let Some(row) = at.row() {
                put(f, row, 0, Span::from(" Stop all ").bg(t.accent).fg(t.ink));
                put(f, row, 12, Span::from(" Keep them ").bg(t.key));
                self.hit(row, 0, 10, Do::Stop);
                self.hit(row, 12, 11, Do::Keep);
            }
            return;
        }
        if let Some(boss) = boss {
            at.text(f, Line::from("Started by").fg(t.muted));
            at.text(f, Line::from(shown[boss].name.clone()));
            at.y += 1;
        }
        if !uses.is_empty() {
            at.text(f, Line::from("It uses").fg(t.muted));
            for n in &uses {
                at.text(f, Line::from(shown[*n].name.clone()));
            }
            at.y += 1;
        }
        if helpers > 0 {
            let text = format!("It started {helpers} of these.");
            at.text(f, Line::from(text).fg(t.muted));
        } else if !used_by.is_empty() {
            at.text(f, Line::from("If it stops, these lose it").fg(t.muted));
            for n in &used_by {
                at.text(f, Line::from(shown[*n].name.clone()).fg(t.accent));
            }
        } else {
            let text = match &known {
                _ if i.container.is_some() => {
                    "Nothing here says that it needs it. termi cannot see connections inside Docker."
                }
                None => "Looking for connections.",
                Some(None) => "Connections cannot be read, because lsof is not installed.",
                Some(Some(_)) => "Nothing here is connected to it right now.",
            };
            at.text(f, Line::from(text).fg(t.muted));
        }
        if hidden > 0 {
            at.y += 1;
            let text = format!("{} not in the picture.", plural(hidden, "more part"));
            at.text(f, Line::from(text).fg(t.muted));
        }
    }

    /// A list for terminals without dots or colour, with the chosen item below it.
    pub(super) fn draw_list(&mut self, f: &mut Frame, r: Rect) {
        let now = job::now();
        let below = if r.height >= 22 { 12 } else { 0 };
        let rows = (r.height - below)
            .saturating_sub(u16::from(below > 0))
            .max(1);
        self.columns = 1;
        self.per_page = rows as usize;
        let at = self.index().unwrap_or(0);
        let start = at / self.per_page * self.per_page;
        let items: Vec<Item> = self.shown().into_iter().skip(start).cloned().collect();
        let w = r.width as usize;
        for (n, i) in items.iter().take(self.per_page).enumerate() {
            let line = Rect::new(r.x, r.y + n as u16, r.width, 1);
            let on = self.selected.as_ref() == Some(&i.key);
            let bar = view::share(i).map_or_else(String::new, |q| {
                let lit = (q * 14.0).round() as usize;
                format!("[{}{}]", "#".repeat(lit), "-".repeat(14 - lit))
            });
            let word = format!("[{}]", view::state(i, now).word().to_uppercase());
            let mark = if on { ">" } else { " " };
            let mut text = format!("{mark} {:<23}", cut(&i.name, 22));
            if w >= 90 {
                text += &format!("{:<15}", cut(&group(i), 14));
            }
            if w >= 70 {
                text += &format!("{bar:<18}");
            }
            text += &format!("{word:<17}{}", view::side(i, now));
            let text = format!("{:<w$}", cut(&text, w));
            let style = if on {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            f.render_widget(Span::styled(text, style), line);
            self.hits.push((line, Do::Open(i.key.clone())));
        }
        if below == 0 {
            return;
        }
        if let Some(i) = self.shown().get(at).map(|i| (*i).clone()) {
            let y = r.y + r.height - below;
            let pw = (r.width / 2).min(48);
            self.picture(f, Rect::new(r.x + 1, y, pw, below), &i, now);
            let x = r.x + pw + 4;
            let side = Rect::new(x, y, (r.x + r.width).saturating_sub(x), below);
            let text = vec![
                Line::from(i.name.clone()).bold(),
                Line::from(view::say(&i, now)),
            ];
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), side);
        }
    }

    /// A face with a few words under it.
    pub(super) fn draw_face(&mut self, f: &mut Frame, r: Rect, sleeps: bool, words: Vec<Line>) {
        let n = words.len() as u16;
        let tall = r.height.saturating_sub(n + 1).min(14);
        let top = r.y + r.height.saturating_sub(tall + n + 1) / 2;
        if tall >= 5 {
            let w = r.width.min(60);
            let area = Rect::new(r.x + (r.width - w) / 2, top, w, tall);
            let mut g = Grid::new(w as usize, tall as usize);
            scene::face(&mut g, sleeps, self.frame);
            self.dots(f, area, &g);
        }
        let y = if tall >= 5 { top + tall + 1 } else { r.y };
        let area = Rect::new(r.x, y, r.width, (r.y + r.height).saturating_sub(y));
        let words = Paragraph::new(words).centered().wrap(Wrap { trim: true });
        f.render_widget(words, area);
    }

    /// What someone sees the very first time.
    pub(super) fn draw_welcome(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let words = vec![
            Line::from("Hello. This is termi.").bold(),
            Line::default(),
            Line::from("Each card is one program that runs on this computer."),
            Line::from(
                "Its drawing shows what it is doing. Colour means now, or that it needs you.",
            ),
            Line::default(),
            Line::from("To see progress too, start things with"),
            Line::from("termi run npm install").bold(),
            Line::default(),
            Line::from("Press any key to begin.").fg(t.muted),
        ];
        self.draw_face(f, r, false, words);
    }
}
