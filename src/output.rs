//! Output that already goes to a file. AI tools save what a command prints, and so does
//! `command > file 2>&1`. termi reads the file while the command runs, so that its progress is
//! known without starting it in another way.

use crate::{
    job::{self, Job},
    known::Kind,
    landed::{self, Output},
    procs::Item,
    progress::{Lines, Output as Said},
};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::Path,
};

/// The most that is read in one go. A program that prints more is followed near its end.
const MOST: u64 = 256 * 1024;
/// Seconds without output after which a watcher begins a new round.
const PAUSE: u64 = 2;

type Id = (u64, u64);

#[derive(Default)]
pub struct Outputs {
    open: HashMap<String, Reading>,
    /// Files that more than one program wrote to. Nobody can tell whose words are whose.
    mixed: HashSet<Id>,
}

struct Reading {
    id: Id,
    at: u64,
    /// What was there when it was first looked at may be from the command before this one, such as
    /// its 100%. It is kept for the log only.
    first: bool,
    /// The first words are the end of a line that began before.
    torn: bool,
    lines: Lines,
    job: Job,
}

impl Outputs {
    /// Gives each program that `termi run` did not start what is known from its output.
    pub fn read(&mut self, items: &mut [Item]) {
        let told = |i: &Item| {
            let fits = i.job.is_none() && i.container.is_none() && i.plan.is_none() && !i.system;
            let talks = !matches!(i.kind, Kind::Assistant | Kind::Editor);
            (fits && talks).then(|| landed::output(i.pid)).flatten()
        };
        let found: Vec<Option<Output>> = items.iter().map(told).collect();
        self.take(items, found);
    }

    fn take(&mut self, items: &mut [Item], found: Vec<Option<Output>>) {
        let mut seen = HashSet::new();
        for o in found.iter().flatten() {
            if !seen.insert(o.file.id) {
                self.mixed.insert(o.file.id);
            }
        }
        self.mixed.retain(|id| seen.contains(id));
        let mut open = HashMap::new();
        for (i, o) in items.iter_mut().zip(found) {
            let Some(o) = o.filter(|o| !self.mixed.contains(&o.file.id)) else {
                continue;
            };
            let old = self.open.remove(&i.key).filter(|r| r.id == o.file.id);
            let mut r = old.unwrap_or_else(|| Reading::new(i, &o));
            r.follow(&o, i.kind == Kind::Watcher);
            // Its messages alone are only worth something when they say how far it is, and a file
            // that stays empty says nothing.
            if r.job.progress.is_some() || (o.all && r.job.lines > 0) {
                let mut job = r.job.clone();
                job.landed = i.landed.clone();
                i.job = Some(job);
            }
            open.insert(i.key.clone(), r);
        }
        self.open = open;
    }
}

impl Reading {
    fn new(i: &Item, o: &Output) -> Reading {
        // A file made for this command holds nothing from another one.
        let own = o.made.is_some_and(|m| m + 2 >= i.start);
        let at = if own { 0 } else { o.file.size };
        let whole = |d: Vec<u8>| matches!(d[..], [b'\n' | b'\r']);
        let torn = at > 0 && !piece(&o.file.path, o.file.id, at - 1, 1).is_some_and(whole);
        Reading {
            id: o.file.id,
            at,
            first: true,
            torn,
            lines: Lines::default(),
            job: Job {
                id: i.key.clone(),
                folder: i.folder.clone().unwrap_or_default(),
                pid: i.pid,
                started: i.start,
                by: i.by.clone(),
                last_output: o.changed.max(i.start),
                late: o.file.size > 0,
                ..Job::default()
            },
        }
    }

    fn follow(&mut self, o: &Output, watches: bool) {
        let size = o.file.size;
        let known = !std::mem::take(&mut self.first);
        if size < self.at {
            // It was emptied to begin again.
            (self.at, self.torn, self.lines) = (0, false, Lines::default());
        }
        if size == self.at {
            return;
        }
        if size - self.at > MOST {
            (self.at, self.torn, self.lines) = (size - MOST, true, Lines::default());
            self.job.late = true;
        }
        let Some(data) = piece(&o.file.path, self.id, self.at, size - self.at) else {
            return;
        };
        self.at += data.len() as u64;
        let mut data = &data[..];
        if self.torn {
            let Some(n) = data.iter().position(|b| matches!(b, b'\n' | b'\r')) else {
                return;
            };
            data = &data[n + 1..];
            self.torn = false;
        }
        if o.changed.saturating_sub(self.job.last_output) > PAUSE {
            self.job.signs.wake(job::now_ms(), watches);
        }
        self.job.last_output = o.changed.max(self.job.last_output);
        for s in self.lines.feed(data) {
            let (text, settled) = match s {
                Said::Line(s) => (s, true),
                Said::Redraw(s) => (s, false),
            };
            if text.trim().is_empty() {
                continue;
            }
            if known {
                self.job.progress(&text);
                self.job.signs.read(&text, settled);
            }
            if settled {
                self.job.print(text);
            }
        }
        if known {
            self.job.progress(&self.lines.partial());
        }
    }
}

