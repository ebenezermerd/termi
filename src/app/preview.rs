//! Draws termi with made up programs, for the window with settings. It shows the user's own
//! settings, so what the window shows is what the terminal shows.

use super::*;
use crate::{
    containers::Condition,
    forms::Progress,
    job::Job,
    procs::{part_of_system, Port},
};
use ratatui::{backend::TestBackend, buffer::Buffer, style::Color, Terminal};
use serde_json::{json, Value};
use std::io::Write;

const OUTPUT: &str = "\
reading the settings
checking what is already there
12 of 90 are new
fetching the new ones
writing to disk
still going";

const SCREEN: &str = "\
# Notes for Friday

Water the plants
Call the printer about the posters
Buy tape and string

~
~
NORMAL   notes.md   3 lines";

fn made_up(name: &str, project: &str, kind: Kind, seed: u32) -> Item {
    Item {
        key: name.into(),
        pid: seed,
        members: vec![(0, 0)],
        name: name.into(),
        kind,
        project: Some(project.into()),
        root: None,
        folder: None,
        by: "You, in zsh".into(),
        starter: None,
        ports: Default::default(),
        cpu: 0.0,
        memory: 0,
        start: job::now().saturating_sub(4000),
        job: None,
        container: None,
        plan: None,
        system: false,
        landed: Vec::new(),
        work: 4_000_000,
        rival: None,
        purpose: None,
    }
}

fn going(progress: Progress, lines: usize) -> Option<Job> {
    let now = job::now();
    Some(Job {
        started: now - 60,
        last_output: now,
        progress: Some(progress),
        lines,
        ..Job::default()
    })
}

/// A share that grows from 0 to 1 and starts again.
fn share(f: f64, frames: f64) -> f64 {
    (f % (frames * 1.1) / frames).min(1.0)
}

fn sample(kind: Kind, f: f64) -> Item {
    let (name, project) = match kind {
        Kind::Server => ("Storefront", "shop"),
        Kind::Database => ("Orders", "shop"),
        Kind::Build => ("Release build", "atlas"),
        Kind::Install => ("npm install", "fieldnotes"),
        Kind::Download => ("curl", "maps"),
        Kind::Test => ("Checks", "atlas"),
        Kind::Watcher => ("Style watcher", "shop"),
        Kind::Tunnel => ("Way in from outside", "shop"),
        Kind::Assistant => ("AI tool", "fieldnotes"),
        Kind::Editor => ("Notes in Vim", "fieldnotes"),
        Kind::Script => ("embed", "birdsong"),
        Kind::Other => ("ingest", "birdsong"),
    };
    let mut i = made_up(name, project, kind, kind as u32 * 13 + 5);
    let count = |total: f64, unit: &str| Progress::Count {
        done: (share(f, 260.0) * total).round(),
        total,
        unit: unit.into(),
    };
    i.job = match kind {
        Kind::Build => going(
            Progress::Steps {
                now: 1 + (share(f, 300.0) * 6.0) as usize,
                total: 7,
            },
            40,
        ),
        Kind::Install => going(count(90.0, "packages"), 80),
        Kind::Test => going(count(48.0, "checks"), 48),
        Kind::Download => going(
            Progress::Bytes {
                done: share(f, 300.0) * 4.2e9,
                total: 4.2e9,
            },
            20,
        ),
        Kind::Script => going(Progress::Percent((share(f, 400.0) * 100.0).round()), 100),
        Kind::Other => going(Progress::Percent(0.0), 300).map(|j| Job {
            progress: None,
            tail: vec!["shard 63 flushed ok".into()],
            ..j
        }),
        Kind::Watcher => going(Progress::Percent(0.0), 40).map(|mut j| {
            let now = job::now_ms();
            j.progress = None;
            j.signs.bursts = 6;
            // One moment of work every five seconds, seen from the picture's own clock.
            let since = (f * 110.0) as u64 % 5000;
            j.signs.woke = (0..4).rev().map(|n| now - since - n * 5000).collect();
            j
        }),
        Kind::Editor => going(Progress::Percent(0.0), 0).map(|mut j| {
            j.progress = None;
            j.signs.screen = SCREEN.lines().map(String::from).collect();
            j
        }),
        _ => None,
    };
    if let Some(j) = &mut i.job {
        if j.tail.is_empty() {
            j.tail = OUTPUT.lines().map(String::from).collect();
        }
    }
    if matches!(kind, Kind::Server | Kind::Database) {
        let number = if kind == Kind::Server { 5173 } else { 5432 };
        i.ports.insert(Port {
            number,
            open: false,
        });
    }
    i
}

