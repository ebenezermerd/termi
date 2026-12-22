//! `termi run`: starts a command, passes everything through and records how it goes.

use crate::{
    job::{self, Job, TAIL},
    known::{self, Kind},
    landed::{self, Trail},
    notify, procs,
    progress::{self, Lines, Output},
    question::{self, Answer, Question, Reply},
};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use signal_hook::{consts::signal, iterator::Signals};
use std::{
    io::{self, IsTerminal, Read, Write},
    num::NonZeroU16,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    panic::{catch_unwind, set_hook, take_hook, AssertUnwindSafe},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

enum Event {
    Output(usize, Vec<u8>),
    Answered,
    Size(u16, u16),
    Answer(question::Asked),
    By(String),
    Exit(i32),
}

/// The way to type into the command.
struct Keyboard {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    terminal: OwnedFd,
}

impl Keyboard {
    fn press(&self, keys: &str) -> Result<(), String> {
        let mut w = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        w.write_all(keys.as_bytes())
            .and_then(|()| w.flush())
            .map_err(|e| format!("The answer could not be typed: {e}"))
    }

    /// Whether the command reads whole lines, and whether typing is hidden.
    fn mode(&self) -> (bool, bool) {
        // SAFETY: an all zero termios is valid, and the descriptor is open.
        let flags = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(self.terminal.as_raw_fd(), &mut t) != 0 {
                return (false, false);
            }
            t.c_lflag
        };
        let lines = flags & libc::ICANON != 0;
        (lines, lines && flags & libc::ECHO == 0)
    }
}

/// An answer on its way. Each step waits until the screen shows the last one.
struct Sending {
    step: Step,
    since: Instant,
    reply: Sender<Result<(), String>>,
}

enum Step {
    /// The arrow keys were pressed. Return follows once this choice is pointed at.
    Point(String),
    /// The words were typed. Return follows if the question still stands where it stood.
    Return { stem: String, place: Place },
}

/// How often a question is on the screen, and how far the cursor is below the last one.
type Place = Option<(usize, usize)>;

/// Runs something that reads the screen. A mistake in it must never stop the user's command,
/// and its message would land in the middle of the command's own output.
fn guarded<T>(act: impl FnOnce() -> T) -> Option<T> {
    let loud = take_hook();
    set_hook(Box::new(|_| {}));
    let result = catch_unwind(AssertUnwindSafe(act)).ok();
    set_hook(loud);
    result
}

/// Output after this much silence is a new burst of work.
const SILENCE: Duration = Duration::from_secs(2);

fn enters_full_screen(data: &[u8]) -> bool {
    data.windows(8).any(|w| w == b"\x1b[?1049h")
}

/// Test tools wipe the window before they run everything again.
fn clears_screen(data: &[u8]) -> bool {
    data.windows(4).any(|w| w == b"\x1b[2J" || w == b"\x1b[3J")
        || data.windows(2).any(|w| w == b"\x1bc")
}

struct Recorder {
    job: Job,
    lines: [Lines; 2],
    /// A copy of the command's screen, kept while it has a terminal.
    screen: Option<vt100::Parser>,
    keyboard: Option<Keyboard>,
    asked: Option<Question>,
    /// The last question that a message was sent for.
    told: String,
    /// It was answered and has not said anything since.
    answered: bool,
    sending: Option<Sending>,
    trail: Option<Trail>,
    /// Whether it runs until stopped and starts over when files change.
    watches: bool,
    /// Whether it has printed anything yet.
    spoke: bool,
    /// Whether the latest output was drawn by a program that fills the window. Its text is a
    /// document or a page, so it says nothing about the job.
    filled: bool,
    /// When the places on the trail were last checked.
    checked: Instant,
    dirty: bool,
    saved: Instant,
    heard: Instant,
}

