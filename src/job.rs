//! The record that `termi run` keeps for each job, and that the screen reads.

use crate::{
    config::state_dir,
    forms::Progress,
    landed::{Place, Wrote},
    plans, progress, question,
    signs::Signs,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs, io,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Lines of output kept for the log view.
pub const TAIL: usize = 80;
pub const KEEP_FOR: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub command: Vec<String>,
    pub folder: PathBuf,
    /// The process that was started.
    pub pid: u32,
    /// The `termi run` that watches it.
    pub watcher: u32,
    pub started: u64,
    pub ended: Option<u64>,
    pub exit: Option<i32>,
    pub progress: Option<Progress>,
    /// When progress was first seen and how far it was. A resumed download starts partway.
    pub first: Option<(u64, f64)>,
    /// Who started it, in words.
    pub by: String,
    pub lines: usize,
    pub tail: Vec<String>,
    pub question: Option<String>,
    /// How many questions there were, which numbers the latest one.
    pub asked: u64,
    /// Answers it offers, in its own order.
    pub choices: Vec<String>,
    /// Whether it takes words of the user's own.
    pub typing: bool,
    /// Whether it asks for a password or a code.
    pub secret: bool,
    /// Whether `termi run` can hand over an answer.
    pub listens: bool,
    pub last_output: u64,
    /// Where its files are.
    pub landed: Vec<Place>,
    pub signs: Signs,
    /// It was one of several commands in a line, so only the time of all of them is known.
    pub within: bool,
    /// It was seen from outside while termi watched in the background, so nothing says how it went.
    pub watched: bool,
    /// Files it had open for writing then. Where they are now is still to be found.
    pub wrote: Vec<Wrote>,
    /// The start of its output was not seen.
    pub late: bool,
    /// What it is for, in the words of the AI tool that ran it.
    pub purpose: String,
    /// An AI tool ran it in the background, and says that it ended but neither how nor when.
    pub aside: bool,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn dir() -> PathBuf {
    state_dir().join("jobs")
}

/// Makes the jobs folder, which only its owner may open.
pub fn make_dir() -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir())
}

/// Writes a file that only its owner may read, because output can hold secrets. A reader never sees
/// half of it.
pub fn write(path: &Path, text: &[u8]) -> io::Result<()> {
    // Two hooks of an AI tool can write the same record at once.
    let next = path.with_extension(format!("{}.new", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&next)?;
    file.write_all(text)?;
    fs::rename(next, path)
}

impl Job {
    fn path(&self) -> PathBuf {
        dir().join(format!("{}.json", self.id))
    }

    /// Whether termi can answer the question for the user.
    pub fn answerable(&self) -> bool {
        self.listens && !self.secret && (self.typing || !self.choices.is_empty())
    }

    pub fn save(&self) -> io::Result<()> {
        make_dir()?;
        write(&self.path(), &serde_json::to_vec(self)?)
    }

    /// Whether the plugin of the same tool has just told more about it.
    pub fn told_already(&self, now: u64) -> bool {
        let old = fs::read(self.path()).ok();
        let old = old.and_then(|t| serde_json::from_slice::<Job>(&t).ok());
        old.is_some_and(|o| !o.purpose.is_empty() && o.ended.is_some_and(|e| e + 5 >= now))
    }

    pub fn remove(&self) {
        let safe = !self.id.is_empty() && self.id.chars().all(|c| c.is_ascii_digit() || c == '-');
        if safe {
            let _ = fs::remove_file(self.path());
        }
    }

    /// Learns how far it is.
    pub fn progress(&mut self, text: &str) {
        if let Some(p) = progress::read(text) {
            let p = progress::merge(self.progress.take(), p);
            let share = p.share();
            // Going backwards means that a new part began.
            if self.first.is_none_or(|(_, q)| share < q) {
                self.first = Some((now(), share));
            }
            self.progress = Some(p);
        }
    }

    /// Keeps a finished line for the log.
    pub fn print(&mut self, text: String) {
        self.lines += 1;
        self.tail.push(text);
        if self.tail.len() > TAIL {
            self.tail.remove(0);
        }
    }

    /// The port it could not get, as it said itself or as its command names it.
    pub fn wanted_port(&self) -> Option<u16> {
        match self.signs.taken? {
            0 => {
                let args = &self.command;
                args.iter().enumerate().find_map(|(n, a)| {
                    let named = match a.as_str() {
                        "-p" | "--port" => args.get(n + 1)?.as_str(),
                        a => a
                            .strip_prefix("--port=")
                            .or_else(|| a.strip_prefix("-p"))
                            .or_else(|| a.rsplit_once(':').map(|p| p.1))?,
                    };
                    named.parse().ok()
                })
            }
            p => Some(p),
        }
    }

    /// Numbers in its command that might be the port. Only proof elsewhere makes them one.
    pub fn numbers(&self) -> Vec<u16> {
        if self.signs.taken != Some(0) {
            return Vec::new();
        }
        self.command.iter().filter_map(|a| a.parse().ok()).collect()
    }

    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|c| c != 0)
    }
}

pub fn read_all() -> Vec<Job> {
    let Ok(entries) = fs::read_dir(dir()) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok())
        .collect()
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    pid > 1 && unsafe { libc::kill(pid as i32, 0) } == 0
}

/// Removes records of jobs that ended more than a day ago. What a timer started is kept until
/// there are enough later runs of it.
pub fn tidy() {
    let mut all = read_all();
    all.sort_by_key(|j| std::cmp::Reverse(j.started));
    let mut kept: HashMap<Vec<String>, usize> = HashMap::new();
    // A command with the date in it is new each time, so its program has a limit as well.
    let mut alike: HashMap<(PathBuf, String), usize> = HashMap::new();
    for job in all {
        let timed = plans::TIMERS.contains(&job.by.as_str());
        let later = kept.entry(job.command.clone()).or_default();
        let program = job.command.first().cloned().unwrap_or_default();
        let same = alike.entry((job.folder.clone(), program)).or_default();
        let wanted = timed && *later < plans::PAST && *same < 4 * plans::PAST;
        *later += usize::from(timed);
        *same += usize::from(timed);
        let last = job.ended.unwrap_or(job.last_output);
        // A record without an end belongs to a job still running, or to one cut short.
        let over = job.ended.is_some() || !alive(job.watcher);
        if over && !wanted && now().saturating_sub(last) > KEEP_FOR {
            job.remove();
        }
    }
    question::tidy();
    // Half written files, left behind when the power goes.
    for file in fs::read_dir(dir()).into_iter().flatten().flatten() {
        let old = file
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > KEEP_FOR));
        if old && file.path().extension().is_some_and(|x| x == "new") {
            let _ = fs::remove_file(file.path());
        }
    }
}
