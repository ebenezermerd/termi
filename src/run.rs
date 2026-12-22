//! `termi run`: starts a command, passes everything through and records how it goes.

use crate::{
    job::{self, Job, TAIL},
    procs,
    progress::{self, Lines, Output},
};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use signal_hook::{consts::signal, iterator::Signals};
use std::{
    io::{self, IsTerminal, Read, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

enum Event {
    Output(usize, Vec<u8>),
    Answered,
    By(String),
    Exit(i32),
}

struct Recorder {
    job: Job,
    lines: [Lines; 2],
    /// Finished lines since the user last pressed Return.
    since_answer: Vec<String>,
    interactive: bool,
    dirty: bool,
    saved: Instant,
    heard: Instant,
}

impl Recorder {
    fn output(&mut self, stream: usize, data: &[u8]) {
        for o in self.lines[stream].feed(data) {
            let (text, redraw) = match o {
                Output::Line(s) => (s, false),
                Output::Redraw(s) => (s, true),
            };
            if text.trim().is_empty() {
                continue;
            }
            self.progress(&text);
            if !redraw {
                self.job.lines += 1;
                self.since_answer.push(text.clone());
                if self.since_answer.len() > 12 {
                    self.since_answer.remove(0);
                }
                self.job.tail.push(text);
                if self.job.tail.len() > TAIL {
                    self.job.tail.remove(0);
                }
            }
        }
        let partial = self.lines[stream].partial();
        self.progress(&partial);
        self.job.question = None;
        self.job.last_output = job::now();
        self.heard = Instant::now();
        self.dirty = true;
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

    /// Runs a few times a second.
    fn tick(&mut self) {
        let silent = self.heard.elapsed();
        if self.interactive && self.job.question.is_none() && silent > Duration::from_millis(700) {
            let partial = self.lines[0].partial();
            let menu = self
                .since_answer
                .iter()
                .rev()
                .find(|l| l.trim_start().starts_with(['?', '◆']));
            let found = if progress::asks(&partial) {
                Some(partial)
            } else {
                menu.cloned()
            };
            if found.is_some() {
                self.job.question = found;
                self.dirty = true;
            }
        }
        if self.dirty && self.saved.elapsed() > Duration::from_millis(300) {
            self.save();
        }
    }

    fn answered(&mut self) {
        self.since_answer.clear();
        self.job.question = None;
        self.dirty = true;
    }

    fn save(&mut self) {
        // A full disk must never stop the user's command.
        let _ = self.job.save();
        self.dirty = false;
        self.saved = Instant::now();
    }

    fn finish(&mut self, code: i32) {
        for i in 0..2 {
            let rest = self.lines[i].partial();
            if !rest.is_empty() {
                self.progress(&rest);
                self.job.tail.push(rest);
            }
        }
        self.job.question = None;
        self.job.ended = Some(job::now());
        self.job.exit = Some(code);
        self.save();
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
        since_answer: Vec::new(),
        interactive,
        dirty: true,
        saved: Instant::now(),
        heard: Instant::now(),
    };
    let (tx, rx) = channel();
    // How many copies are waiting for a slow reader.
    let writing = Arc::new(AtomicUsize::new(0));
    let by = tx.clone();
    thread::spawn(move || by.send(Event::By(procs::who_started_this())));
    let raw = if interactive {
        in_terminal(&mut rec.job, tx, &writing)?
    } else {
        in_pipes(&mut rec.job, tx, &writing)?;
        None
    };
    rec.save();
    let code = watch(&mut rec, &rx, &writing);
    rec.finish(code);
    drop(raw);
    Ok(code)
}

fn watch(rec: &mut Recorder, rx: &Receiver<Event>, writing: &AtomicUsize) -> i32 {
    let mut code = None;
    loop {
        // Once the command has ended, keep reading only while output still arrives.
        let wait = if code.is_some() { 150 } else { 200 };
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Event::Output(stream, data)) => rec.output(stream, &data),
            Ok(Event::Answered) => rec.answered(),
            Ok(Event::By(name)) => {
                rec.job.by = name;
                rec.dirty = true;
            }
            Ok(Event::Exit(c)) => code = Some(c),
            Err(RecvTimeoutError::Timeout)
                if code.is_none() || writing.load(Ordering::SeqCst) > 0 => {}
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

fn in_terminal(
    job: &mut Job,
    tx: Sender<Event>,
    writing: &Arc<AtomicUsize>,
) -> Result<Option<RawMode>, String> {
    let size = || {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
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
    let mut writer = pty
        .master
        .take_writer()
        .map_err(|e| start_error(&name, e))?;
    let raw = RawMode::new().map_err(|e| start_error(&name, e))?;

    let master = pty.master;
    thread::spawn(move || {
        for s in signals.forever() {
            if s == signal::SIGWINCH {
                let _ = master.resize(size());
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
            if writer
                .write_all(&buf[..n])
                .and_then(|()| writer.flush())
                .is_err()
            {
                break;
            }
            if buf[..n].contains(&b'\r') {
                let _ = typed.send(Event::Answered);
            }
        }
    });
    thread::spawn(move || {
        let _ = tx.send(Event::Exit(wait_for(pid)));
    });
    Ok(Some(raw))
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
