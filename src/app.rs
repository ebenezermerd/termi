//! The screen: a grid of everything that runs, and a close view of one thing.

use crate::{
    config::{Config, Questions, Start},
    containers::{Container, Watcher},
    forms::{self, Form},
    grid::Grid,
    job,
    known::Kind,
    landed::Place,
    output::Outputs,
    plans,
    procs::{self, Item, Scanner},
    question::{self, Answer, Reply},
    theme::Theme,
    view::{self, State},
    watch,
};
use crossterm::{
    event::{
        self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
    },
    execute,
};
use ratatui::{
    layout::{Position, Rect},
    style::{Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph, Wrap},
    Frame,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsStr,
    io,
    process::{Command, Stdio},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

mod board;
mod many;
mod preview;

pub use preview::preview;

const FRAME: Duration = Duration::from_millis(110);
pub const HISTORY: usize = 240;
const CARD_W: u16 = 31;
const CARD_H: u16 = 17;
const GAP: u16 = 1;

/// How high a bar of CPU use is. The cube root keeps light work visible next to heavy work.
pub fn level(cpu: f32) -> f32 {
    (cpu / 100.0).clamp(0.0, 1.0).cbrt()
}

#[derive(Clone, PartialEq, Debug)]
enum Do {
    Home,
    Map,
    Board,
    /// Puts the open program on the board, or takes it off.
    Pin,
    Filter(usize),
    Group(String),
    /// Shows what belongs together with the open item.
    Family,
    Part(String),
    AskStopAll,
    StartAgain,
    Open(String),
    Show(Form),
    AskStop,
    Stop,
    Keep,
    Folder,
    Browser,
    Page(isize),
    Search,
    /// Gives the answer with this number.
    Answer(usize),
    /// Starts typing an answer.
    Words,
    SendWords,
    /// Presses Return only, which takes the default.
    Default,
}

struct Confirm {
    key: String,
    /// Set after the polite request was ignored.
    force: bool,
    /// All that will stop, when it is a whole family.
    all: Vec<String>,
}

/// What to tell the user after an answer was given.
type Outcome = Result<String, String>;

pub struct App {
    config: Config,
    theme: Theme,
    problem: Option<String>,
    items: Vec<Item>,
    history: HashMap<String, VecDeque<f32>>,
    /// What was seen in the background before this screen was opened.
    before: HashMap<String, Vec<f32>>,
    ready: bool,
    selected: Option<String>,
    focus: bool,
    search: String,
    typing: bool,
    confirm: Option<Confirm>,
    /// What was asked to stop, and when.
    stopping: HashMap<String, Instant>,
    note: Option<(String, Instant)>,
    per_page: usize,
    columns: usize,
    hits: Vec<(Rect, Do)>,
    frame: f64,
    quit: bool,
    docker: Watcher,
    /// Containers whose output is in the picture being drawn.
    reading: HashSet<String>,
    /// The answer being typed, and the number of its question.
    words: Option<(u64, String)>,
    /// The question that was just answered: its item and its number.
    sent: Option<(String, u64)>,
    results: (Sender<Outcome>, Receiver<Outcome>),
    map: many::Map,
    family: bool,
    /// The item whose family is shown, while others in it are looked at.
    elder: Option<String>,
    links: many::Links,
    welcome: bool,
    /// Containers that were stopped from here and can be started again.
    undo: Vec<Container>,
    board: bool,
    /// The drawing for the card that is being drawn, when its place on the board has its own.
    shape: Option<Form>,
}

impl App {
    pub fn new(config: Result<Config, String>) -> App {
        let (config, problem) = match config {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e)),
        };
        App {
            theme: Theme::new(&config),
            config,
            problem,
            items: Vec::new(),
            history: HashMap::new(),
            before: HashMap::new(),
            ready: false,
            selected: None,
            focus: false,
            search: String::new(),
            typing: false,
            confirm: None,
            stopping: HashMap::new(),
            note: None,
            per_page: 8,
            columns: 4,
            hits: Vec::new(),
            frame: 0.0,
            quit: false,
            docker: Watcher::default(),
            reading: HashSet::new(),
            words: None,
            sent: None,
            results: channel(),
            map: many::Map::default(),
            family: false,
            elder: None,
            links: many::Links::default(),
            welcome: false,
            undo: Vec::new(),
            board: false,
            shape: None,
        }
    }

    fn home(&mut self) {
        self.focus = false;
        self.family = false;
        self.map.on = false;
        self.board = false;
        self.confirm = None;
    }

    /// Changes the settings here and in the file, where someone else may have changed others.
    fn change(&mut self, how: impl Fn(&mut Config)) {
        how(&mut self.config);
        // A file that could not be read must not be written over.
        if self.problem.is_some() {
            return;
        }
        let saved = Config::load().and_then(|mut c| {
            how(&mut c);
            c.save().map_err(|e| e.to_string())
        });
        if let Err(e) = saved {
            self.say(format!("This could not be saved: {e}"));
        }
    }

    pub fn update(&mut self, mut items: Vec<Item>) {
        items.retain(|i| i.wanted(&self.config.show));
        for i in &items {
            if !self.history.contains_key(&i.key) {
                if let Some(before) = self.before.remove(&i.key) {
                    // Its first reading here says nothing yet, because CPU use needs two.
                    self.history.insert(i.key.clone(), before.into());
                    continue;
                }
            }
            let h = self.history.entry(i.key.clone()).or_default();
            h.push_back(level(i.cpu));
            if h.len() > HISTORY {
                h.pop_front();
            }
        }
        self.history
            .retain(|k, _| items.iter().any(|i| i.key == *k));
        let running = |k: &String| items.iter().any(|i| i.key == *k && i.running());
        self.stopping.retain(|k, _| running(k));
        if self.confirm.as_ref().is_some_and(|c| !running(&c.key)) {
            self.confirm = None;
        }
        if let Some(k) = &self.selected {
            if !items.iter().any(|i| i.key == *k) {
                if self.focus {
                    let name = self.item(k).map_or("It", |i| i.name.as_str());
                    self.note = Some((format!("{name} has ended."), Instant::now()));
                }
                self.selected = None;
                self.focus = false;
            }
        }
        self.items = items;
        if !self.focus || self.parts().len() < 2 {
            self.family = false;
        }
        self.ready = true;
        let open = self.asking().map(|j| j.asked);
        self.words = self.words.take().filter(|w| Some(w.0) == open);
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.key == key)
    }

    fn current(&self) -> Option<&Item> {
        self.item(self.selected.as_deref()?)
    }

    /// The open item, when it waits for an answer that termi can give.
    fn asking(&self) -> Option<&job::Job> {
        let i = self.current().filter(|_| self.focus)?;
        let j = i.job.as_ref().filter(|j| j.ended.is_none())?;
        let waits = j.question.is_some() && j.answerable();
        let done = self.sent.as_ref();
        let done = done.is_some_and(|(k, n)| *k == i.key && *n == j.asked);
        (waits && !done).then_some(j)
    }

    fn answer(&mut self, reply: Reply) {
        let Some(j) = self.asking() else { return };
        let (id, asked) = (j.id.clone(), j.asked);
        let said = match &reply {
            Reply::Choice(s) => format!("You answered {s}."),
            Reply::Text(s) if s.is_empty() => "You pressed Return.".into(),
            Reply::Text(s) => format!("You answered {s}."),
        };
        self.sent = self.selected.clone().map(|k| (k, asked));
        self.words = None;
        let tell = self.results.0.clone();
        thread::spawn(move || {
            let done = question::send(&id, &Answer { asked, reply });
            let _ = tell.send(done.map(|()| said));
        });
    }

    /// Reads whether the last answer arrived.
    fn hear(&mut self) {
        while let Ok(r) = self.results.1.try_recv() {
            if r.is_err() {
                self.sent = None;
            }
            self.say(r.unwrap_or_else(|e| e));
        }
    }

    fn shown(&self) -> Vec<&Item> {
        let q = self.search.to_lowercase();
        self.items
            .iter()
            .filter(|i| {
                q.is_empty()
                    || i.name.to_lowercase().contains(&q)
                    || i.by.to_lowercase().contains(&q)
                    || i.kind.words().to_lowercase().contains(&q)
                    || i.purpose
                        .as_ref()
                        .is_some_and(|p| p.to_lowercase().contains(&q))
                    || i.project
                        .as_ref()
                        .is_some_and(|p| p.to_lowercase().contains(&q))
                    || i.ports
                        .iter()
                        .any(|p| p.number.to_string().starts_with(q.trim_start_matches(':')))
            })
            .collect()
    }

    fn index(&self) -> Option<usize> {
        let key = self.selected.as_deref()?;
        self.shown().iter().position(|i| i.key == key)
    }

    fn step(&mut self, by: isize) {
        let shown = self.shown();
        if shown.is_empty() {
            return;
        }
        let last = shown.len() as isize - 1;
        let to = self.index().map_or(0, |i| (i as isize + by).clamp(0, last));
        self.selected = Some(shown[to as usize].key.clone());
        self.confirm = None;
    }

    fn page(&mut self, by: isize) {
        let shown = self.shown();
        let n = self.per_page.max(1);
        let pages = shown.len().div_ceil(n).max(1) as isize;
        let at = (self.index().unwrap_or(0) / n) as isize;
        let to = (at + by).rem_euclid(pages) as usize * n;
        self.selected = shown.get(to).map(|i| i.key.clone());
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), Instant::now()));
    }

    fn act(&mut self, what: Do) {
        match what {
            Do::Home => self.home(),
            Do::Board => self.show_board(),
            Do::Pin => self.pin(),
            Do::Map => self.show_map(),
            Do::Filter(n) => self.filter(n),
            Do::Group(name) => self.group(name),
            Do::Family => self.show_family(),
            Do::Part(key) => {
                self.selected = Some(key);
                self.confirm = None;
            }
            Do::AskStopAll => {
                let all: Vec<String> = self
                    .parts()
                    .iter()
                    // Editors may hold unsaved work, and an AI tool is the user's own window.
                    .filter(|i| i.running() && !i.system)
                    .filter(|i| !matches!(i.kind, Kind::Assistant | Kind::Editor))
                    .map(|i| i.key.clone())
                    .collect();
                if let Some(key) = self.selected.clone().filter(|_| !all.is_empty()) {
                    let force = all.iter().any(|k| self.ignored(k));
                    self.confirm = Some(Confirm { key, force, all });
                }
            }
            Do::Open(key) => {
                self.selected = Some(key);
                self.focus = true;
                self.family = false;
                self.confirm = None;
                self.typing = false;
            }
            Do::Show(form) => {
                let Some(i) = self.current() else { return };
                let (name, key) = (i.name.clone(), view::key(i));
                if self.board && self.current().is_some_and(|i| self.pinned(i)) {
                    // On the board, each place has its own drawing.
                    let tile = (name, i.project.clone());
                    self.change(|c| {
                        for t in &mut c.board.tiles {
                            if t.program == tile.0 && (t.project.is_none() || t.project == tile.1) {
                                t.view = Some(form);
                            }
                        }
                    });
                } else if view::unknown(i) {
                    self.say(format!("Learned. {name} opens like this from now on."));
                    self.change(|c| {
                        c.taught.insert(name.clone(), form);
                    });
                } else {
                    self.change(|c| {
                        c.views.insert(key.into(), form);
                    });
                }
            }
            Do::AskStop => {
                let Some(i) = self.current() else { return };
                if i.plan.is_some() {
                    return self.say("It is not running now. termi does not change its schedule.");
                }
                if i.system {
                    return self.say("This is part of the system, so termi leaves it alone.");
                }
                if !i.running() {
                    return self.say("It has already ended.");
                }
                let key = i.key.clone();
                self.confirm = Some(Confirm {
                    force: self.ignored(&key),
                    key,
                    all: Vec::new(),
                });
                // Force always asks, because nothing can be saved first.
                if !self.config.confirm && self.confirm.as_ref().is_some_and(|c| !c.force) {
                    self.act(Do::Stop);
                }
            }
            Do::Stop => {
                let Some(c) = self.confirm.take() else { return };
                self.undo.clear();
                if c.all.is_empty() {
                    let text = match self.stop(&c.key, c.force) {
                        Ok(s) | Err(s) => s,
                    };
                    return self.say(text);
                }
                let mut wrong = Vec::new();
                for key in &c.all {
                    // Force was announced, and even then only for those that did not listen.
                    let force = c.force && self.ignored(key);
                    wrong.extend(self.stop(key, force).err());
                }
                let text = match wrong.len() {
                    0 if self.undo.is_empty() => format!("Asked all {} to stop.", c.all.len()),
                    0 => format!(
                        "Asked all {} to stop. On the main screen, u starts the containers again.",
                        c.all.len()
                    ),
                    n => format!("Asked {} to stop. {}", c.all.len() - n, wrong.join(" ")),
                };
                self.say(text);
            }
            Do::StartAgain => {
                let gone = |c: &Container| {
                    let key = format!("container-{}", c.id);
                    !self.item(&key).is_some_and(Item::running)
                };
                if self.undo.is_empty() {
                    return;
                }
                if !self.undo.iter().all(gone) {
                    return self.say("Still stopping. Try again in a moment.");
                }
                let all = std::mem::take(&mut self.undo);
                self.say("Starting them again, each after what it needs.");
                self.docker.start_again(all);
            }
            Do::Keep => self.confirm = None,
            Do::Folder => {
                let Some(i) = self.current() else { return };
                match (view::places(i).first().cloned(), i.folder.clone()) {
                    (Some(p), _) => self.reveal(&p),
                    (None, Some(f)) => self.launch(&[f.as_os_str()]),
                    (None, None) => self.say("Its folder is not known."),
                }
            }
            Do::Browser => match self.current().and_then(|i| i.ports.first().copied()) {
                Some(p) => {
                    self.launch(&[format!("http://localhost:{}", p.number).as_ref()]);
                }
                None => self.say("It has no address to open."),
            },
            Do::Answer(n) => {
                let choice = self.asking().and_then(|j| j.choices.get(n).cloned());
                if let Some(name) = choice {
                    self.answer(Reply::Choice(name));
                }
            }
            Do::Words => {
                let open = self.asking().filter(|j| j.typing).map(|j| j.asked);
                self.words = open.map(|n| (n, String::new()));
            }
            Do::Default => {
                if self.asking().is_some_and(|j| j.typing) {
                    self.answer(Reply::Text(String::new()));
                }
            }
            Do::SendWords => {
                // Return on its own could accept something nobody read.
                if let Some((_, text)) = self.words.take_if(|w| !w.1.is_empty()) {
                    self.answer(Reply::Text(text));
                }
            }
            Do::Page(by) => self.page(by),
            Do::Search => {
                self.home();
                self.typing = true;
            }
        }
    }

    fn form(&self, i: &Item) -> Form {
        let own = self.shape.or_else(|| {
            let tiles = &self.config.board.tiles;
            let on = |t: &&crate::config::Tile| {
                t.program == i.name && (t.project.is_none() || t.project == i.project)
            };
            tiles.iter().filter(|_| self.board).find(on)?.view
        });
        own.filter(|f| view::views(i).contains(f))
            .unwrap_or_else(|| view::form(i, &self.config))
    }

    /// Whether it was asked to stop long enough ago and is still here.
    fn ignored(&self, key: &str) -> bool {
        // Docker waits ten seconds by itself before it forces anything.
        let docker = self.item(key).is_some_and(|i| i.container.is_some());
        let patience = Duration::from_secs(if docker { 12 } else { 4 });
        self.stopping
            .get(key)
            .is_some_and(|t| t.elapsed() > patience)
    }

    /// Asks one item to stop and says how that went.
    fn stop(&mut self, key: &str, force: bool) -> Result<String, String> {
        let Some(i) = self.item(key) else {
            return Ok("It has already ended.".into());
        };
        let name = i.name.clone();
        if let Some(c) = i.container.clone() {
            self.docker.stop(c.id.clone(), name.clone(), force);
            self.undo.push(c);
            self.stopping.insert(key.into(), Instant::now());
            return Ok(format!("Asked Docker to stop {name}."));
        }
        if procs::stop(&i.members, force) == 0 {
            return Err(format!("{name} could not be stopped."));
        }
        self.stopping.insert(key.into(), Instant::now());
        Ok(format!("Asked {name} to stop."))
    }

    /// Shows a file in its folder, with the file itself selected where the system can.
    fn reveal(&mut self, p: &Place) {
        if p.size.is_some() && cfg!(target_os = "macos") {
            self.launch(&["-R".as_ref(), p.path.as_os_str()]);
        } else {
            self.launch(&[view::place(p).as_os_str()]);
        }
    }

    fn launch(&mut self, target: &[&OsStr]) {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let done = Command::new(program)
            .args(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !done.is_ok_and(|s| s.success()) {
            let what = target.last().map(|t| t.to_string_lossy().into_owned());
            self.say(format!("Could not open {}.", what.unwrap_or_default()));
        }
    }

    fn key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            if k.code == KeyCode::Char('c') {
                self.quit = true;
            }
            return;
        }
        if std::mem::take(&mut self.welcome) {
            return;
        }
        if self.typing {
            match k.code {
                KeyCode::Esc => {
                    self.search.clear();
                    self.typing = false;
                }
                KeyCode::Enter => {
                    self.typing = false;
                    let top = self.shown().first().map(|i| i.key.clone());
                    if let Some(key) = top.filter(|_| !self.search.is_empty()) {
                        self.act(Do::Open(key));
                    }
                }
                KeyCode::Down => self.typing = false,
                KeyCode::Backspace => {
                    self.search.pop();
                }
                KeyCode::Char(c) => self.search.push(c),
                _ => {}
            }
            return;
        }
        if let Some((_, words)) = &mut self.words {
            match k.code {
                KeyCode::Esc => self.words = None,
                KeyCode::Enter => self.act(Do::SendWords),
                KeyCode::Backspace => {
                    words.pop();
                }
                KeyCode::Char(c) => words.push(c),
                _ => {}
            }
            return;
        }
        if self.confirm.is_some() {
            match k.code {
                KeyCode::Char('y') | KeyCode::Enter => self.act(Do::Stop),
                KeyCode::Char('n') | KeyCode::Esc => self.act(Do::Keep),
                _ => {}
            }
            return;
        }
        match (k.code, self.focus) {
            (KeyCode::Char('q'), _) => return self.quit = true,
            (KeyCode::Char('/'), _) => return self.act(Do::Search),
            _ => {}
        }
        if self.map.on && !self.focus {
            return self.map_key(k.code);
        }
        if self.board && !self.focus {
            return self.board_key(k.code);
        }
        if self.focus && self.family {
            match k.code {
                KeyCode::Left | KeyCode::Up => self.step_part(-1),
                KeyCode::Right | KeyCode::Down | KeyCode::Tab => self.step_part(1),
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('f') => self.family = false,
                KeyCode::Char('a') => self.act(Do::Home),
                KeyCode::Char('s') => self.act(Do::AskStopAll),
                KeyCode::Char('m') => self.act(Do::Map),
                _ => {}
            }
            return;
        }
        match (k.code, self.focus) {
            (KeyCode::Char('m'), _) => self.act(Do::Map),
            (KeyCode::Char('u'), false) => self.act(Do::StartAgain),
            (KeyCode::Char('b'), _) => self.act(Do::Board),
            (KeyCode::Char('p'), true) => self.act(Do::Pin),
            (KeyCode::Char('f'), true) => self.act(Do::Family),
            // From a card that was opened on the map, back to the map.
            (KeyCode::Esc, true) if self.map.on || self.board => self.focus = false,
            (KeyCode::Esc | KeyCode::Char('a'), true) => self.act(Do::Home),
            (KeyCode::Esc, false) => self.search.clear(),
            (KeyCode::Left, _) => self.step(-1),
            (KeyCode::Right, _) => self.step(1),
            (KeyCode::Up, false) => self.step(-(self.columns as isize)),
            (KeyCode::Down, false) => self.step(self.columns as isize),
            (KeyCode::Char('n') | KeyCode::PageDown, false) => self.act(Do::Page(1)),
            (KeyCode::Char('p') | KeyCode::PageUp, false) => self.act(Do::Page(-1)),
            (KeyCode::Enter, false) => {
                if self.selected.is_none() {
                    self.step(0);
                }
                self.focus = self.selected.is_some();
            }
            (KeyCode::Char('v'), true) => {
                if let Some(i) = self.current() {
                    let all = view::views(i);
                    let now = self.form(i);
                    let at = all.iter().position(|f| *f == now).unwrap_or(0);
                    self.act(Do::Show(all[(at + 1) % all.len()]));
                }
            }
            (KeyCode::Char(c @ '1'..='9'), true) => self.act(Do::Answer(c as usize - '1' as usize)),
            (KeyCode::Enter, true) => self.act(Do::Words),
            (KeyCode::Char('d'), true) => self.act(Do::Default),
            (KeyCode::Char('s'), true) => self.act(Do::AskStop),
            (KeyCode::Char('o'), true) => self.act(Do::Folder),
            (KeyCode::Char('w'), true) => self.act(Do::Browser),
            _ => {}
        }
    }

    pub fn event(&mut self, e: &Event) {
        match e {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(*k),
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    self.welcome = false;
                    let at = Position::new(m.column, m.row);
                    let hit = self.hits.iter().rev().find(|(r, _)| r.contains(at));
                    if let Some((_, what)) = hit.cloned() {
                        self.act(what);
                    }
                }
                MouseEventKind::ScrollDown if !self.focus && !self.map.on => self.act(Do::Page(1)),
                MouseEventKind::ScrollUp if !self.focus && !self.map.on => self.act(Do::Page(-1)),
                _ => {}
            },
            _ => {}
        }
    }

    // Drawing

    pub fn draw(&mut self, f: &mut Frame) {
        self.hits.clear();
        self.reading.clear();
        let area = f.area();
        let usual = self.theme;
        if self.asking().is_some() && self.config.questions == Questions::Colour {
            self.theme = usual.asking();
        }
        self.paint(f, area);
        self.theme = usual;
        self.docker.look_at(std::mem::take(&mut self.reading));
    }

    fn paint(&mut self, f: &mut Frame, area: Rect) {
        let t = self.theme;
        f.render_widget(Block::new().style(t.on(t.ground)), area);
        if area.width < 24 || area.height < 8 {
            f.render_widget(Paragraph::new("Make this window larger."), area);
            return;
        }
        if self.welcome {
            let all = Rect::new(2, 1, area.width - 4, area.height - 2);
            return self.draw_welcome(f, all);
        }
        self.header(f, Rect::new(2, 0, area.width - 4, 1));
        let foot = Rect::new(2, area.height - 1, area.width - 4, 1);
        let body = Rect::new(2, 2, area.width - 4, area.height - 4);
        if self.focus && self.current().is_some() {
            if self.family {
                self.draw_family(f, body);
            } else {
                self.close(f, body);
            }
        } else if self.map.on {
            self.draw_map(f, body);
        } else if self.board {
            self.draw_board(f, body);
        } else {
            self.everything(f, body);
        }
        self.footer(f, foot);
    }

    fn header(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let now = job::now();
        put(f, r, 0, Span::from("termi").bold());
        let tabs = [
            (7, " Everything ", Do::Home, !self.map.on && !self.board),
            (20, " Map ", Do::Map, self.map.on),
            (26, " My board ", Do::Board, self.board),
        ];
        for (x, name, what, on) in tabs {
            let style = match (on && !self.focus, t.plain) {
                (true, false) => Style::new().bg(t.text).fg(t.ground),
                (true, true) => Style::new().add_modifier(Modifier::REVERSED),
                _ => Style::new().bg(t.key),
            };
            put(f, r, x, Span::styled(name, style));
            self.hit(r, x, name.len() as u16, what);
        }

        let asks = self
            .items
            .iter()
            .filter(|i| view::state(i, now) == State::Asks)
            .collect::<Vec<_>>();
        let count = self.items.iter().filter(|i| i.running()).count();
        let count = format!("{count} running");
        let mut end = r.width.saturating_sub(count.len() as u16);
        if end > 37 {
            put(f, r, end, Span::from(count).fg(t.muted));
        }
        if let Some(first) = asks.first() {
            let text = match asks.len() {
                1 => " 1 asks you ".to_string(),
                n => format!(" {n} ask you "),
            };
            let w = text.len() as u16;
            end = end.saturating_sub(w + 2);
            let open = Do::Open(first.key.clone());
            if end > 37 {
                put(f, r, end, Span::from(text).bg(t.accent).fg(t.ink));
                self.hit(r, end, w, open);
            }
        }
        if r.width >= 92 {
            put(f, r, 38, Span::from("Find"));
            let hint = "name, port or project";
            let field = if self.search.is_empty() && !self.typing {
                Span::from(format!(" {hint:<27}")).fg(t.muted)
            } else {
                let cursor = if self.typing { "▏" } else { "" };
                Span::from(format!(" {:<27}", format!("{}{cursor}", self.search)))
            };
            put(f, r, 43, field.bg(t.card));
            self.hit(r, 38, 33, Do::Search);
        } else if self.typing || !self.search.is_empty() {
            put(f, r, 37, Span::from(format!("/{}", self.search)));
        }
    }

    fn footer(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        if self
            .note
            .as_ref()
            .is_some_and(|n| n.1.elapsed() > Duration::from_secs(5))
        {
            self.note = None;
        }
        let problem = self
            .problem
            .as_ref()
            .map(|p| format!("The settings file has a mistake. {}", p.replace('\n', " ")));
        if let Some(text) = self.note.as_ref().map(|n| n.0.clone()).or(problem) {
            f.render_widget(Paragraph::new(text), r);
            return;
        }
        let (alive, address) = self.current().map_or((false, false), |i| {
            (i.running(), !i.ports.is_empty() && i.kind != Kind::Database)
        });
        let landed = self.current().is_some_and(|i| !view::places(i).is_empty());
        let related = self
            .current()
            .is_some_and(|i| crate::links::family(&self.items, i).len() > 1);
        let (choices, typing) = self
            .asking()
            .map_or((0, false), |j| (j.choices.len().min(9), j.typing));
        let pin = match self.current().is_some_and(|i| self.pinned(i)) {
            true => "take off my board",
            false => "put on my board",
        };
        let numbers = format!("1 to {choices}");
        let keys: &[(&str, &str, Option<Do>)] = if self.words.is_some() {
            &[
                ("Enter", "send it", Some(Do::SendWords)),
                ("Esc", "not now", None),
            ]
        } else if self.typing {
            &[("Enter", "done", None), ("Esc", "clear", None)]
        } else if self.confirm.is_some() {
            &[
                ("y", "stop it", Some(Do::Stop)),
                ("n", "keep it", Some(Do::Keep)),
            ]
        } else if choices + usize::from(typing) > 0 {
            &[
                (&numbers, "answer", None),
                ("Enter", "type an answer", Some(Do::Words)),
                ("a", "answer later", Some(Do::Home)),
                ("s", "stop", Some(Do::AskStop)),
                ("q", "quit", None),
            ]
        } else if self.focus && self.family {
            &[
                ("← →", "choose", None),
                (
                    "Enter",
                    "open",
                    Some(Do::Open(self.selected.clone().unwrap_or_default())),
                ),
                ("s", "stop all", Some(Do::AskStopAll)),
                ("a", "everything", Some(Do::Home)),
                ("q", "quit", None),
            ]
        } else if self.board && !self.focus {
            &[
                ("arrows", "choose", None),
                ("Enter", "open", None),
                ("a", "everything", Some(Do::Home)),
                ("m", "map", Some(Do::Map)),
                ("q", "quit", None),
            ]
        } else if self.map.on && !self.focus {
            &[
                ("← →", "change what stands out", None),
                ("↑ ↓", "choose", None),
                ("Enter", "open", None),
                ("a", "everything", Some(Do::Home)),
                ("q", "quit", None),
            ]
        } else if self.focus {
            &[
                ("a", "everything", Some(Do::Home)),
                ("← →", "next", None),
                ("v", "change view", None),
                ("s", "stop", Some(Do::AskStop)),
                ("f", "family", Some(Do::Family)),
                (
                    "o",
                    if landed {
                        "show the file"
                    } else {
                        "open folder"
                    },
                    Some(Do::Folder),
                ),
                ("w", "open in browser", Some(Do::Browser)),
                ("p", pin, Some(Do::Pin)),
                ("q", "quit", None),
            ]
        } else {
            &[
                ("arrows", "choose", None),
                ("Enter", "open", None),
                ("/", "find", Some(Do::Search)),
                ("m", "map", Some(Do::Map)),
                ("b", "my board", Some(Do::Board)),
                ("u", "start again", Some(Do::StartAgain)),
                ("n", "next page", Some(Do::Page(1))),
                ("q", "quit", None),
            ]
        };
        let mut x = 0;
        for (key, what, hit) in keys {
            let w = (key.chars().count() + what.len() + 3) as u16;
            let alone = *what == "family" && !related;
            let useless = alone
                || (*what == "start again" && self.undo.is_empty())
                || (*what == "answer" && choices == 0)
                || (*what == "type an answer" && !typing)
                || (*what == "stop" && !alive)
                || (*what == "open in browser" && !address);
            if useless {
                continue;
            }
            if x + w > r.width {
                break;
            }
            let k = Span::from(format!(" {key} ")).bg(t.key);
            let kw = k.width() as u16;
            put(f, r, x, k);
            put(f, r, x + kw + 1, Span::from(*what).fg(t.muted));
            if let Some(h) = hit {
                self.hit(r, x, w, h.clone());
            }
            x += w + 2;
        }
    }

    fn hit(&mut self, r: Rect, x: u16, w: u16, what: Do) {
        self.hits.push((Rect::new(r.x + x, r.y, w, 1), what));
    }

    fn everything(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let n = self.shown().len();
        if n == 0 {
            return self.nothing(f, r);
        }
        if t.plain {
            return self.draw_list(f, r);
        }
        let columns = ((r.width + GAP) / (CARD_W + GAP)).max(1);
        let rows = ((r.height + GAP) / (CARD_H + GAP)).max(1);
        let w = (r.width + GAP) / columns - GAP;
        let h = ((r.height + GAP) / rows - GAP).min(CARD_H + 7);
        self.columns = columns as usize;
        self.per_page = (columns * rows) as usize;
        let page = self.index().unwrap_or(0) / self.per_page;
        let start = page * self.per_page;
        let cards: Vec<Item> = self
            .shown()
            .into_iter()
            .skip(start)
            .take(self.per_page)
            .cloned()
            .collect();
        for (at, i) in cards.iter().enumerate() {
            let (c, l) = (at as u16 % columns, at as u16 / columns);
            let area = Rect::new(r.x + c * (w + GAP), r.y + l * (h + GAP), w, h);
            self.card(f, area, i);
            self.hits.push((area, Do::Open(i.key.clone())));
        }
        let pages = n.div_ceil(self.per_page);
        if pages > 1 {
            let text = format!("Page {} of {pages}", page + 1);
            let y = r.y + r.height + 1;
            let x = (r.x + r.width).saturating_sub(text.len() as u16);
            if x > r.x + 60 {
                let area = Rect::new(x, y, text.len() as u16, 1);
                f.render_widget(Span::from(text).fg(t.muted), area);
            }
        }
    }

    fn nothing(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let lines = if !self.ready {
            vec![Line::from("Looking for what is running.")]
        } else if !self.search.is_empty() {
            vec![
                Line::from("Nothing running matches that."),
                Line::from("Press Esc to clear the search.").fg(t.muted),
            ]
        } else {
            let words = vec![
                Line::from("Nothing is running.").bold(),
                Line::from("Leave this open and it wakes when something starts.").fg(t.muted),
                Line::default(),
                Line::from(vec![
                    Span::from("Or start something in another window: ").fg(t.muted),
                    Span::from("termi run npm start").bold(),
                ]),
            ];
            return self.draw_face(f, r, true, words);
        };
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), r);
    }

    fn badge(&self, i: &Item, now: u64) -> Span<'static> {
        const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let t = self.theme;
        if self.stopping.contains_key(&i.key) {
            return Span::from("Stopping").fg(t.muted);
        }
        let st = view::state(i, now);
        match st {
            State::Working if !t.plain => {
                Span::from(SPIN[self.frame as usize % SPIN.len()]).fg(t.accent)
            }
            State::Running if !t.plain => Span::from("●"),
            State::Done if !t.plain => Span::from("✓").fg(t.muted),
            State::Planned if i.plan.as_ref().is_some_and(plans::Plan::trouble) => {
                Span::from(" Look at it ").bg(t.accent).fg(t.ink)
            }
            _ if st.calls() => Span::from(format!(" {} ", st.word()))
                .bg(t.accent)
                .fg(t.ink),
            _ => Span::from(st.word()).fg(t.muted),
        }
    }

    fn card(&mut self, f: &mut Frame, r: Rect, i: &Item) {
        let t = self.theme;
        let now = job::now();
        let chosen = self.selected.as_deref() == Some(i.key.as_str());
        f.render_widget(
            Block::new().style(t.on(if chosen { t.key } else { t.card })),
            r,
        );
        let roomy = r.height >= 12;
        let pad = u16::from(roomy);
        let inner = Rect::new(r.x + 2, r.y + pad, r.width - 4, r.height - 2 * pad);
        let badge = self.badge(i, now);
        let w = (inner.width as usize).saturating_sub(badge.width() + 1);
        let mark = if chosen && t.plain { "> " } else { "" };
        put(
            f,
            inner,
            0,
            Span::from(cut(&format!("{mark}{}", i.name), w)).bold(),
        );
        put(f, inner, inner.width - badge.width() as u16, badge);
        let group = i.project.clone().unwrap_or_else(|| {
            i.folder
                .as_deref()
                .map_or_else(|| "No project".into(), view::tidy_path)
        });
        let group = match &i.purpose {
            Some(p) => format!("{p}, {group}"),
            None => group,
        };
        let line = |y: u16| Rect::new(inner.x, inner.y + y, inner.width, 1);
        put(
            f,
            line(1),
            0,
            Span::from(cut(&group, inner.width as usize)).fg(t.muted),
        );
        let bottom = inner.height - 1;
        let gap = 1 + pad;
        if bottom > gap + 1 {
            let area = Rect::new(
                inner.x,
                inner.y + gap + 1,
                inner.width,
                bottom - gap - 1 - pad,
            );
            self.picture(f, area, i, now);
        }
        let side = view::side(i, now);
        let what = cut(
            &format!("{}, by {}", i.kind.words(), i.by),
            (inner.width as usize).saturating_sub(side.len() + 1),
        );
        let over = matches!(
            view::state(i, now),
            State::Done | State::Warned | State::Ended
        );
        let what = match view::places(i).first().filter(|_| over) {
            Some(p) => {
                let w = (inner.width as usize).saturating_sub(side.len() + 10);
                let seen = i.job.as_ref().is_some_and(|j| j.watched);
                let word = if seen { "Wrote to" } else { "Saved in" };
                format!("{word} {}", cut_start(&view::tidy_path(view::place(p)), w))
            }
            None if i.by == "Not known" => i.kind.words().to_string(),
            None => what,
        };
        put(f, line(bottom), 0, Span::from(what).fg(t.muted));
        put(
            f,
            line(bottom),
            inner.width - side.len() as u16,
            Span::from(side),
        );
    }

    /// Draws an item in its form and returns how to read it.
    fn picture(&mut self, f: &mut Frame, r: Rect, i: &Item, now: u64) -> String {
        let form = self.form(i);
        if form == Form::Log {
            if let Some(c) = &i.container {
                self.reading.insert(c.id.clone());
            }
            return self.log(f, r, i);
        }
        if form == Form::Screen {
            let rows = i.job.as_ref().map_or(&[][..], |j| &j.signs.screen);
            let lines: Vec<Line> = rows
                .iter()
                .map(|l| Line::from(cut(l, r.width as usize)))
                .collect();
            f.render_widget(Paragraph::new(lines), r);
            return "This is its real screen, from the top left.".into();
        }
        let history: Vec<f32> = self
            .history
            .get(&i.key)
            .map(|h| h.iter().copied().collect())
            .unwrap_or_default();
        let mut facts = view::facts(i, &history, now);
        if !self.config.movement {
            // Each recent ring keeps its place instead of travelling.
            facts.bursts.retain(|age| *age < 10.0);
            for (n, age) in facts.bursts.iter_mut().rev().enumerate() {
                *age = 2.0 + n as f64 * 2.0;
            }
        }
        let mut g = Grid::new(r.width as usize, r.height as usize);
        let broken = matches!(view::state(i, now), State::Failed | State::Restarts);
        let mut note = if broken && i.container.is_some() {
            // There is no activity to draw, so the container itself is the picture.
            forms::draw_crate(&mut g);
            String::new()
        } else {
            forms::draw(form, &mut g, &facts, self.frame)
        };
        // The results are the news, so nothing is drawn over them.
        let mood = view::mood(i, now).filter(|_| form != Form::Stars);
        if let Some(mut m) = mood {
            if !self.config.movement || !self.config.celebrate {
                if let forms::Mood::Done(_, age) = &mut m {
                    *age = 99.0;
                }
            }
            forms::apply(&m, &mut g, self.frame);
            note = m.note().into();
        }
        self.dots(f, r, &g);
        note
    }

    fn dots(&self, f: &mut Frame, r: Rect, g: &Grid) {
        let t = self.theme;
        let buf = f.buffer_mut();
        for y in 0..g.rows() {
            for x in 0..g.cols() {
                let c = if t.plain {
                    g.plain_cell(x, y)
                } else {
                    g.cell(x, y)
                };
                if c.ch != ' ' {
                    let mut style = Style::new().fg(t.level(c.level));
                    if t.bold {
                        style = style.add_modifier(Modifier::BOLD);
                    }
                    buf[(r.x + x as u16, r.y + y as u16)]
                        .set_char(c.ch)
                        .set_style(style);
                }
            }
        }
    }

    fn log(&self, f: &mut Frame, r: Rect, i: &Item) -> String {
        let t = self.theme;
        if let Some(p) = &i.plan {
            let now = job::now();
            let from = p.past.len().saturating_sub(r.height as usize);
            let mut lines: Vec<Line> = p.past[from..]
                .iter()
                .map(|x| {
                    let line = Line::from(cut(&x.line(now), r.width as usize));
                    match x.run {
                        plans::Run::Good => line,
                        _ => line.fg(t.accent),
                    }
                })
                .collect();
            if lines.is_empty() {
                lines.push(Line::from("No run has been seen yet."));
                if !p.followed {
                    let text = "Put termi run in front of its command to see them here.";
                    lines.push(Line::from(text).fg(t.muted));
                }
            }
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), r);
            return "One line for each run, the latest last.".into();
        }
        let tail = match (&i.job, &i.container) {
            (Some(j), _) => &j.tail,
            (_, Some(Container { log: Some(l), .. })) => l,
            (_, Some(_)) => {
                f.render_widget(
                    Paragraph::new("Asking Docker for its output.").fg(t.muted),
                    r,
                );
                return String::new();
            }
            _ => {
                let text = vec![
                    Line::from("Its output goes to another window, so termi can’t read it."),
                    Line::default(),
                    Line::from("Next time, start it with").fg(t.muted),
                    Line::from("termi run, then the command").bold(),
                ];
                f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), r);
                return "Output not available.".into();
            }
        };
        let from = tail.len().saturating_sub(r.height as usize);
        let lines: Vec<Line> = tail[from..]
            .iter()
            .map(|l| Line::from(cut(l, r.width as usize)))
            .collect();
        f.render_widget(Paragraph::new(lines), r);
        if view::state(i, job::now()) == State::Failed {
            "The last lines it printed.".into()
        } else {
            "Latest output.".into()
        }
    }

    fn close(&mut self, f: &mut Frame, r: Rect) {
        let t = self.theme;
        let now = job::now();
        let Some(i) = self.current().cloned() else {
            return;
        };
        let wide = r.width >= 86;
        let left = if wide {
            Rect::new(r.x, r.y, (r.width - 1) * 62 / 100, r.height)
        } else {
            Rect::new(
                r.x,
                r.y,
                r.width,
                (r.height * 55 / 100).max(6).min(r.height),
            )
        };
        f.render_widget(Block::new().style(t.on(t.card)), left);
        let pad = u16::from(left.height >= 14);
        let inner = Rect::new(
            left.x + 3,
            left.y + pad,
            left.width - 6,
            left.height - 2 * pad,
        );
        let form = self.form(&i);
        put(f, inner, 0, Span::from(view::caption(&i, form)).bold());
        let word = if self.stopping.contains_key(&i.key) {
            Span::from("Stopping").fg(t.muted)
        } else {
            let st = view::state(&i, now);
            let hot = st.calls() || st == State::Working;
            Span::from(st.word()).fg(if hot { t.accent } else { t.muted })
        };
        put(f, inner, inner.width - word.width() as u16, word);
        let gap = 1 + pad;
        if inner.height > gap * 2 + 1 {
            let area = Rect::new(inner.x, inner.y + gap, inner.width, inner.height - 2 * gap);
            let note = self.picture(f, area, &i, now);
            let line = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
            put(
                f,
                line,
                0,
                Span::from(cut(&note, inner.width as usize)).fg(t.muted),
            );
        }
        let right = if wide {
            let x = left.x + left.width + 2;
            Rect::new(x, r.y + 1, (r.x + r.width).saturating_sub(x), r.height - 1)
        } else {
            let y = left.y + left.height;
            Rect::new(r.x + 1, y, r.width - 2, (r.y + r.height).saturating_sub(y))
        };
        self.about(f, right, &i, form, now, wide);
    }

    fn about(&mut self, f: &mut Frame, r: Rect, i: &Item, form: Form, now: u64, wide: bool) {
        let t = self.theme;
        let mut at = Down { r, y: 0 };
        at.text(f, Line::from(i.name.clone()).bold());
        at.text(f, Line::from(view::say(i, now)));
        at.y += 1;
        if let Some(c) = self.confirm.as_ref().filter(|c| c.key == i.key) {
            let others = i.members.len().saturating_sub(1);
            let mut text = if c.force {
                format!(
                    "{} did not stop when asked. Force it to stop? It cannot save its work first.",
                    i.name
                )
            } else {
                format!("Stop {}?", i.name)
            };
            if others > 0 {
                let s = if others == 1 { "" } else { "es" };
                text += &format!(" Its {others} helper process{s} will stop too.");
            }
            if let (Some(p), false) = (i.ports.first(), c.force) {
                text += &format!(" localhost:{} will stop answering.", p.number);
            }
            if i.container.is_some() {
                text += " It stays in Docker, and u on the main screen starts it again.";
            }
            at.text(f, Line::from(text).bold());
            at.y += 1;
            if let Some(row) = at.row() {
                put(f, row, 0, Span::from(" Stop it ").bg(t.accent).fg(t.ink));
                put(f, row, 11, Span::from(" Keep it ").bg(t.key));
                self.hit(row, 0, 9, Do::Stop);
                self.hit(row, 11, 9, Do::Keep);
            }
            return;
        }
        if let Some(j) = self.asking().cloned() {
            return self.choices(f, at, &j);
        }
        if wide {
            let head = if view::unknown(i) {
                "You can teach termi how to show it"
            } else {
                "Show as"
            };
            at.text(f, Line::from(head).fg(t.muted));
            for v in view::views(i) {
                let Some(row) = at.row() else { return };
                let on = v == form;
                let mark = if on && t.plain { ">" } else { " " };
                let text = cut(
                    &format!("{mark}{:<9}{}", v.name(), v.about()),
                    row.width as usize,
                );
                let style = if on { t.on(t.key).bold() } else { Style::new() };
                f.render_widget(
                    Span::styled(format!("{text:<w$}", w = row.width as usize), style),
                    row,
                );
                self.hit(row, 0, row.width, Do::Show(v));
            }
            at.y += 1;
        }
        for (k, v) in view::details(i, now) {
            let Some(row) = at.row() else { return };
            put(f, row, 0, Span::from(k).fg(t.muted));
            let w = (row.width as usize).saturating_sub(14);
            put(f, row, 14, Span::from(cut_start(&v, w)));
        }
    }
}