/// A program of this kind that can have the chosen drawing. Which ones fit depends on what a
/// program says about its progress, so each way of saying it is tried.
fn fitting(kind: Kind, form: Option<Form>, f: f64) -> Item {
    let usual = sample(kind, f);
    let fits = |i: &Item| form.is_none_or(|v| view::views(i).contains(&v));
    if fits(&usual) {
        return usual;
    }
    let q = share(f, 300.0);
    let ways = [
        Some(Progress::Count {
            done: (q * 90.0).round(),
            total: 90.0,
            unit: "parts".into(),
        }),
        Some(Progress::Steps {
            now: 1 + (q * 6.0) as usize,
            total: 7,
        }),
        Some(Progress::Bytes {
            done: q * 4.2e9,
            total: 4.2e9,
        }),
        Some(Progress::Percent((q * 100.0).round())),
        None,
    ];
    ways.into_iter()
        .map(|progress| {
            let mut i = usual.clone();
            let mut job = i.job.take().or_else(|| going(Progress::Percent(0.0), 40));
            if let Some(j) = &mut job {
                j.progress = progress;
            }
            i.job = job;
            i
        })
        .find(fits)
        .unwrap_or(usual)
}

fn planned() -> Item {
    let mut plan = crate::plans::example();
    plan.next = Some(job::now() + 4 * 3600 + 25 * 60);
    let mut all = Vec::new();
    procs::add_plans(&mut all, vec![plan], job::now());
    let mut i = all.remove(0);
    (i.name, i.project) = ("Nightly backup".into(), Some("fieldnotes".into()));
    i
}

/// Every kind of thing that the switches for processes hide or show.
fn mixture(f: f64) -> Vec<Item> {
    let mut boxed = sample(Kind::Database, f);
    boxed.container = Some(Container {
        id: "example".into(),
        name: boxed.name.clone(),
        image: "postgres".into(),
        kind: Kind::Database,
        project: boxed.project.clone(),
        service: None,
        needs: Vec::new(),
        folder: None,
        ports: boxed.ports.clone(),
        condition: Condition::Running,
        age: 90_000,
        cpu: 1.0,
        memory: 0,
        log: None,
    });
    let mut over = sample(Kind::Test, 0.0);
    over.members.clear();
    if let Some(j) = &mut over.job {
        (j.ended, j.exit) = (Some(job::now() - 300), Some(1));
    }
    let mut system = made_up("AirPlay", "", Kind::Server, 7);
    system.project = None;
    system.ports.insert(Port {
        number: 7000,
        open: true,
    });
    part_of_system(&mut system);
    vec![
        sample(Kind::Install, f),
        sample(Kind::Server, f),
        boxed,
        over,
        planned(),
        system,
    ]
}

fn cast(app: &App, known: &[Item], page: &str, f: f64) -> Vec<Item> {
    match page.split_once('/') {
        Some(("views", "scheduled")) => vec![planned()],
        Some(("views", key)) => Kind::ALL
            .iter()
            .filter(|k| k.key() == key)
            .map(|k| fitting(*k, app.config.views.get(key).copied(), f))
            .collect(),
        _ if page == "processes" => mixture(f),
        _ if page == "board" => {
            let tiles = app.config.board.tiles.iter();
            tiles
                .filter_map(|t| known.iter().find(|i| board::fits(t, i)).cloned())
                .collect()
        }
        _ => [Kind::Install, Kind::Build, Kind::Script, Kind::Server]
            .into_iter()
            .map(|k| sample(k, f))
            .collect(),
    }
}

fn hex(c: Color) -> Value {
    match c {
        Color::Rgb(r, g, b) => json!(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)),
        _ => Value::Null,
    }
}

