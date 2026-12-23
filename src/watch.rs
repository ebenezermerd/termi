//! Watching while no screen is open, as a choice. A small loop starts at login and notes how busy
//! each program is, and which downloads and installs ended.
//!
//! The system starts it, and not a terminal. On a Mac it may therefore not open the user's folders
//! without asking them, so it never does: it notes what the system says about running programs, and
//! the screen looks for the files later.

use crate::{
    app::{level, HISTORY},
    config::{home, state_dir},
    heard,
    job::{self, Job},
    landed::{Trail, WORTH_SHOWING},
    procs::{Fetch, Scanner},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

/// Seconds between two looks.
const STEP: u64 = 5;
/// The most downloads and installs that are kept.
const MOST: usize = 20;
#[cfg(target_os = "macos")]
const NAME: &str = "io.github.ebenezermerd.termi.watch";
#[cfg(not(target_os = "macos"))]
const NAME: &str = "termi-watch.service";

/// How busy each program was lately. It holds no names and no commands.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Busy {
    at: u64,
    step: u64,
    /// From 0 to 255, newest last.
    bars: HashMap<String, VecDeque<u8>>,
}

fn file() -> PathBuf {
    state_dir().join("busy.json")
}

/// What was seen lately, with a bar for each second.
pub fn before(now: u64) -> HashMap<String, Vec<f32>> {
    let read = fs::read(file()).ok();
    let busy = read.and_then(|t| serde_json::from_slice(&t).ok());
    busy.map_or_else(HashMap::new, |b| spread(b, now))
}

fn spread(b: Busy, now: u64) -> HashMap<String, Vec<f32>> {
    // Something older would be shown as if it was just now.
    if now.abs_diff(b.at) > 4 * STEP || b.step == 0 {
        return HashMap::new();
    }
    let long = |bars: VecDeque<u8>| -> Vec<f32> {
        let each = bars.iter().map(|v| f32::from(*v) / 255.0);
        // Each number is the average of its seconds.
        let all: Vec<f32> = each
            .flat_map(|v| std::iter::repeat_n(v, b.step.min(60) as usize))
            .collect();
        all[all.len().saturating_sub(HISTORY)..].to_vec()
    };
    b.bars.into_iter().map(|(k, v)| (k, long(v))).collect()
}

impl Busy {
    fn note(&mut self, all: impl Iterator<Item = (String, f32)>, now: u64) {
        // The computer slept, so what came before is not the time just before now.
        let slept = now.abs_diff(self.at) > 3 * STEP;
        let mut bars = HashMap::new();
        for (key, cpu) in all {
            let mut b = self.bars.remove(&key).unwrap_or_default();
            if slept {
                // The average over the time asleep says nothing either.
                b.clear();
            } else {
                b.push_back((level(cpu) * 255.0).round() as u8);
            }
            while b.len() as u64 * STEP > HISTORY as u64 {
                b.pop_front();
            }
            bars.insert(key, b);
        }
        *self = Busy {
            at: now,
            step: STEP,
            bars,
        };
    }
}

/// The record of one that ended.
fn record(f: Fetch, trail: &Trail, now: u64) -> Option<Job> {
    let wrote = trail.wrote();
    // An answer that was only looked at left nothing behind, except in the notes of an AI tool.
    let real = wrote.iter().any(|w| w.size >= WORTH_SHOWING);
    if !real && !heard::keeps(&f.command, f.kind, None) {
        return None;
    }
    let mut id = DefaultHasher::new();
    // The same command again takes the place of the earlier one.
    (&f.command, &f.folder).hash(&mut id);
    Some(Job {
        id: format!("1-{}", id.finish()),
        command: heard::hidden(f.command),
        folder: f.folder,
        pid: f.pid,
        started: f.start,
        last_output: now,
        ended: Some(now),
        by: f.by,
        watched: true,
        wrote,
        ..Job::default()
    })
}