impl Recorder {
    fn output(&mut self, stream: usize, data: &[u8]) {
        if self.spoke && self.heard.elapsed() > SILENCE {
            self.job.signs.wake(job::now_ms(), self.watches);
        }
        self.spoke = true;
        let before = self.fills();
        self.on_screen(|s| s.process(data));
        self.filled = before || self.fills() || enters_full_screen(data);
        if self.job.signs.report.is_some() && clears_screen(data) {
            self.job.signs.start_over();
        }
        self.answered = false;
        for o in self.lines[stream].feed(data) {
            let (text, redraw) = match o {
                Output::Line(s) => (s, false),
                Output::Redraw(s) => (s, true),
            };
            if text.trim().is_empty() {
                continue;
            }
            self.read(&text, !redraw);
            if !redraw {
                self.job.lines += 1;
                self.job.tail.push(text);
                if self.job.tail.len() > TAIL {
                    self.job.tail.remove(0);
                }
            }
        }
        let partial = self.lines[stream].partial();
        if !self.filled {
            self.progress(&partial);
        }
        self.ask(None);
        self.job.last_output = job::now();
        self.heard = Instant::now();
        self.dirty = true;
    }

    /// Learns what it can from a line.
    fn read(&mut self, text: &str, settled: bool) {
        if self.filled {
            return;
        }
        self.progress(text);
        self.job.signs.read(text, settled);
        if let Some(t) = &mut self.trail {
            t.read(text);
        }
    }

    fn fills(&self) -> bool {
        let screen = self.screen.as_ref().map(|s| s.screen());
        screen.is_some_and(|s| s.alternate_screen())
    }

    fn progress(&mut self, text: &str) {
        if let Some(p) = progress::read(text) {
            let p = progress::merge(self.job.progress.take(), p);
            let share = p.share();
            // Going backwards means that a new part began.
            if self.job.first.is_none_or(|(_, q)| share < q) {
                self.job.first = Some((job::now(), share));
            }
            self.job.progress = Some(p);
        }
    }

    fn on_screen(&mut self, act: impl FnOnce(&mut vt100::Parser)) {
        if let Some(mut screen) = self.screen.take() {
            if guarded(|| act(&mut screen)).is_some() {
                self.screen = Some(screen);
            }
        }
    }

    /// What a program that fills its window shows, and nothing for any other.
    fn full_screen(&self) -> Vec<String> {
        let screen = self.screen.as_ref().map(|s| s.screen());
        let Some(s) = screen.filter(|s| s.alternate_screen()) else {
            return Vec::new();
        };
        let rows = s.rows(0, s.size().1.get());
        rows.map(|r| r.trim_end().to_string()).collect()
    }

    /// The rows of the screen, and the one with the cursor.
    fn rows(&self) -> Option<(Vec<String>, usize)> {
        let s = self.screen.as_ref()?.screen();
        // A program that fills the screen, such as an editor, is not asking.
        if s.alternate_screen() {
            return None;
        }
        let (_, cols) = s.size();
        let cursor = s.cursor_position().0 as usize;
        let mut rows: Vec<String> = Vec::new();
        let mut at = 0;
        let mut joined = false;
        for (y, text) in s.rows(0, cols.get()).enumerate() {
            match rows.last_mut().filter(|_| joined) {
                Some(last) => last.push_str(&text),
                None => rows.push(text),
            }
            if y == cursor {
                at = rows.len() - 1;
            }
            joined = s.row_wrapped(y as u16);
        }
        Some((rows, at))
    }

    fn look(&self) -> Option<Question> {
        let hidden = self.keyboard.as_ref()?.mode().1;
        guarded(|| {
            let (rows, cursor) = self.rows()?;
            question::read(&rows, cursor, hidden)
        })?
    }

    fn place(&self, stem: &str) -> Place {
        guarded(|| {
            let (rows, cursor) = self.rows()?;
            let found = rows.iter().take(cursor + 1).enumerate();
            let found: Vec<usize> = found
                .filter(|(_, r)| r.contains(stem))
                .map(|(y, _)| y)
                .collect();
            Some((found.len(), cursor - found.last()?))
        })?
    }