/// Rows of runs that look the same: the text, its colour, the colour behind it, and if it is bold.
fn rows(b: &Buffer) -> Value {
    let mut all = Vec::new();
    for y in 0..b.area.height {
        let mut runs: Vec<(String, Color, Color, bool)> = Vec::new();
        for x in 0..b.area.width {
            let c = &b[(x, y)];
            let bold = c.modifier.contains(Modifier::BOLD);
            match runs.last_mut() {
                Some(r) if (r.1, r.2, r.3) == (c.fg, c.bg, bold) => r.0 += c.symbol(),
                _ => runs.push((c.symbol().into(), c.fg, c.bg, bold)),
            }
        }
        let runs: Vec<Value> = runs
            .into_iter()
            .map(|r| json!([r.0, hex(r.1), hex(r.2), r.3]))
            .collect();
        all.push(Value::from(runs));
    }
    all.into()
}

fn busy(mut items: Vec<Item>, f: f64) -> Vec<Item> {
    for i in &mut items {
        let wave = 45.0 + 35.0 * (f * 0.09 + f64::from(i.pid)).sin();
        i.cpu = (wave * crate::grid::noise(f, f64::from(i.pid))) as f32;
    }
    items
}

struct Preview {
    app: App,
    page: String,
    /// The programs that really run, for their kinds.
    known: Vec<Item>,
    /// Whether everything that runs has been looked at.
    complete: bool,
    screen: Terminal<TestBackend>,
}

impl Preview {
    fn new(page: &str, cols: u16, rows: u16, config: Config) -> io::Result<Preview> {
        let mut app = App::new(Ok(config));
        // Nothing here may change the settings.
        app.problem = Some(String::new());
        app.theme = Theme::with(&app.config, true, true);
        let screen = Terminal::new(TestBackend::new(cols, rows)).map_err(io::Error::other)?;
        let page = page.to_string();
        Ok(Preview {
            app,
            page,
            known: Vec::new(),
            complete: false,
            screen,
        })
    }

    fn step(&mut self) -> io::Result<Value> {
        let f = self.app.frame;
        if self.app.history.is_empty() {
            // Otherwise the picture would start with nothing in its past.
            for n in (1..HISTORY).rev() {
                self.app.update(busy(
                    cast(&self.app, &self.known, &self.page, f),
                    f - n as f64,
                ));
            }
        }
        self.app
            .update(busy(cast(&self.app, &self.known, &self.page, f), f));
        let page = self.page.clone();
        let app = &mut self.app;
        app.ready = self.complete;
        self.screen
            .draw(|frame| {
                let area = frame.area();
                let t = app.theme;
                frame.render_widget(Block::new().style(t.on(t.ground)), area);
                let head = Rect::new(1, 1, area.width.saturating_sub(2), 1);
                let body = Rect::new(
                    1,
                    3,
                    area.width.saturating_sub(2),
                    area.height.saturating_sub(4),
                );
                let title = match &page[..] {
                    "board" => "My board",
                    p if p.starts_with("views/") => "One program",
                    _ => "Everything",
                };
                put(frame, head, 1, Span::from("termi").bold());
                put(frame, head, 8, Span::from(title).fg(t.muted));
                if page == "board" {
                    app.draw_board(frame, body);
                } else if page.starts_with("views/") {
                    if let Some(i) = app.items.first().cloned() {
                        app.card(frame, body, &i);
                    }
                } else if t.plain {
                    app.draw_list(frame, body);
                } else {
                    app.pairs(frame, body);
                }
            })
            .map_err(io::Error::other)?;
        if self.app.config.movement {
            self.app.frame += 1.0;
        }
        Ok(rows(self.screen.backend().buffer()))
    }
}

impl App {
    /// Cards in two columns, which is what fits in a small window.
    fn pairs(&mut self, f: &mut Frame, r: Rect) {
        let items = self.items.clone();
        let lines = (items.len().div_ceil(2) as u16).max(1);
        let w = r.width.saturating_sub(GAP) / 2;
        let h = (r.height + GAP) / lines - GAP;
        for (n, i) in items.iter().enumerate() {
            let (c, l) = (n as u16 % 2, n as u16 / 2);
            let area = Rect::new(r.x + c * (w + GAP), r.y + l * (h + GAP), w, h);
            self.card(f, area, i);
        }
    }
}