fn keep_record(j: &Job) {
    let _ = j.save();
    let mut all = job::read_all();
    all.retain(|j| j.watched);
    all.sort_by_key(|j| std::cmp::Reverse(j.ended));
    all.iter().skip(MOST).for_each(Job::remove);
}

/// What tells two versions of a program apart.
fn version(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).ok()?.modified().ok()
}

/// Watches until the system stops it, or until termi was removed or replaced.
pub fn watch() {
    let program = env::current_exe().unwrap_or_default();
    let began = version(&program);
    let mut scanner = Scanner::default();
    let mut busy = Busy::default();
    let mut fetches: HashMap<(u32, u64), (Fetch, Trail)> = HashMap::new();
    let mut missing = false;
    for round in 0u64.. {
        let start = Instant::now();
        let (items, found) = scanner.glance();
        let now = job::now();
        let running = items.into_iter().filter(|i| i.running());
        busy.note(running.map(|i| (i.key, i.cpu)), now);
        for f in found {
            let (_, trail) = fetches.entry((f.pid, f.start)).or_insert_with(|| {
                let trail = Trail::new(&[], f.kind, &f.folder, f.start);
                (f.clone(), trail)
            });
            trail.watch(&f.family);
        }
        let over: Vec<(u32, u64)> = fetches
            .keys()
            .filter(|k| !scanner.lives(k.0, k.1))
            .copied()
            .collect();
        for k in over {
            let Some((f, trail)) = fetches.remove(&k) else {
                continue;
            };
            if let Some(j) = record(f, &trail, now) {
                keep_record(&j);
            }
        }
        if round % 2 == 1 && job::make_dir().is_ok() {
            if let Ok(text) = serde_json::to_vec(&busy) {
                let _ = job::write(&file(), &text);
            }
        }
        if round % 720 == 0 {
            job::tidy();
        }
        if round % 12 == 0 {
            match version(&program) {
                // While it is being replaced, it is gone for a moment.
                None if missing => return,
                None => missing = true,
                // The system starts it again, and that is then the new one.
                v if v != began => std::process::exit(1),
                _ => missing = false,
            }
        }
        thread::sleep(Duration::from_secs(STEP).saturating_sub(start.elapsed()));
    }
}

/// Where the user's own places differ from the usual ones. The system does not know them.
fn places() -> Vec<(&'static str, String)> {
    ["XDG_STATE_HOME", "XDG_CONFIG_HOME"]
        .into_iter()
        .filter_map(|k| Some((k, env::var(k).ok().filter(|v| v.starts_with('/'))?)))
        .collect()
}

#[cfg(target_os = "macos")]
fn entry() -> PathBuf {
    home().join(format!("Library/LaunchAgents/{NAME}.plist"))
}

#[cfg(not(target_os = "macos"))]
fn entry() -> PathBuf {
    let folder = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    folder
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
        .join("systemd/user")
        .join(NAME)
}