impl App {
    /// The answers to a question, each with the key that gives it.
    fn choices(&mut self, f: &mut Frame, mut at: Down, j: &job::Job) {
        let t = self.theme;
        let question = j.question.clone().unwrap_or_default();
        at.text(f, Line::from(question).bold());
        at.y += 1;
        for (n, name) in j.choices.iter().enumerate().take(9) {
            let Some(row) = at.row() else { return };
            let w = row.width as usize;
            let text = cut(&format!(" {}  {name}", n + 1), w);
            put(
                f,
                row,
                0,
                Span::from(format!("{text:<w$}")).bg(t.key).bold(),
            );
            self.hit(row, 0, row.width, Do::Answer(n));
            // Space between the answers, while there is room for all of them.
            if at.r.height > at.y + 2 * (j.choices.len() - n) as u16 {
                at.y += 1;
            }
        }
        if j.choices.len() > 9 {
            at.text(
                f,
                Line::from("There are more in its own window.").fg(t.muted),
            );
        }
        if j.typing {
            let Some(row) = at.row() else { return };
            let w = row.width as usize;
            let text = match &self.words {
                Some((_, s)) => format!(" {}▏", cut_start(s, w.saturating_sub(2))),
                None => " Enter  Type an answer".into(),
            };
            put(f, row, 0, Span::from(format!("{text:<w$}")).bg(t.key));
            self.hit(row, 0, row.width, Do::Words);
            if self.words.is_none() && j.choices.is_empty() {
                at.y += u16::from(at.r.height > at.y + 5);
                let Some(row) = at.row() else { return };
                let text = " d  Leave it as it is, and go on";
                put(f, row, 0, Span::from(format!("{text:<w$}")).bg(t.key));
                self.hit(row, 0, row.width, Do::Default);
            }
        }
        at.y += 1;
        let how = "Your answer is typed into the program for you.";
        at.text(f, Line::from(how).fg(t.muted));
    }
}