    fn ask(&mut self, q: Option<Question>) {
        let j = &mut self.job;
        j.question = q.as_ref().map(|q| q.text.clone());
        j.choices = q
            .iter()
            .flat_map(|q| &q.choices)
            .map(|c| c.name.clone())
            .collect();
        j.typing = q.as_ref().is_some_and(|q| q.typing);
        j.secret = q.as_ref().is_some_and(|q| q.secret);
        j.asked += u64::from(q.is_some());
        // Moving through a menu brings the same question again.
        if let Some(q) = q.as_ref().filter(|q| q.text != self.told) {
            self.told = q.text.clone();
            let name = known::describe(&self.job.command, Some(&self.job.folder)).0;
            notify::tell(format!("{name} asks you"), q.text.trim().into());
        }
        self.asked = q;
        self.dirty = true;
    }

    /// Runs a few times a second.
    fn tick(&mut self) {
        self.carry_on();
        if let Some(t) = &mut self.trail {
            t.watch(&landed::family(self.job.pid));
        }
        if self.checked.elapsed() > Duration::from_secs(1) {
            self.find_files();
        }
        let silent = self.heard.elapsed() > Duration::from_millis(700);
        if silent && !self.answered && self.asked.is_none() && self.sending.is_none() {
            if let Some(q) = self.look() {
                self.ask(Some(q));
            }
        }
        if self.dirty && self.saved.elapsed() > Duration::from_millis(300) {
            self.save();
        }
    }

    fn answered(&mut self) {
        self.answered = true;
        self.ask(None);
    }

    /// Types an answer that was given in termi.
    fn answer(&mut self, a: Answer, reply: Sender<Result<(), String>>) {
        match self.type_answer(a) {
            Ok(Some(step)) => {
                self.sending = Some(Sending {
                    step,
                    since: Instant::now(),
                    reply,
                });
            }
            Ok(None) => {
                self.answered();
                let _ = reply.send(Ok(()));
            }
            Err(why) => {
                let _ = reply.send(Err(why));
            }
        }
    }

    fn type_answer(&mut self, a: Answer) -> Result<Option<Step>, String> {
        let gone = || "It is no longer asking that.".to_string();
        if self.sending.is_some() {
            return Err("Another answer is on its way.".into());
        }
        let keyboard = self.keyboard.as_ref().ok_or_else(gone)?;
        let (whole_lines, hidden) = keyboard.mode();
        let q = self.asked.as_ref().filter(|_| self.job.asked == a.asked);
        let q = q.ok_or_else(gone)?;
        if q.secret || hidden {
            return Err("termi does not type passwords. Use its own window.".into());
        }
        let text = match a.reply {
            Reply::Text(t) if q.typing => t.chars().filter(|c| !c.is_control()).collect(),
            Reply::Text(_) => return Err(gone()),
            Reply::Choice(name) => {
                let to = q.choices.iter().position(|c| c.name == name);
                let to = to.ok_or_else(gone)?;
                if let Some(at) = q.at {
                    let screen = self.screen.as_ref().ok_or_else(gone)?.screen();
                    let start = if screen.application_cursor() {
                        "\x1bO"
                    } else {
                        "\x1b["
                    };
                    let key = match (q.sideways, to > at) {
                        (false, true) => "B",
                        (false, false) => "A",
                        (true, true) => "C",
                        (true, false) => "D",
                    };
                    keyboard.press(&format!("{start}{key}").repeat(to.abs_diff(at)))?;
                    return Ok(Some(Step::Point(name)));
                }
                q.choices[to].keys.clone()
            }
        };
        if whole_lines || text.is_empty() {
            keyboard.press(&format!("{text}\r"))?;
            return Ok(None);
        }
        let stem = question::stem(&q.text).to_string();
        let place = self.place(&stem);
        keyboard.press(&text)?;
        Ok(Some(Step::Return { stem, place }))
    }