#[cfg(any(target_os = "macos", test))]
fn agent(name: &str, program: &str, places: &[(&str, String)]) -> String {
    let safe = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let places: String = places
        .iter()
        .map(|(k, v)| format!("<key>{k}</key><string>{}</string>", safe(v)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>{name}</string>
	<key>ProgramArguments</key>
	<array><string>{}</string><string>watch</string><string>now</string></array>
	<key>EnvironmentVariables</key><dict>{places}</dict>
	<key>RunAtLoad</key><true/>
	<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
	<key>ProcessType</key><string>Background</string>
</dict>
</plist>
"#,
        safe(program)
    )
}

/// The program that such a file starts.
#[cfg(any(target_os = "macos", test))]
fn agent_program(text: &str) -> Option<String> {
    let safe = text
        .split_once("<array><string>")?
        .1
        .split_once("</string>")?
        .0;
    let plain = safe.replace("&lt;", "<").replace("&gt;", ">");
    Some(plain.replace("&amp;", "&"))
}

#[cfg(any(not(target_os = "macos"), test))]
fn unit_program(text: &str) -> Option<String> {
    let safe = text
        .split_once("ExecStart=\"")?
        .1
        .split_once("\" watch now")?
        .0;
    let mut out = String::new();
    let mut all = safe.chars();
    while let Some(c) = all.next() {
        // Each of these stands before the character that is meant.
        out.push(match c {
            '\\' | '%' | '$' => all.next()?,
            c => c,
        });
    }
    Some(out)
}

#[cfg(any(not(target_os = "macos"), test))]
fn unit(program: &str, places: &[(&str, String)]) -> String {
    let safe = |s: &str| {
        s.replace('\\', r"\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    };
    let places: String = places
        .iter()
        .map(|(k, v)| format!("Environment=\"{k}={}\"\n", safe(v)))
        .collect();
    format!(
        "[Unit]\nDescription=termi, watching in the background\n\n\
         [Service]\nExecStart=\"{}\" watch now\n{places}Restart=on-failure\nRestartSec=10\nNice=10\n\n\
         [Install]\nWantedBy=default.target\n",
        safe(program).replace('$', "$$")
    )
}

fn ask(program: &str, args: &[&str]) -> io::Result<ExitStatus> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

fn works(program: &str, args: &[&str]) -> bool {
    ask(program, args).is_ok_and(|s| s.success())
}

/// Tries for a few seconds, because the system needs a moment to stop the one before.
fn soon(act: impl Fn() -> bool) -> bool {
    (0..20).any(|n| {
        if n > 0 {
            thread::sleep(Duration::from_millis(300));
        }
        act()
    })
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;

    fn user() -> String {
        // SAFETY: getuid cannot fail.
        format!("gui/{}", unsafe { libc::getuid() })
    }

    fn mine() -> String {
        format!("{}/{NAME}", user())
    }

    pub fn text(program: &str) -> String {
        agent(NAME, program, &places())
    }

    pub fn program(text: &str) -> Option<String> {
        agent_program(text)
    }

    pub fn has_it() -> bool {
        works("launchctl", &["print", &mine()])
    }

    pub fn start() -> bool {
        let path = entry();
        works("launchctl", &["enable", &mine()]);
        soon(|| {
            works(
                "launchctl",
                &["bootstrap", &user(), &path.to_string_lossy()],
            )
        })
    }

    pub fn stop() -> bool {
        !has_it() || {
            works("launchctl", &["bootout", &mine()]);
            soon(|| !has_it())
        }
    }

    pub fn forget() {}
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::*;

    fn tell(args: &[&str]) -> bool {
        works("systemctl", &[&["--user"], args].concat())
    }

    pub fn text(program: &str) -> String {
        unit(program, &places())
    }

    pub fn program(text: &str) -> Option<String> {
        unit_program(text)
    }

    pub fn has_it() -> bool {
        tell(&["is-active", NAME])
    }

    pub fn start() -> bool {
        tell(&["daemon-reload"]) && tell(&["enable", "--now", NAME])
    }

    pub fn stop() -> bool {
        tell(&["disable", "--now", NAME]);
        soon(|| !has_it())
    }

    pub fn forget() {
        tell(&["daemon-reload"]);
    }
}

/// Whether the system runs it, and the termi that it runs is still there. The user can also turn it
/// off in the settings of the system.
pub fn on() -> bool {
    let text = fs::read_to_string(entry()).unwrap_or_default();
    system::program(&text).is_some_and(|p| Path::new(&p).exists()) && system::has_it()
}

/// Starts watching now and at each login, or stops it for good.
pub fn keep(yes: bool) -> Result<(), String> {
    let path = entry();
    let program = env::current_exe().map_err(|e| e.to_string())?;
    if yes && !program.ends_with("termi") {
        return Err("The program must be called termi.".into());
    }
    if path.exists() && !system::stop() {
        return Err("The system did not stop the watching. Try again.".into());
    }
    let clear = || {
        let gone = fs::remove_file(&path);
        system::forget();
        let _ = fs::remove_file(file());
        match gone {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                Err(format!("{}: {e}", path.display()))
            }
            _ => Ok(()),
        }
    };
    if !yes {
        return clear();
    }
    let write = || {
        fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
        fs::write(&path, system::text(&program.to_string_lossy()))
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    if system::start() {
        return Ok(());
    }
    clear()?;
    Err("The system did not start the watching. Nothing was changed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::known::Kind;

    fn one(key: &str, cpu: f32) -> std::iter::Once<(String, f32)> {
        std::iter::once((key.to_string(), cpu))
    }

    #[test]
    fn the_past_has_a_bar_for_each_second() {
        let mut b = Busy::default();
        b.note(one("a", 50.0), 1000);
        assert!(b.bars["a"].is_empty(), "the first reading says nothing");
        for n in 1..=100 {
            b.note(one("a", if n > 98 { 100.0 } else { 0.0 }), 1000 + n * STEP);
        }
        let end = 1000 + 100 * STEP;
        let all = spread(
            serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap(),
            end + 8,
        );
        assert_eq!(all["a"].len(), HISTORY);
        assert_eq!(all["a"][HISTORY - 10..], [1.0; 10]);
        assert_eq!(all["a"][HISTORY - 11], 0.0);
        assert!(
            spread(b, end + 60).is_empty(),
            "old news is not shown as new"
        );
    }

    #[test]
    fn sleep_and_ended_programs_leave_nothing_behind() {
        let mut b = Busy::default();
        b.note(one("a", 0.0), 1000);
        b.note(one("a", 50.0), 1005);
        assert_eq!(b.bars["a"].len(), 1);
        b.note(one("a", 50.0), 9000);
        assert!(b.bars["a"].is_empty());
        b.note(one("b", 50.0), 9005);
        assert!(!b.bars.contains_key("a"));
    }

    fn fetch(command: &str) -> Fetch {
        Fetch {
            pid: 7,
            start: 100,
            command: command.split(' ').map(String::from).collect(),
            kind: Kind::Download,
            folder: "/code".into(),
            by: "Terminal".into(),
            family: vec![7],
        }
    }

    #[test]
    fn only_what_leaves_files_gets_a_record() {
        let none = Trail::new(&[], Kind::Download, Path::new("/code"), 100);
        assert_eq!(record(fetch("curl https://x.org/a"), &none, 200), None);
        let j = record(fetch("curl -O https://me:key@x.org/a.zip"), &none, 200).unwrap();
        assert_eq!(j.command[2], "https://…@x.org/a.zip");
        assert_eq!((j.started, j.ended, j.exit), (100, Some(200), None));
        let again = record(fetch("curl -O https://me:key@x.org/a.zip"), &none, 300).unwrap();
        assert_eq!(j.id, again.id);
    }

    #[test]
    fn odd_names_survive_in_the_files_of_the_system() {
        let place = [("XDG_STATE_HOME", "/a & b".to_string())];
        let a = agent("x.y", "/Me & <you>/termi", &place);
        assert!(a.contains("<string>/Me &amp; &lt;you&gt;/termi</string>"));
        assert!(a.contains("<key>XDG_STATE_HOME</key><string>/a &amp; b</string>"));
        assert_eq!(agent_program(&a).unwrap(), "/Me & <you>/termi");
        let u = unit("/a b/100%/$x/termi", &place);
        assert!(u.contains("ExecStart=\"/a b/100%%/$$x/termi\" watch now\n"));
        assert_eq!(unit_program(&u).unwrap(), "/a b/100%/$x/termi");
        assert!(u.contains("Environment=\"XDG_STATE_HOME=/a & b\"\n"));
    }
}
