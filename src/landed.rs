//! Finds out where a download or a script put its files.
//!
//! Three things point at a place: the command's own arguments, what it printed, and the files it
//! was seen writing. Whatever they say is only shown when the file is really there.

use crate::{config::home, known::Kind};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

/// Smaller files that were only seen being written are rarely what the user is after.
pub const WORTH_SHOWING: u64 = 256 * 1024;
const MOST: usize = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub path: PathBuf,
    /// Nothing for a folder.
    pub size: Option<u64>,
}

/// Whether files are the point of this kind of command.
pub fn matters(k: Kind) -> bool {
    matches!(
        k,
        Kind::Download | Kind::Install | Kind::Script | Kind::Other
    )
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a fixed pattern")
}

static SAID: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\[download\] Destination: (.+)$",
        r"\[download\] (.+) has already been downloaded",
        r"\[ExtractAudio\] Destination: (.+)$",
        r#"Merging formats into "(.+)"$"#,
        r"Cloning into (?:bare repository )?'(.+)'\.\.\.",
        r"^\s*Installing (/\S+)$",
        r"^🍺\s+(/.+?): [\d,]+ files",
        r"(?i)\b(?:saved?|saving|wrote|written|writing|downloaded|downloading|exported|installed|extracted|unpacked|created|output)\b[^:/~'‘’\x22`]{0,40}?(?:\b(?:to|into|in|at|as)\b:?|:)\s*(?:‘([^’]+)’|'([^']+)'|\x22([^\x22]+)\x22|`([^`]+)`|((?:~|\.{0,2})/\S+|[\w.-]+\.\w{1,8}))",
    ]
    .map(re)
    .into()
});

fn said(line: &str) -> Option<&str> {
    let found = SAID.iter().find_map(|r| r.captures(line))?;
    let place = found.iter().skip(1).flatten().next()?.as_str();
    Some(place.trim_end_matches([',', ';', '.', ')']))
}