    /// Finishes an answer once the screen shows that it was understood.
    fn carry_on(&mut self) {
        let Some(s) = &self.sending else { return };
        let waited = s.since.elapsed();
        if waited < Duration::from_millis(150) {
            return;
        }
        let ready = match &s.step {
            Step::Point(name) => {
                let there = self
                    .look()
                    .is_some_and(|q| q.at.is_some_and(|at| q.choices[at].name == *name));
                if !there && waited < Duration::from_millis(1200) {
                    return;
                }
                if there {
                    Ok(true)
                } else {
                    Err("It did not move to that choice, so nothing was chosen.".to_string())
                }
            }
            // Some commands take a single key. Return would answer their next question.
            Step::Return { stem, place } => {
                let heard = self.heard > s.since;
                let settled = self.heard.elapsed() > Duration::from_millis(120);
                if !(heard && settled) && waited < Duration::from_millis(1000) {
                    return;
                }
                let reads_keys = self.keyboard.as_ref().is_some_and(|k| !k.mode().0);
                Ok(reads_keys && place.is_some() && self.place(stem) == *place)
            }
        };
        let result = ready.and_then(|press| match &self.keyboard {
            Some(k) if press => k.press("\r"),
            _ => Ok(()),
        });
        if result.is_ok() {
            self.answered();
        }
        if let Some(s) = self.sending.take() {
            let _ = s.reply.send(result);
        }
    }

    fn find_files(&mut self) {
        self.checked = Instant::now();
        let places = self.trail.as_mut().map_or_else(Vec::new, Trail::places);
        if places != self.job.landed {
            self.job.landed = places;
            self.dirty = true;
        }
    }

    fn save(&mut self) {
        self.job.signs.screen = self.full_screen();
        // A full disk must never stop the user's command.
        let _ = self.job.save();
        self.dirty = false;
        self.saved = Instant::now();
    }

    fn finish(&mut self, code: i32) {
        for i in 0..2 {
            let rest = self.lines[i].partial();
            if !rest.is_empty() {
                self.read(&rest, true);
                self.job.tail.push(rest);
            }
        }
        self.find_files();
        self.ask(None);
        self.job.listens = false;
        self.job.ended = Some(job::now());
        self.job.exit = Some(code);
        self.screen = None;
        self.save();
        // 130 and 143 mean that the user stopped it.
        if self.job.failed() && !matches!(code, 130 | 143) {
            let name = known::describe(&self.job.command, Some(&self.job.folder)).0;
            let last = self.job.tail.iter().rfind(|l| !l.trim().is_empty());
            let last = last.map_or_else(|| format!("It ended with error {code}."), Clone::clone);
            notify::tell(format!("{name} failed"), last);
        }
    }
}

/// Puts the terminal back even when something goes wrong.
struct RawMode;