/// Prints one picture for each line, until nobody reads them any more.
pub fn preview(page: &str, cols: u16, rows: u16) -> io::Result<()> {
    let mut p = Preview::new(page, cols, rows, Config::load().unwrap_or_default())?;
    let mut settings = settings_changed_at();
    let mut last = Value::Null;
    let (send, real) = channel();
    if page == "board" {
        // Programs are quick to read. Containers and schedules can take seconds.
        p.known = procs::Scanner::default().scan();
        thread::spawn(move || send.send(procs::gather()));
    }
    loop {
        if let Ok(items) = real.try_recv() {
            (p.known, p.complete) = (items, true);
        }
        let picture = p.step()?;
        // A still picture needs no repeating, but an empty line shows whether anyone reads.
        let line = if picture == last {
            String::new()
        } else {
            picture.to_string()
        };
        last = picture;
        writeln!(io::stdout(), "{line}")?;
        io::stdout().flush()?;
        thread::sleep(FRAME);
        let at = settings_changed_at();
        if at != settings {
            settings = at;
            if let Ok(c) = Config::load() {
                let f = p.app.frame;
                let known = (std::mem::take(&mut p.known), p.complete);
                p = Preview::new(page, cols, rows, c)?;
                (p.known, p.complete) = known;
                p.app.frame = f;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_picture() {
        let mut pages: Vec<String> = ["look", "board", "processes", "views/scheduled"]
            .map(String::from)
            .into();
        pages.extend(Kind::ALL.iter().map(|k| format!("views/{}", k.key())));
        for page in pages {
            let mut c = Config::default();
            c.board.tiles.push(crate::config::Tile {
                program: "Vite".into(),
                project: None,
                view: None,
            });
            let mut p = Preview::new(&page, 54, 32, c).unwrap();
            p.known = vec![sample(Kind::Server, 0.0)];
            p.known[0].name = "Vite".into();
            p.step().unwrap();
            let one = p.step().unwrap();
            assert_eq!(one.as_array().unwrap().len(), 32);
            let dots = one
                .to_string()
                .chars()
                .filter(|c| ('⠁'..='⣿').contains(c))
                .count();
            // An editor is shown as its own screen, which is text.
            let text = one.to_string().contains("Water the plants");
            assert!(dots > 10 || text, "{page} has {dots}");
        }
    }

    #[test]
    fn every_drawing_on_offer_shows_in_the_picture() {
        let forms = |k: &Value| -> Vec<Form> {
            let all = k["forms"].as_array().unwrap().iter();
            all.map(|f| serde_json::from_value(f["key"].clone()).unwrap())
                .collect()
        };
        let all = crate::settings::describe(&Config::default());
        for k in all["kinds"].as_array().unwrap() {
            let key = k["key"].as_str().unwrap();
            for form in forms(k) {
                let mut c = Config::default();
                c.views.insert(key.into(), form);
                let mut p = Preview::new(&format!("views/{key}"), 54, 32, c).unwrap();
                let picture = p.step().unwrap().to_string();
                let now = view::form(&p.app.items[0], &p.app.config);
                assert_eq!(now, form, "{key}");
                let marks = picture.chars().filter(|c| !c.is_ascii()).count();
                assert!(
                    marks > 10 || picture.len() > 1500,
                    "{key} {form:?} is empty"
                );
            }
        }
    }

    #[test]
    fn the_board_only_says_what_is_true() {
        let mut c = Config::default();
        for name in ["Vite", "Gone"] {
            c.board.tiles.push(crate::config::Tile {
                program: name.into(),
                project: None,
                view: None,
            });
        }
        let mut p = Preview::new("board", 54, 32, c).unwrap();
        let mut real = sample(Kind::Server, 0.0);
        (real.name, real.by) = ("Vite".into(), "cron".into());
        p.known = vec![real];
        assert!(p.step().unwrap().to_string().contains("Looking for it."));
        p.complete = true;
        let text = p.step().unwrap().to_string();
        assert!(text.contains("by cron") && text.contains("Not running now."));
    }

    #[test]
    fn switches_for_processes_show_in_the_picture() {
        let mut c = Config::default();
        let names = |c: &Config| {
            let mut p = Preview::new("processes", 54, 32, c.clone()).unwrap();
            p.step().unwrap();
            p.app.items.len()
        };
        assert_eq!(names(&c), 5);
        c.show.docker = false;
        c.show.ended = false;
        assert_eq!(names(&c), 3);
        c.show.system = true;
        assert_eq!(names(&c), 4);
    }
}