/// Places text from the top down until the space is used up.
struct Down {
    r: Rect,
    y: u16,
}

impl Down {
    fn row(&mut self) -> Option<Rect> {
        let r = (self.y < self.r.height)
            .then(|| Rect::new(self.r.x, self.r.y + self.y, self.r.width, 1));
        self.y += 1;
        r
    }

    fn text(&mut self, f: &mut Frame, line: Line) {
        let p = Paragraph::new(line).wrap(Wrap { trim: true });
        let need = p.line_count(self.r.width) as u16;
        let h = need.min(self.r.height.saturating_sub(self.y));
        if h > 0 {
            f.render_widget(p, Rect::new(self.r.x, self.r.y + self.y, self.r.width, h));
        }
        self.y += need;
    }
}

fn put(f: &mut Frame, r: Rect, x: u16, s: Span) {
    if x < r.width && r.height > 0 {
        let w = (s.width() as u16).min(r.width - x);
        f.render_widget(s, Rect::new(r.x + x, r.y, w, 1));
    }
}

fn cut(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    let mut out: String = s.chars().take(w.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Keeps the end, which is the part of a path that matters.
fn cut_start(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w {
        return s.to_string();
    }
    let end: String = s.chars().skip(n - w.saturating_sub(1)).collect();
    format!("…{end}")
}

fn watch_processes(docker: Watcher) -> Receiver<Vec<Item>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let plans = plans::Watcher::start();
        let mut scanner = Scanner::default();
        let mut outputs = Outputs::default();
        let mut wait = Duration::from_millis(250);
        loop {
            let mut items = scanner.scan();
            scanner.find_watched(&mut items);
            outputs.read(&mut items);
            procs::add_containers(&mut items, docker.found(), job::now());
            procs::add_plans(&mut items, plans.found(), job::now());
            if tx.send(items).is_err() {
                break;
            }
            // CPU use needs two readings, so the second one comes quickly.
            thread::sleep(wait);
            wait = Duration::from_secs(1);
        }
    });
    rx
}