/// A part of the file, if it is still the same one.
fn piece(path: &Path, id: Id, from: u64, length: u64) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let m = f.metadata().ok()?;
    if (m.dev(), m.ino()) != id {
        return None;
    }
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut data = Vec::new();
    f.take(length).read_to_end(&mut data).ok()?;
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{landed::Wrote, view::tests::item};
    use std::{fs, io::Write, path::PathBuf};

    struct Saved(PathBuf);

    impl Saved {
        fn new(name: &str, text: &str) -> Saved {
            let name = format!("termi-test-output-{name}-{}", std::process::id());
            let s = Saved(std::env::temp_dir().join(name));
            fs::write(&s.0, text).unwrap();
            s
        }

        fn add(&self, text: &str) {
            let mut f = fs::OpenOptions::new().append(true).open(&self.0).unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }

        /// The file as the system describes it, made at this time.
        fn output(&self, made: u64) -> Option<Output> {
            let m = fs::metadata(&self.0).unwrap();
            Some(Output {
                file: Wrote {
                    path: self.0.clone(),
                    id: (m.dev(), m.ino()),
                    size: m.len(),
                },
                made: Some(made),
                changed: 500,
                all: true,
            })
        }
    }

    impl Drop for Saved {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn one(key: &str) -> Item {
        let mut i = item(None);
        (i.key, i.start) = (key.into(), 100);
        i
    }

    fn look(all: &mut Outputs, o: Option<Output>) -> Option<Job> {
        let mut items = [one("a")];
        all.take(&mut items, vec![o]);
        let [i] = items;
        i.job
    }

    #[test]
    fn progress_is_read_while_it_is_written() {
        let f = Saved::new("grows", "");
        let mut all = Outputs::default();
        assert!(look(&mut all, f.output(99)).is_none());
        f.add("fetching\n 20% done\r");
        let j = look(&mut all, f.output(99)).unwrap();
        assert_eq!((j.progress.unwrap().share(), j.lines), (0.2, 1));
        f.add(" 65% do");
        f.add("ne\r");
        let j = look(&mut all, f.output(99)).unwrap();
        assert_eq!((j.progress.unwrap().share(), j.late), (0.65, false));
        assert_eq!(j.tail, ["fetching"]);
    }

    #[test]
    fn words_from_before_belong_to_someone_else() {
        let f = Saved::new("old", "100% of another command\nhalf a li");
        let mut all = Outputs::default();
        assert!(look(&mut all, f.output(10)).is_none());
        f.add("ne 90%\nnew 30%\n");
        let j = look(&mut all, f.output(10)).unwrap();
        assert_eq!((j.progress.unwrap().share(), j.lines), (0.3, 1));
        assert!(j.late);
    }

    #[test]
    fn the_end_of_the_command_before_is_not_its_progress() {
        let f = Saved::new("next", "100% fetched\n");
        let mut all = Outputs::default();
        for _ in 0..3 {
            let j = look(&mut all, f.output(99)).unwrap();
            assert_eq!((j.progress, j.tail.len(), j.late), (None, 1, true));
        }
        // A line that ended before leaves the next one whole.
        let mut later = Outputs::default();
        assert!(look(&mut later, f.output(10)).is_none());
        f.add("7%\n");
        assert!(look(&mut later, f.output(10)).unwrap().progress.is_some());
    }

    #[test]
    fn a_file_with_two_writers_is_left_alone() {
        let f = Saved::new("two", "40%\n");
        let mut all = Outputs::default();
        let mut items = [one("a"), one("b")];
        all.take(&mut items, vec![f.output(99), f.output(99)]);
        assert!(items.iter().all(|i| i.job.is_none()));
        // The words of the other one are still in there after it has ended.
        assert!(look(&mut all, f.output(99)).is_none());
    }

    #[test]
    fn messages_alone_count_only_with_progress() {
        let f = Saved::new("part", "note\n");
        let part = |f: &Saved| f.output(99).map(|o| Output { all: false, ..o });
        let mut all = Outputs::default();
        assert!(look(&mut all, part(&f)).is_none());
        f.add("55%\n");
        assert!(look(&mut all, part(&f)).unwrap().progress.is_some());
    }

    #[test]
    fn a_file_that_grows_fast_or_starts_over_is_followed() {
        let f = Saved::new("fast", "");
        let mut all = Outputs::default();
        look(&mut all, f.output(99));
        f.add(&"x\n".repeat(MOST as usize));
        f.add("70%\n");
        let j = look(&mut all, f.output(99)).unwrap();
        assert!(j.late && j.progress.is_some_and(|p| p.share() == 0.7));
        fs::write(&f.0, "5%\n").unwrap();
        let j = look(&mut all, f.output(99)).unwrap();
        assert_eq!(j.progress.unwrap().share(), 0.05);
    }

    #[test]
    fn the_output_of_a_real_command_is_found() {
        let f = Saved::new("real", "");
        let open = || fs::OpenOptions::new().append(true).open(&f.0).unwrap();
        let run = |out: std::process::Stdio| {
            let mut c = std::process::Command::new("sleep");
            c.arg("5").stdout(out).stderr(open()).spawn().unwrap()
        };
        for (out, all) in [(open().into(), true), (std::process::Stdio::null(), false)] {
            let mut c = run(out);
            let o = landed::output(c.id());
            c.kill().unwrap();
            c.wait().unwrap();
            let o = o.unwrap();
            assert_eq!((o.all, o.file.id), (all, f.output(0).unwrap().file.id));
        }
    }
}