impl RawMode {
    fn new() -> io::Result<RawMode> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(RawMode)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Runs `command` and returns its exit code.
pub fn run(command: Vec<String>) -> Result<i32, String> {
    job::tidy();
    let folder = std::env::current_dir().map_err(|e| format!("cannot read this folder: {e}"))?;
    let interactive = io::stdin().is_terminal()
        && io::stdout().is_terminal()
        // A terminal has one stream, so errors sent to a file need the other way.
        && io::stderr().is_terminal();
    let mut rec = Recorder {
        job: Job {
            id: format!("{}-{}", job::now(), std::process::id()),
            command,
            folder,
            watcher: std::process::id(),
            started: job::now(),
            last_output: job::now(),
            ..Job::default()
        },
        lines: Default::default(),
        screen: None,
        keyboard: None,
        asked: None,
        told: String::new(),
        answered: false,
        sending: None,
        trail: None,
        watches: false,
        spoke: false,
        filled: false,
        checked: Instant::now(),
        dirty: true,
        saved: Instant::now(),
        heard: Instant::now(),
    };
    let kind = known::describe(&rec.job.command, Some(&rec.job.folder)).1;
    rec.watches = kind == Kind::Watcher;
    if landed::matters(kind) {
        let j = &rec.job;
        rec.trail = Some(Trail::new(&j.command, kind, &j.folder, j.started));
    }
    let (tx, rx) = channel();
    // How many copies are waiting for a slow reader.
    let writing = Arc::new(AtomicUsize::new(0));
    let by = tx.clone();
    thread::spawn(move || by.send(Event::By(procs::who_started_this())));
    let mut door = None;
    let raw = if interactive {
        let (raw, keyboard) = in_terminal(&mut rec.job, tx.clone(), &writing)?;
        let (cols, rows) = window();
        rec.screen = Some(vt100::Parser::new(some(rows), some(cols), 0));
        rec.keyboard = keyboard;
        if job::make_dir().is_ok() {
            door = question::listen(&rec.job.id, move |a| {
                let _ = tx.send(Event::Answer(a));
            });
        }
        rec.job.listens = door.is_some() && rec.keyboard.is_some();
        Some(raw)
    } else {
        in_pipes(&mut rec.job, tx, &writing)?;
        None
    };
    rec.save();
    let code = watch(&mut rec, &rx, &writing);
    drop(door);
    rec.finish(code);
    drop(raw);
    Ok(code)
}

fn watch(rec: &mut Recorder, rx: &Receiver<Event>, writing: &AtomicUsize) -> i32 {
    let mut code = None;
    let mut patience = 6;
    loop {
        // Once the command has ended, keep reading only while output still arrives.
        let wait = if code.is_some() { 150 } else { 200 };
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Event::Output(stream, data)) => rec.output(stream, &data),
            Ok(Event::Answered) => rec.answered(),
            Ok(Event::Size(rows, cols)) => {
                rec.on_screen(|s| s.screen_mut().set_size(some(rows), some(cols)));
            }
            Ok(Event::Answer((a, reply))) => rec.answer(a, reply),
            Ok(Event::By(name)) => {
                rec.job.by = name;
                rec.dirty = true;
            }
            Ok(Event::Exit(c)) => code = Some(c),
            Err(RecvTimeoutError::Timeout)
                if code.is_none() || writing.load(Ordering::SeqCst) > 0 => {}
            // A short command can be over before it is known who started it.
            Err(RecvTimeoutError::Timeout) if rec.job.by.is_empty() && patience > 0 => {
                patience -= 1;
            }
            Err(_) => return code.unwrap_or(1),
        }
        if code.is_none() {
            rec.tick();
        }
    }
}

fn start_error(name: &str, e: impl std::fmt::Display) -> String {
    format!("cannot start {name}: {e}")
}