fn settings_changed_at() -> Option<SystemTime> {
    std::fs::metadata(Config::path()).ok()?.modified().ok()
}

/// Whether nobody has opened termi here before.
fn first_time() -> bool {
    let mark = crate::config::state_dir().join("welcomed");
    if mark.exists() {
        return false;
    }
    // Without a place to remember it, a greeting each time would only be in the way.
    job::make_dir().is_ok() && std::fs::write(mark, "").is_ok()
}

/// Shows the screen until the user leaves.
pub fn show() -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    let _ = execute!(io::stdout(), EnableMouseCapture, EnableFocusChange);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableFocusChange);
        before(p);
    }));
    let result = watch(&mut terminal);
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableFocusChange);
    ratatui::restore();
    result
}

fn watch(terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
    let mut app = App::new(Config::load());
    let mut settings = settings_changed_at();
    let mut checked = Instant::now();
    app.docker = Watcher::start();
    app.welcome = first_time();
    app.before = watch::before(job::now());
    job::tidy();
    if app.config.start == Start::Board && !app.config.board.tiles.is_empty() {
        app.show_board();
    }
    let found = watch_processes(app.docker.clone());
    let opened = Instant::now();
    let mut seen = true;
    let mut last = opened;
    let mut dirty = true;
    while !app.quit {
        if dirty {
            terminal.draw(|f| app.draw(f))?;
            dirty = false;
        }
        // Out of sight, one picture a second is enough.
        let pace = if seen && app.config.movement {
            FRAME
        } else {
            Duration::from_secs(1)
        };
        if event::poll(pace.saturating_sub(last.elapsed()))? {
            let e = event::read()?;
            match e {
                Event::FocusGained => seen = true,
                Event::FocusLost => seen = false,
                _ => app.event(&e),
            }
            dirty = true;
        }
        if last.elapsed() >= pace {
            last = Instant::now();
            if app.config.movement {
                app.frame += 1.0;
            }
            dirty = true;
        }
        app.hear();
        if let Some(text) = app.docker.problem() {
            app.stopping.clear();
            app.say(text);
        }
        while let Ok(items) = found.try_recv() {
            app.update(items);
            if opened.elapsed() > Duration::from_secs(10) {
                // It ends where the screen began, so it is of no use to what shows up later.
                app.before.clear();
            }
            dirty = true;
        }
        if checked.elapsed() > Duration::from_secs(1) {
            checked = Instant::now();
            let at = settings_changed_at();
            if at != settings {
                settings = at;
                match Config::load() {
                    Ok(c) => {
                        app.theme = Theme::new(&c);
                        app.config = c;
                        app.problem = None;
                    }
                    Err(e) => app.problem = Some(e),
                }
                dirty = true;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{forms::Progress, job::Job, view::tests::item};
    use ratatui::{backend::TestBackend, Terminal};

    fn app(n: usize) -> App {
        let mut a = App::new(Ok(Config::default()));
        // Never write the settings of whoever runs the tests.
        a.problem = Some("test".into());
        a.update(
            (0..n)
                .map(|k| {
                    let mut i = item((k == 0).then(|| Job {
                        started: job::now() - 60,
                        last_output: job::now(),
                        progress: Some(Progress::Count {
                            done: 40.0,
                            total: 90.0,
                            unit: "packages".into(),
                        }),
                        ..Job::default()
                    }));
                    i.key = k.to_string();
                    i.name = format!("thing {k}");
                    i
                })
                .collect(),
        );
        a
    }

    #[test]
    fn a_new_screen_goes_on_from_what_was_seen_before() {
        let mut a = App::new(Ok(Config::default()));
        a.before.insert("k".into(), vec![0.5; 3]);
        let mut i = item(None);
        (i.key, i.cpu) = ("k".into(), 100.0);
        a.update(vec![i.clone()]);
        assert_eq!(a.history["k"], [0.5; 3]);
        a.update(vec![i]);
        assert_eq!(a.history["k"], [0.5, 0.5, 0.5, 1.0]);
    }

    fn text(a: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        t.backend().to_string()
    }

    fn press(a: &mut App, code: KeyCode) {
        a.event(&Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    #[test]
    fn it_draws_at_every_window_size() {
        for w in (1..220).step_by(13) {
            for h in (1..70).step_by(5) {
                for n in [0, 1, 30] {
                    let mut a = app(n);
                    text(&mut a, w, h);
                    press(&mut a, KeyCode::Enter);
                    text(&mut a, w, h);
                    press(&mut a, KeyCode::Char('s'));
                    text(&mut a, w, h);
                }
            }
        }
    }

    #[test]
    fn pages_wrap_around() {
        let mut a = app(10);
        assert!(text(&mut a, 132, 40).contains("Page 1 of 2"));
        press(&mut a, KeyCode::Char('n'));
        assert!(text(&mut a, 132, 40).contains("thing 9"));
        press(&mut a, KeyCode::Char('n'));
        assert!(text(&mut a, 132, 40).contains("thing 0"));
    }

    #[test]
    fn a_click_opens_a_card_and_v_changes_its_view() {
        let mut a = app(3);
        text(&mut a, 132, 40);
        a.event(&Event::Mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 6,
            modifiers: KeyModifiers::NONE,
        }));
        assert!(text(&mut a, 132, 40).contains("40 of 90 packages"));
        press(&mut a, KeyCode::Char('v'));
        assert!(text(&mut a, 132, 40).contains("from the centre out"));
    }

    #[test]
    fn containers_have_cards_logs_and_a_clear_stop_question() {
        let mut a = app(0);
        let mut c = crate::containers::tests::listed("running", "Up 2 hours").unwrap();
        c.log = Some(vec!["ready for connections".into()]);
        let mut items = Vec::new();
        procs::add_containers(&mut items, vec![c], job::now());
        a.update(items);
        let grid = text(&mut a, 132, 40);
        assert!(grid.contains("shop") && grid.contains("Database, by Docker"));
        assert!(grid.contains("1 running"));
        press(&mut a, KeyCode::Enter);
        for _ in 0..5 {
            press(&mut a, KeyCode::Char('v'));
        }
        assert!(text(&mut a, 132, 40).contains("ready for connections"));
        assert!(a.docker.look_at_now().contains("abc123"));
        press(&mut a, KeyCode::Char('s'));
        assert!(text(&mut a, 132, 40).contains("stays"));
    }

    fn asking(choices: &[&str], typing: bool, secret: bool) -> App {
        let mut a = app(0);
        a.update(vec![item(Some(Job {
            started: job::now() - 60,
            last_output: job::now() - 30,
            question: Some("Which template?".into()),
            choices: choices.iter().map(|c| c.to_string()).collect(),
            typing,
            secret,
            listens: true,
            asked: 7,
            ..Job::default()
        }))]);
        press(&mut a, KeyCode::Enter);
        a
    }

    #[test]
    fn a_question_is_answered_with_one_key() {
        let mut a = asking(&["Plain", "React"], false, false);
        let shown = text(&mut a, 132, 40);
        assert!(shown.contains("2  React"));
        assert!(!shown.contains("Type an answer"));
        press(&mut a, KeyCode::Char('9'));
        assert!(a.sent.is_none());
        press(&mut a, KeyCode::Char('2'));
        assert_eq!(a.sent.as_ref().unwrap().1, 7);
        // A second press must not answer again.
        assert!(a.asking().is_none());
    }

    #[test]
    fn words_can_be_typed_without_triggering_keys() {
        let mut a = asking(&[], true, false);
        press(&mut a, KeyCode::Enter);
        // Return again sends nothing, so holding it down is harmless.
        press(&mut a, KeyCode::Enter);
        assert!(a.sent.is_none() && a.words.is_some());
        for c in "quit".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        assert!(!a.quit);
        assert!(text(&mut a, 132, 40).contains("quit▏"));
        press(&mut a, KeyCode::Esc);
        assert!(a.words.is_none() && a.sent.is_none());
    }

    #[test]
    fn a_password_is_left_to_its_own_window() {
        let mut a = asking(&[], false, true);
        assert!(a.asking().is_none());
        assert!(text(&mut a, 132, 40).contains("never takes passwords"));
    }

    #[test]
    fn the_board_keeps_programs_in_place() {
        let mut a = app(6);
        press(&mut a, KeyCode::Char('b'));
        assert!(text(&mut a, 132, 42).contains("Your board is empty"));
        for n in 0..5 {
            a.act(Do::Home);
            a.act(Do::Open(n.to_string()));
            press(&mut a, KeyCode::Char('p'));
        }
        assert_eq!(a.config.board.tiles.len(), 4);
        press(&mut a, KeyCode::Char('b'));
        for (w, h) in [(24, 8), (60, 20), (132, 42)] {
            text(&mut a, w, h);
        }
        assert_eq!(a.selected.as_deref(), Some("0"));
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.selected.as_deref(), Some("1"));
        // A drawing chosen here belongs to this place only.
        press(&mut a, KeyCode::Char('v'));
        assert!(a.config.board.tiles[1].view.is_some() && a.config.views.is_empty());
        // Anything else learns it for its kind, as always.
        a.act(Do::Open("5".into()));
        press(&mut a, KeyCode::Char('v'));
        assert_eq!(a.config.views.len(), 1);
        press(&mut a, KeyCode::Esc);
        a.selected = Some("1".into());
        for (code, to) in [
            (KeyCode::Down, "3"),
            (KeyCode::Down, "3"),
            (KeyCode::Up, "1"),
            (KeyCode::Up, "1"),
        ] {
            press(&mut a, code);
            assert_eq!(a.selected.as_deref(), Some(to));
        }
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('p'));
        press(&mut a, KeyCode::Esc);
        assert!(a.board && a.config.board.tiles.len() == 3);
        let rest = a.items.split_off(2);
        a.update(rest);
        assert!(text(&mut a, 132, 42).contains("Not running now."));
        press(&mut a, KeyCode::Char('/'));
        assert!(a.typing && !a.board);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('b'));
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
    }

    #[test]
    fn stopping_without_a_question_never_forces() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let mut system = sysinfo::System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let p = system.process(sysinfo::Pid::from_u32(child.id())).unwrap();
        let mut a = app(1);
        a.config.confirm = false;
        a.items[0].members = vec![(child.id(), p.start_time())];
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('s'));
        assert!(a.confirm.is_none() && !child.wait().unwrap().success());
        let long_ago = Instant::now().checked_sub(Duration::from_secs(9)).unwrap();
        a.stopping.insert("0".into(), long_ago);
        press(&mut a, KeyCode::Char('s'));
        assert!(a.confirm.is_some_and(|c| c.force));
    }

    #[test]
    fn the_map_lists_what_stands_out() {
        let mut a = app(30);
        for (n, i) in a.items.iter_mut().enumerate() {
            i.project = Some(["shop", "docs", "notes"][n % 3].into());
            i.cpu = 0.0;
        }
        a.items[4].cpu = 90.0;
        press(&mut a, KeyCode::Char('m'));
        for (w, h) in [(24, 8), (60, 20), (132, 42), (220, 70)] {
            text(&mut a, w, h);
        }
        let map = text(&mut a, 132, 42);
        assert!(
            map.contains("All is well") && map.contains("shop 10"),
            "{map}"
        );
        press(&mut a, KeyCode::Right);
        assert!(text(&mut a, 132, 42).contains("thing 4"));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.selected.as_deref(), Some("4"));
        press(&mut a, KeyCode::Esc);
        assert!(a.map.on && !a.focus);
        press(&mut a, KeyCode::Esc);
        assert!(!a.map.on);
    }

    #[test]
    fn a_family_stops_only_after_a_yes() {
        let mut a = app(11);
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('f'));
        for (w, h) in [(24, 8), (60, 20), (132, 42)] {
            text(&mut a, w, h);
        }
        assert!(text(&mut a, 132, 42).contains("3 more parts"));
        press(&mut a, KeyCode::Right);
        assert_eq!(a.selected.as_deref(), Some("1"));
        press(&mut a, KeyCode::Char('s'));
        assert!(text(&mut a, 132, 42).contains("Stop all 11 of these?"));
        press(&mut a, KeyCode::Char('n'));
        assert!(a.confirm.is_none() && a.stopping.is_empty());
    }

    #[test]
    fn a_question_that_is_out_of_sight_is_gone() {
        for leave in [
            Do::Map,
            Do::Search,
            Do::Home,
            Do::Family,
            Do::Open("2".into()),
            Do::Part("2".into()),
        ] {
            let mut a = app(4);
            press(&mut a, KeyCode::Enter);
            press(&mut a, KeyCode::Char('f'));
            press(&mut a, KeyCode::Char('s'));
            assert!(a.confirm.is_some());
            a.act(leave.clone());
            press(&mut a, KeyCode::Enter);
            assert!(a.confirm.is_none() && a.stopping.is_empty(), "{leave:?}");
        }
    }

    #[test]
    fn yes_stops_the_family_and_nobody_else() {
        let mut children: Vec<_> = (0..4)
            .map(|_| Command::new("sleep").arg("30").spawn().unwrap())
            .collect();
        let mut system = sysinfo::System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let mut a = app(4);
        for (c, i) in children.iter().zip(&mut a.items) {
            let p = system.process(sysinfo::Pid::from_u32(c.id())).unwrap();
            i.members = vec![(c.id(), p.start_time())];
        }
        // One belongs elsewhere, and one is an editor.
        a.items[2].root = Some("/elsewhere/shop".into());
        a.items[3].kind = Kind::Editor;
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('f'));
        press(&mut a, KeyCode::Char('s'));
        let asked = text(&mut a, 132, 42);
        assert!(asked.contains("thing 0, thing 1") && asked.contains("Editors stay open"));
        press(&mut a, KeyCode::Char('y'));
        for c in &mut children[..2] {
            assert!(!c.wait().unwrap().success());
        }
        for c in &mut children[2..] {
            assert!(c.try_wait().unwrap().is_none());
            c.kill().unwrap();
            c.wait().unwrap();
        }
    }

    #[test]
    fn a_plain_terminal_gets_a_list() {
        let mut a = app(4);
        a.theme.plain = true;
        let list = text(&mut a, 100, 30);
        assert!(
            list.contains("[WORKING]") && list.contains("[######--------]"),
            "{list}"
        );
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected.as_deref(), Some("1"));
    }

    #[test]
    fn stop_always_asks_first() {
        let mut a = app(2);
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('s'));
        assert!(text(&mut a, 132, 40).contains("Stop thing 0?"));
        assert!(a.stopping.is_empty());
        press(&mut a, KeyCode::Char('n'));
        assert!(a.confirm.is_none() && a.stopping.is_empty());
    }

    #[test]
    fn search_narrows_the_grid() {
        let mut a = app(12);
        for c in ['/', '1', '1'] {
            press(&mut a, KeyCode::Char(c));
        }
        let shown = text(&mut a, 132, 40);
        assert!(shown.contains("thing 11") && !shown.contains("thing 2"));
        press(&mut a, KeyCode::Enter);
        assert!(a.focus);
    }

    #[test]
    fn leaving_the_view_of_something_that_ended_is_explained() {
        let mut a = app(1);
        press(&mut a, KeyCode::Enter);
        a.update(Vec::new());
        assert!(!a.focus);
        assert!(text(&mut a, 132, 40).contains("thing 0 has ended."));
    }
}