/// Paths that the arguments name as the place for the result.
pub fn told(command: &[String], kind: Kind) -> Vec<PathBuf> {
    let Some((program, args)) = command.split_first() else {
        return Vec::new();
    };
    let program = Path::new(program)
        .file_name()
        .map_or("", |n| n.to_str().unwrap_or(""));
    let after = |names: &[&str]| -> Vec<PathBuf> {
        let mut out = Vec::new();
        for (i, a) in args.iter().enumerate() {
            for n in names {
                let long = n.starts_with("--");
                if a == n {
                    out.extend(args.get(i + 1).map(PathBuf::from));
                } else if let Some(v) = a.strip_prefix(n) {
                    let v = if long { v.strip_prefix('=') } else { Some(v) };
                    out.extend(v.map(PathBuf::from));
                }
            }
        }
        out
    };
    match program {
        "curl" => curl(args),
        "wget" => after(&["-O", "--output-document"]),
        "aria2c" => {
            let folder = after(&["-d", "--dir"]).pop().unwrap_or_default();
            let files = after(&["-o", "--out"]);
            files.iter().map(|f| folder.join(f)).collect()
        }
        "hf" | "huggingface-cli" => after(&["--local-dir"]),
        "npm" | "pnpm" | "yarn" | "bun" if kind == Kind::Install => {
            let everywhere = args.iter().any(|a| a == "-g" || a == "--global");
            (!everywhere)
                .then(|| "node_modules".into())
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

fn curl(args: &[String]) -> Vec<PathBuf> {
    /// Short options that take a value.
    const VALUED: &str = "AbcCdDeEFhHKmPQrtTuUwxXyYz";
    let (mut out, mut names, mut urls) = (Vec::new(), 0, Vec::new());
    let mut folder = PathBuf::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if let Some(long) = a.strip_prefix("--") {
            match long {
                "output" => out.extend(args.next().map(PathBuf::from)),
                "output-dir" => folder = args.next().map(PathBuf::from).unwrap_or_default(),
                "remote-name" => names += 1,
                "remote-name-all" => names += 1000,
                "url" => urls.extend(args.next()),
                _ => {}
            }
        } else if let Some(short) = a.strip_prefix('-').filter(|s| !s.is_empty()) {
            for (i, c) in short.char_indices() {
                let rest = &short[i + c.len_utf8()..];
                let value = |rest: &str, args: &mut std::slice::Iter<String>| {
                    if rest.is_empty() {
                        args.next().cloned()
                    } else {
                        Some(rest.to_string())
                    }
                };
                if c == 'o' {
                    out.extend(value(rest, &mut args).map(PathBuf::from));
                    break;
                }
                if VALUED.contains(c) {
                    value(rest, &mut args);
                    break;
                }
                names += usize::from(c == 'O');
            }
        } else {
            urls.push(a);
        }
    }
    let named = urls.iter().filter_map(|u| {
        let path = u.split(['?', '#']).next()?;
        let path = path.split_once("://").map_or(path, |p| p.1);
        Some(PathBuf::from(path.split_once('/')?.1.rsplit('/').next()?))
    });
    out.extend(named.take(names));
    out.into_iter()
        .filter(|p| !p.as_os_str().is_empty() && p.as_os_str() != "-")
        .map(|p| folder.join(p))
        .collect()
}

/// Makes a path whole, without the dots in it.
fn whole(folder: &Path, p: &Path) -> PathBuf {
    let p = match p.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => folder.join(p),
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

type Id = (u64, u64);

/// A file that was open for writing, as the system describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wrote {
    pub path: PathBuf,
    pub id: Id,
    pub size: u64,
}

struct Seen {
    path: PathBuf,
    size: u64,
}

/// A file that a process has open for writing.
struct Open {
    /// The number the process knows it by. Its normal output is 1 and its messages are 2.
    number: i32,
    file: Wrote,
    /// When it was made and last changed.
    made: Option<u64>,
    changed: u64,
}

/// A file that takes what a program prints.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub file: Wrote,
    pub made: Option<u64>,
    pub changed: u64,
    /// Whether all it prints is there, and not only its messages.
    pub all: bool,
}

/// Where the output of a process is kept, when it goes to a file and is meant to be read. A file
/// with only its normal output may as well be a picture or a copy of a database.
pub fn output(pid: u32) -> Option<Output> {
    let open = written_by(pid);
    let of = |n: i32| open.iter().find(|o| o.number == n);
    let messages = of(2)?;
    // Other apps keep their files there, and a Mac would ask the user about them.
    if messages.file.path.starts_with(home().join("Library")) {
        return None;
    }
    Some(Output {
        file: messages.file.clone(),
        made: messages.made,
        changed: messages.changed,
        all: of(1).is_some_and(|o| o.file.id == messages.file.id),
    })
}

/// Collects hints while a command runs.
pub struct Trail {
    folder: PathBuf,
    started: u64,
    named: Vec<PathBuf>,
    written: HashMap<Id, Seen>,
}

impl Trail {
    pub fn new(command: &[String], kind: Kind, folder: &Path, started: u64) -> Trail {
        Trail {
            folder: folder.into(),
            started,
            named: told(command, kind),
            written: HashMap::new(),
        }
    }

    /// Picks up what somebody else saw. They could not look in the folders themselves.
    pub fn again(mut self, wrote: &[Wrote]) -> Trail {
        for w in wrote {
            let (path, size) = (w.path.clone(), w.size);
            self.written.insert(w.id, Seen { path, size });
        }
        self
    }

    /// The largest files that were seen, for someone who can look where they are now.
    pub fn wrote(&self) -> Vec<Wrote> {
        let one = |(id, s): (&Id, &Seen)| Wrote {
            path: s.path.clone(),
            id: *id,
            size: s.size,
        };
        let mut all: Vec<Wrote> = self.written.iter().map(one).collect();
        all.sort_by_key(|w| std::cmp::Reverse(w.size));
        all.truncate(100);
        all
    }

    pub fn read(&mut self, line: &str) {
        if let Some(p) = said(line) {
            let p = PathBuf::from(p);
            // The last file named is the likeliest result.
            self.named.retain(|n| *n != p);
            self.named.push(p);
            if self.named.len() > 50 {
                self.named.remove(0);
            }
        }
    }

    /// Notes the files that these processes are writing. On a Mac this opens no folder, which
    /// would make the system ask the user for permission.
    pub fn watch(&mut self, pids: &[u32]) {
        let open = pids.iter().flat_map(|p| written_by(*p));
        for Wrote { path, id, size } in open.map(|o| o.file) {
            if !dull(&path) && self.written.len() < 2000 {
                self.written.insert(id, Seen { path, size });
            }
        }
    }

    /// Where things are now, the most telling place first.
    pub fn places(&mut self) -> Vec<Place> {
        // A file that is gone is forgotten, so that it is searched for only once.
        self.written.retain(|id, s| match now_at(*id, &s.path) {
            Some(p) => {
                s.size = p.size.unwrap_or(0);
                s.path = p.path;
                true
            }
            None => false,
        });
        let mut found: Vec<Place> = Vec::new();
        let mut add = |p: Place| {
            let inside = found
                .iter()
                .any(|f| f.path == p.path || (f.size.is_none() && p.path.starts_with(&f.path)));
            if !inside {
                found.push(p);
            }
        };
        for p in self.named.iter().rev() {
            let path = whole(&self.folder, p);
            let Ok(m) = fs::metadata(&path) else { continue };
            // Something that was there before is not a result.
            let fresh = m.ctime() + 2 >= self.started as i64;
            let telling = path != self.folder && path != home() && path.parent().is_some();
            if fresh && telling && (m.is_file() || m.is_dir()) {
                add(Place {
                    path,
                    size: m.is_file().then_some(m.len()),
                });
            }
        }
        let mut seen: Vec<Place> = self
            .written
            .values()
            .filter(|s| s.size >= WORTH_SHOWING)
            .map(|s| Place {
                path: s.path.clone(),
                size: Some(s.size),
            })
            .collect();
        seen.sort_by_key(|p| std::cmp::Reverse(p.size));
        if seen.len() > MOST {
            // Many files are best shown as the folder that holds them.
            if let Some(path) = shared(&seen).filter(|p| *p != home() && p.parent().is_some()) {
                seen = vec![Place { path, size: None }];
            }
        }
        seen.into_iter().for_each(add);
        found.truncate(MOST);
        found
    }
}

fn shared(all: &[Place]) -> Option<PathBuf> {
    let mut common = all.first()?.path.parent()?.to_path_buf();
    while !all.iter().all(|p| p.path.starts_with(&common)) {
        common = common.parent()?.to_path_buf();
    }
    Some(common)
}

/// Finds a file again, even when it got its real name at the end.
fn now_at(id: Id, path: &Path) -> Option<Place> {
    let same = |p: &Path| {
        fs::metadata(p)
            .ok()
            .filter(|m| (m.dev(), m.ino()) == id)
            .map(|m| Place {
                path: p.into(),
                size: Some(m.len()),
            })
    };
    same(path).or_else(|| {
        fs::read_dir(path.parent()?)
            .ok()?
            .flatten()
            .take(5000)
            .find_map(|e| same(&e.path()))
    })
}

/// Files that programs keep for themselves.
fn dull(p: &Path) -> bool {
    let name = p.file_name().map_or("", |n| n.to_str().unwrap_or(""));
    let ends = [
        ".log", ".lock", "-wal", "-shm", "-journal", ".db", ".sqlite", ".sqlite3", ".sock", ".pid",
        ".history",
    ];
    p.starts_with("/dev") || p.starts_with("/proc") || ends.iter().any(|e| name.ends_with(e))
}

/// A process and everything it started.
pub fn family(pid: u32) -> Vec<u32> {
    let mut all = vec![pid];
    let mut at = 0;
    while at < all.len() && all.len() < 200 {
        for c in children(all[at]) {
            if !all.contains(&c) {
                all.push(c);
            }
        }
        at += 1;
    }
    all
}

#[cfg(target_os = "macos")]
fn children(pid: u32) -> Vec<u32> {
    let mut pids = [0i32; 256];
    let bytes = std::mem::size_of_val(&pids) as i32;
    // SAFETY: the buffer is as long as said.
    let n = unsafe { libc::proc_listchildpids(pid as i32, pids.as_mut_ptr().cast(), bytes) };
    let n = usize::try_from(n).unwrap_or(0).min(pids.len());
    pids[..n]
        .iter()
        .filter(|p| **p > 0)
        .map(|p| *p as u32)
        .collect()
}

#[cfg(target_os = "macos")]
fn written_by(pid: u32) -> Vec<Open> {
    use std::{ffi::OsStr, mem::size_of, os::unix::ffi::OsStrExt};

    const FILES_WITH_PATHS: i32 = 2;
    const WRITING: u32 = 2;

    /// `vnode_fdinfowithpath` in the system's headers.
    #[repr(C)]
    struct Info {
        flags: u32,
        rest: [u32; 5],
        file: libc::vnode_info_path,
    }
    const _: () = assert!(size_of::<Info>() == 1200);

    let mut open = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; 512];
    let bytes = std::mem::size_of_val(&open) as i32;
    // SAFETY: the buffer is as long as said.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            open.as_mut_ptr().cast(),
            bytes,
        )
    };
    let n = usize::try_from(got).unwrap_or(0) / size_of::<libc::proc_fdinfo>();
    let files = open[..n.min(open.len())]
        .iter()
        .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32);
    files
        .filter_map(|f| {
            // SAFETY: zeros are a valid value for this plain record.
            let mut o: Info = unsafe { std::mem::zeroed() };
            let size = size_of::<Info>() as i32;
            // SAFETY: the record is as long as said.
            let got = unsafe {
                libc::proc_pidfdinfo(
                    pid as i32,
                    f.proc_fd,
                    FILES_WITH_PATHS,
                    (&raw mut o).cast(),
                    size,
                )
            };
            if got != size || o.flags & WRITING == 0 {
                return None;
            }
            // SAFETY: the path is a plain array of bytes, read within its own length.
            let path: &[u8] = unsafe {
                std::slice::from_raw_parts(
                    (&raw const o.file.vip_path).cast(),
                    size_of_val(&o.file.vip_path),
                )
            };
            let end = path.iter().position(|b| *b == 0)?;
            let about = &o.file.vip_vi.vi_stat;
            let file = about.vst_mode & libc::S_IFMT == libc::S_IFREG;
            (end > 0 && file).then(|| Open {
                number: f.proc_fd,
                file: Wrote {
                    path: PathBuf::from(OsStr::from_bytes(&path[..end])),
                    id: (u64::from(about.vst_dev), about.vst_ino),
                    size: about.vst_size.max(0) as u64,
                },
                made: u64::try_from(about.vst_birthtime).ok(),
                changed: about.vst_mtime.max(0) as u64,
            })
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn children(pid: u32) -> Vec<u32> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task"));
    tasks
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|t| fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|s| {
            s.split_whitespace()
                .filter_map(|p| p.parse().ok())
                .collect::<Vec<u32>>()
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn written_by(pid: u32) -> Vec<Open> {
    let open = fs::read_dir(format!("/proc/{pid}/fd"));
    open.into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let path = fs::read_link(f.path()).ok().filter(|p| p.is_absolute())?;
            let info = format!("/proc/{pid}/fdinfo/{}", f.file_name().to_str()?);
            let info = fs::read_to_string(info).ok()?;
            let flags = info.lines().find_map(|l| l.strip_prefix("flags:"))?;
            let flags = u32::from_str_radix(flags.trim(), 8).ok()?;
            let m = fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let made = m.created().ok();
            let made = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            Some(Open {
                number: f.file_name().to_str()?.parse().ok()?,
                file: Wrote {
                    path,
                    id: (m.dev(), m.ino()),
                    size: m.len(),
                },
                made: made.map(|t| t.as_secs()),
                changed: m.mtime().max(0) as u64,
            })
            .filter(|_| flags & 3 != 0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn told_by(s: &str) -> Vec<String> {
        told(&words(s), Kind::Download)
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    }

    #[test]
    fn arguments_name_the_place() {
        assert_eq!(told_by("curl -fsSLo a.zip https://x.org/b"), ["a.zip"]);
        assert_eq!(
            told_by("curl -H A:b -LO https://x.org/d/b.gz?k=1"),
            ["b.gz"]
        );
        assert_eq!(
            told_by("curl --output-dir models -O https://x.org/m.gguf"),
            ["models/m.gguf"]
        );
        assert_eq!(told_by("curl https://x.org/b.gz"), [""; 0]);
        assert_eq!(told_by("curl -o - https://x.org/b.gz"), [""; 0]);
        assert_eq!(told_by("curl -O https://x.org"), [""; 0]);
        assert_eq!(told_by("wget -O out/b.gz https://x.org/b"), ["out/b.gz"]);
        assert_eq!(told_by("hf download a/b --local-dir=here"), ["here"]);
    }

    #[test]
    fn output_names_the_place() {
        for (line, place) in [
            ("Saving to: ‘m.gguf’", "m.gguf"),
            ("[download] Destination: a talk [x].mp4", "a talk [x].mp4"),
            ("Cloning into 'harbor'...", "harbor"),
            ("Report written to ./out/report.html.", "./out/report.html"),
            ("Saved 3 images to ~/Pictures/birds", "~/Pictures/birds"),
            (
                "🍺  /opt/homebrew/Cellar/jq/1.8: 19 files, 1.4MB",
                "/opt/homebrew/Cellar/jq/1.8",
            ),
        ] {
            assert_eq!(said(line), Some(place), "{line}");
        }
        for line in [
            "Compiling serde",
            "GET /a/b.html 200",
            "listening at port 3000",
        ] {
            assert_eq!(said(line), None, "{line}");
        }
    }

    #[test]
    fn only_fresh_files_that_exist_are_shown() {
        let dir = std::env::temp_dir().join(format!("termi-landed-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("new.bin"), [1; 10]).unwrap();
        let now = crate::job::now();
        let at = |started| {
            let mut t = Trail::new(&[], Kind::Script, &dir, started);
            t.read("saved to new.bin");
            t.read("saved to missing.bin");
            t.read("saved to ./");
            t.places()
        };
        assert_eq!(
            at(now),
            [Place {
                path: dir.join("new.bin"),
                size: Some(10)
            }]
        );
        // It was there long before this command started.
        assert_eq!(at(now + 100), []);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_is_followed_when_it_gets_its_real_name() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("termi-follow-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let mut f = fs::File::create(dir.join("m.part")).unwrap();
        f.write_all(&vec![7; 400_000]).unwrap();
        let mut t = Trail::new(&[], Kind::Script, &dir, crate::job::now());
        t.watch(&[std::process::id()]);
        fs::rename(dir.join("m.part"), dir.join("m.gguf")).unwrap();
        let places = t.places();
        assert!(
            places.iter().any(|p| p.path == dir.join("m.gguf")),
            "{places:?}"
        );
        drop(f);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_seen_from_outside_is_found_again() {
        let dir = std::env::temp_dir().join(format!("termi-test-seen-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let part = dir.join("big.part");
        let mut open = fs::File::create(&part).unwrap();
        std::io::Write::write_all(&mut open, &vec![1; 300_000]).unwrap();
        let mut trail = Trail::new(&[], Kind::Download, &dir, 0);
        trail.watch(&[std::process::id()]);
        let mut wrote = trail.wrote();
        wrote.retain(|w| w.path == part);
        assert_eq!((wrote.len(), wrote[0].size), (1, 300_000));
        fs::rename(&part, dir.join("big.zip")).unwrap();
        let mut later = Trail::new(&[], Kind::Download, &dir, 0).again(&wrote);
        assert_eq!(later.places()[0].path, dir.join("big.zip"));
        fs::remove_dir_all(dir).unwrap();
    }
}