fn some(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

/// The columns and rows of the window.
fn window() -> (u16, u16) {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    (cols.max(2), rows.max(2))
}

fn in_terminal(
    job: &mut Job,
    tx: Sender<Event>,
    writing: &Arc<AtomicUsize>,
) -> Result<(RawMode, Option<Keyboard>), String> {
    let size = || {
        let (cols, rows) = window();
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    };
    let name = job.command[0].clone();
    // Listen before starting, so that an early stop still reaches the command.
    let mut signals = Signals::new([
        signal::SIGWINCH,
        signal::SIGTERM,
        signal::SIGHUP,
        signal::SIGINT,
    ])
    .map_err(|e| start_error(&name, e))?;
    let pty = native_pty_system()
        .openpty(size())
        .map_err(|e| start_error(&name, e))?;
    let mut cmd = CommandBuilder::new(&name);
    cmd.args(&job.command[1..]);
    cmd.cwd(&job.folder);
    let child = pty
        .slave
        .spawn_command(cmd)
        .map_err(|e| start_error(&name, e))?;
    drop(pty.slave);
    job.pid = child.process_id().unwrap_or(0);
    let pid = job.pid as i32;
    let reader = pty
        .master
        .try_clone_reader()
        .map_err(|e| start_error(&name, e))?;
    let writer = pty
        .master
        .take_writer()
        .map_err(|e| start_error(&name, e))?;
    let writer = Arc::new(Mutex::new(writer));
    let keyboard = pty.master.as_raw_fd().and_then(|fd| {
        // SAFETY: a new descriptor of our own, checked before it is used.
        let own = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
        (own >= 0).then(|| Keyboard {
            writer: writer.clone(),
            // SAFETY: nothing else owns it.
            terminal: unsafe { OwnedFd::from_raw_fd(own) },
        })
    });
    let raw = RawMode::new().map_err(|e| start_error(&name, e))?;

    let master = pty.master;
    let resized = tx.clone();
    thread::spawn(move || {
        for s in signals.forever() {
            if s == signal::SIGWINCH {
                let _ = master.resize(size());
                let (cols, rows) = window();
                let _ = resized.send(Event::Size(rows, cols));
            } else {
                send(pid, s);
            }
        }
    });

    copy(reader, io::stdout(), 0, tx.clone(), writing.clone());
    let typed = tx.clone();
    thread::spawn(move || {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = io::stdin().read(&mut buf) {
            // Said first, so that it never arrives after the next question.
            if buf[..n].contains(&b'\r') {
                let _ = typed.send(Event::Answered);
            }
            let mut w = writer.lock().unwrap_or_else(PoisonError::into_inner);
            if w.write_all(&buf[..n]).and_then(|()| w.flush()).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        let _ = tx.send(Event::Exit(wait_for(pid)));
    });
    Ok((raw, keyboard))
}

fn in_pipes(job: &mut Job, tx: Sender<Event>, writing: &Arc<AtomicUsize>) -> Result<(), String> {
    use std::os::unix::process::ExitStatusExt;
    let name = job.command[0].clone();
    // Listen before starting, so that an early stop still reaches the command.
    let mut signals = Signals::new([signal::SIGTERM, signal::SIGHUP, signal::SIGINT])
        .map_err(|e| start_error(&name, e))?;
    let mut child = Command::new(&name)
        .args(&job.command[1..])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| start_error(&name, e))?;
    job.pid = child.id();
    let pid = job.pid as i32;
    thread::spawn(move || {
        for s in signals.forever() {
            // Ctrl+C already reaches the command through the terminal.
            if s != signal::SIGINT || !io::stderr().is_terminal() {
                send(pid, s);
            }
        }
    });
    if let Some(out) = child.stdout.take() {
        copy(out, io::stdout(), 0, tx.clone(), writing.clone());
    }
    if let Some(err) = child.stderr.take() {
        copy(err, io::stderr(), 1, tx.clone(), writing.clone());
    }
    thread::spawn(move || {
        let code = child.wait().map_or(1, |s| {
            s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(1))
        });
        let _ = tx.send(Event::Exit(code));
    });
    Ok(())
}

/// Waits for the command. One ended by a signal gives 128 and the signal, as in a shell.
fn wait_for(pid: i32) -> i32 {
    let mut status = 0;
    loop {
        // SAFETY: status outlives the call, and pid is a child nobody else waits for.
        if unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
            return if libc::WIFSIGNALED(status) {
                128 + libc::WTERMSIG(status)
            } else {
                libc::WEXITSTATUS(status)
            };
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return 1;
        }
    }
}

fn send(pid: i32, signal: i32) {
    if pid > 1 {
        // SAFETY: kill has no memory effects, and pid is the child started here.
        unsafe { libc::kill(pid, signal) };
    }
}

/// Copies output through untouched and hands a copy to the recorder.
fn copy(
    mut from: impl Read + Send + 'static,
    mut to: impl Write + Send + 'static,
    stream: usize,
    tx: Sender<Event>,
    writing: Arc<AtomicUsize>,
) {
    thread::spawn(move || {
        let mut buf = [0; 16384];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            // When the reader goes away, as with `head`, closing our end tells the command.
            writing.fetch_add(1, Ordering::SeqCst);
            let sent = to.write_all(&buf[..n]).and_then(|()| to.flush());
            let _ = tx.send(Event::Output(stream, buf[..n].to_vec()));
            writing.fetch_sub(1, Ordering::SeqCst);
            if sent.is_err() {
                break;
            }
        }
    });
}
