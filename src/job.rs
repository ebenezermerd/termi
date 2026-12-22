//! The record that `termi run` keeps for each job, and that the screen reads.

use crate::{config::state_dir, forms::Progress};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Lines of output kept for the log view.
pub const TAIL: usize = 80;
const KEEP_FOR: u64 = 24 * 60 * 60;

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
    pub last_output: u64,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn dir() -> PathBuf {
    state_dir().join("jobs")
}

impl Job {
    fn path(&self) -> PathBuf {
        dir().join(format!("{}.json", self.id))
    }

    /// Writes the record so that a reader never sees half of it.
    pub fn save(&self) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir())?;
        let next = self.path().with_extension("new");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            // Output can hold secrets, so only the owner may read it.
            .mode(0o600)
            .open(&next)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        fs::rename(next, self.path())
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

/// Removes records of jobs that ended more than a day ago.
pub fn tidy() {
    for job in read_all() {
        let safe = !job.id.is_empty() && job.id.chars().all(|c| c.is_ascii_digit() || c == '-');
        if safe
            && job
                .ended
                .is_some_and(|t| now().saturating_sub(t) > KEEP_FOR)
        {
            let _ = fs::remove_file(job.path());
        }
    }
}
