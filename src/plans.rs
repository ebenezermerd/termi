//! Jobs that start by themselves at set times: cron, launchd on a Mac, systemd on Linux.
//!
//! termi only reads these. It never changes a schedule.

use crate::{
    config::{home, state_dir},
    job::{self, Job},
    known,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

const DAY: u64 = 86_400;
/// The names `Job::by` has for work that nobody started by hand.
pub const TIMERS: [&str; 3] = ["cron", "launchd", "systemd"];
/// How many past runs are shown.
pub const PAST: usize = 14;

/// How one past run went.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Run {
    Good,
    Failed,
    /// It should have started and did not.
    Missed,
}

/// One past run.
#[derive(Clone, PartialEq, Debug)]
pub struct Past {
    pub at: u64,
    pub run: Run,
    /// The last thing it printed, or the error.
    pub last: String,
}

impl Past {
    pub fn line(&self, now: u64) -> String {
        let text = match self.run {
            Run::Missed => "did not start",
            _ if self.last.is_empty() => "printed nothing",
            _ => &self.last,
        };
        format!("{}  {text}", stamp(self.at, now))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    /// Tells it apart from the others.
    pub id: String,
    pub command: Vec<String>,
    pub folder: Option<PathBuf>,
    pub by: &'static str,
    /// Such as "every day at 02:00".
    pub words: String,
    pub times: Times,
    /// When it runs next, if that can be known.
    pub next: Option<u64>,
    /// The error it last ended with. 0 means it went well.
    pub last_exit: Option<i32>,
    /// Whether its command goes through `termi run`, so that past runs are known.
    pub followed: bool,
    /// Past runs, newest last.
    pub past: Vec<Past>,
}

impl Plan {
    /// Changes when the schedule does.
    fn key(&self) -> String {
        format!("{} {} {:?}", self.by, self.id, self.times)
    }

    pub fn trouble(&self) -> bool {
        self.last_exit.is_some_and(|c| c != 0)
            || self.past.last().is_some_and(|p| p.run != Run::Good)
    }

    /// Whether this job was one of its runs.
    pub fn ran(&self, j: &Job) -> bool {
        // cron starts in the home folder, launchd at the top.
        let folder = match (&self.folder, self.by) {
            (Some(f), _) => f.canonicalize().unwrap_or_else(|_| f.clone()),
            (None, "launchd") => PathBuf::from("/"),
            (None, _) => home(),
        };
        // A shell replaces words with these signs, so from there on nothing can be compared.
        let open = |w: &String| w.contains(['$', '`', '*', '?']);
        let known = self.command.iter().position(open);
        let same = match known {
            Some(0) => false,
            Some(n) => j.command.starts_with(&self.command[..n]),
            None => j.command == self.command,
        };
        self.followed && same && j.folder == folder && TIMERS.contains(&j.by.as_str())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Times {
    /// It runs when any of these fits.
    At(Vec<Cron>),
    /// Seconds between two runs.
    Every(u64),
    /// Only its timer knows.
    Told,
}

impl Times {
    fn next(&self, now: u64) -> Option<u64> {
        let Times::At(all) = self else { return None };
        // Four years and a day reach every 29 February.
        (0..1462).find_map(|d| {
            let day = Day::from(now, d);
            all.iter()
                .flat_map(|c| c.on(&day))
                .filter(|t| *t > now)
                .min()
        })
    }

    /// The latest times it should have run, newest last.
    fn before(&self, now: u64, since: u64) -> Vec<u64> {
        let Times::At(all) = self else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for d in 0..=(now.saturating_sub(since) / DAY + 1) as i32 {
            let day = Day::from(now, -d);
            found.extend(all.iter().flat_map(|c| c.on(&day)));
            if found.iter().filter(|t| **t <= now).count() > PAST {
                break;
            }
        }
        found.retain(|t| *t <= now && *t >= since);
        found.sort_unstable();
        found.dedup();
        found.split_off(found.len().saturating_sub(PAST))
    }
}

/// One day on the clock of this computer.
struct Day(libc::tm);

impl Day {
    fn from(now: u64, days: i32) -> Day {
        let mut tm = local(now);
        tm.tm_mday += days;
        // Noon exists on every day, whatever the clocks do at night.
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (12, 0, 0, -1);
        // SAFETY: `tm` is a valid value that mktime may correct in place.
        unsafe { libc::mktime(&mut tm) };
        Day(tm)
    }

    fn at(&self, hour: i32, min: i32) -> u64 {
        let mut tm = self.0;
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (hour, min, 0, -1);
        // SAFETY: as above.
        unsafe { libc::mktime(&mut tm) as u64 }
    }
}

fn local(at: u64) -> libc::tm {
    let at = at as libc::time_t;
    // SAFETY: a zeroed tm is valid, and both pointers live through the call.
    unsafe {
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut tm);
        tm
    }
}

/// A moment in words short enough for a card.
pub fn moment(at: u64, now: u64) -> String {
    let tm = local(at);
    let clock = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    match at.saturating_sub(now) {
        s if s < DAY => format!("at {clock}"),
        s if s < 6 * DAY => format!("{} {clock}", &DAYS[tm.tm_wday as usize % 7][..3]),
        s => format!("in {} days", s / DAY),
    }
}

/// A moment in the past.
fn stamp(at: u64, now: u64) -> String {
    let tm = local(at);
    let day = match now.saturating_sub(at) {
        s if s < 6 * DAY => DAYS[tm.tm_wday as usize % 7][..3].to_string(),
        _ => {
            let month = MONTHS[(tm.tm_mon as usize + 1) % 13];
            format!(
                "{} {}{}",
                tm.tm_mday,
                month[..1].to_uppercase(),
                &month[1..]
            )
        }
    };
    format!("{day} {:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// One line of a crontab, as bits for the values that fit.
#[derive(Clone, PartialEq, Debug)]
pub struct Cron {
    min: u64,
    hour: u64,
    day: u64,
    month: u64,
    week: u64,
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 13] = [
    "", "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const ALL_DAYS: u64 = 0xFFFF_FFFE;
const ALL_WEEK: u64 = 0x7F;

fn field(text: &str, low: u32, high: u32) -> Option<u64> {
    let value = |s: &str| -> Option<u32> {
        s.parse().ok().or_else(|| {
            let s = s.to_ascii_lowercase();
            let day = DAYS.iter().position(|d| d[..3].to_ascii_lowercase() == s);
            let month = MONTHS.iter().position(|m| *m == s);
            Some(if high == 7 { day? } else { month? } as u32)
        })
    };
    let mut bits = 0;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<usize>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (low, high),
            Some((a, b)) => (value(a)?, value(b)?),
            None if step > 1 => (value(range)?, high),
            None => (value(range)?, value(range)?),
        };
        if from < low || to > high || from > to {
            return None;
        }
        for v in (from..=to).step_by(step) {
            bits |= 1 << v;
        }
    }
    Some(bits)
}

/// The only value that fits.
fn single(bits: u64) -> Option<u32> {
    (bits.count_ones() == 1).then(|| bits.trailing_zeros())
}

impl Cron {
    pub fn parse(text: &str) -> Option<Cron> {
        let text = match text {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            t => t,
        };
        let f: Vec<&str> = text.split_whitespace().collect();
        let [min, hour, day, month, week] = f[..] else {
            return None;
        };
        let week = field(week, 0, 7)?;
        Some(Cron {
            min: field(min, 0, 59)?,
            hour: field(hour, 0, 23)?,
            day: field(day, 1, 31)?,
            month: field(month, 1, 12)?,
            // Both 0 and 7 are Sunday.
            week: (week | week >> 7) & ALL_WEEK,
        })
    }

    /// From the way launchd writes it, where a missing entry means any.
    fn from_plist(v: &Value) -> Option<Cron> {
        let get = |k: &str| match v.get(k) {
            None => Some("*".to_string()),
            Some(n) => n.as_u64().map(|n| n.to_string()),
        };
        Cron::parse(&format!(
            "{} {} {} {} {}",
            get("Minute")?,
            get("Hour")?,
            get("Day")?,
            get("Month")?,
            get("Weekday")?
        ))
    }

    fn on(&self, day: &Day) -> Vec<u64> {
        let has = |bits: u64, v: i32| bits >> v & 1 == 1;
        let (by_day, by_week) = (self.day != ALL_DAYS, self.week != ALL_WEEK);
        let (d, w) = (has(self.day, day.0.tm_mday), has(self.week, day.0.tm_wday));
        // With both given, either one is enough.
        let fits = if by_day && by_week { d || w } else { d && w };
        if !fits || !has(self.month, day.0.tm_mon + 1) {
            return Vec::new();
        }
        (0..24)
            .filter(|h| has(self.hour, *h))
            .flat_map(|h| (0..60).map(move |m| (h, m)))
            .filter(|(_, m)| has(self.min, *m))
            .map(|(h, m)| day.at(h, m))
            .collect()
    }

    /// The schedule in words, when there are short ones.
    fn words(&self) -> Option<String> {
        const HOURS: u64 = (1 << 24) - 1;
        const MINUTES: u64 = (1 << 60) - 1;
        let any_day = self.day == ALL_DAYS;
        let any_week = self.week == ALL_WEEK;
        let any_month = self.month == 0x1FFE;
        if !any_month {
            return None;
        }
        if self.hour == HOURS && any_day && any_week {
            if self.min == MINUTES {
                return Some("every minute".into());
            }
            if let Some(m) = single(self.min) {
                return Some(match m {
                    0 => "every hour".into(),
                    m => format!("every hour, {m} minutes past"),
                });
            }
            let step = (2..=30).find(|s| {
                60 % s == 0 && self.min == (0..60).step_by(*s).fold(0, |b, m| b | 1 << m)
            })?;
            return Some(format!("every {step} minutes"));
        }
        let at = format!("{:02}:{:02}", single(self.hour)?, single(self.min)?);
        match (any_day, any_week) {
            (true, true) => Some(format!("every day at {at}")),
            (true, false) if self.week == 0b011_1110 => Some(format!("every weekday at {at}")),
            (true, false) => {
                let day = DAYS[single(self.week)? as usize];
                Some(format!("every {day} at {at}"))
            }
            (false, true) => Some(format!(
                "on day {} of each month at {at}",
                single(self.day)?
            )),
            _ => None,
        }
    }
}

/// What a command line of a schedule really runs.
struct Line {
    command: Vec<String>,
    folder: Option<PathBuf>,
    followed: bool,
}

fn line(mut words: Vec<String>) -> Line {
    // `sh -c "..."` holds the real one inside.
    let shell = words
        .first()
        .is_some_and(|w| known::SHELLS.contains(&known::program(std::slice::from_ref(w)).as_str()));
    if shell {
        if let Some(n) = words
            .iter()
            .position(|w| w.starts_with('-') && w.ends_with('c'))
        {
            if let Some(inner) = words.get(n + 1) {
                words = split(inner);
            }
        }
    }
    let mut folder = None;
    if words.len() > 3 && words[0] == "cd" && words[2] == "&&" {
        let at_home = ["~/", "$HOME/"]
            .iter()
            .find_map(|h| words[1].strip_prefix(h));
        let to = at_home.map_or_else(|| PathBuf::from(&words[1]), |rest| home().join(rest));
        folder = Some(to).filter(|p| p.is_absolute());
        words.drain(..3);
    }
    let settings = words
        .iter()
        .take_while(|w| w.contains('=') && !w.starts_with(['-', '/', '=']))
        .count();
    words.drain(..settings);
    let ends = |w: &String| {
        matches!(w.as_str(), "&&" | "||" | ";" | "|" | "&")
            || w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
                .starts_with(['>', '<'])
    };
    if let Some(n) = words.iter().position(ends) {
        words.truncate(n);
    }
    let followed = words.len() > 2 && known::program(&words[..1]) == "termi" && words[1] == "run";
    if followed {
        words.drain(..2);
    }
    let home = home().to_string_lossy().into_owned();
    for w in &mut words {
        if let Some(rest) = w.strip_prefix("~/") {
            *w = format!("{home}/{rest}");
        }
        *w = w
            .replace("${HOME}", &home)
            .replace("$HOME/", &format!("{home}/"));
    }
    Line {
        command: words,
        folder,
        followed,
    }
}

/// Splits a command into words, the way a shell does for simple ones.
fn split(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None | Some('"'), '\\') => word.get_or_insert_default().extend(chars.next()),
            (None, c) if c.is_whitespace() => all.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    all
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn crontab(text: &str) -> Vec<Plan> {
    let mut all: Vec<Plan> = Vec::new();
    for l in text.lines().map(str::trim) {
        let fields = if l.starts_with('@') { 1 } else { 5 };
        let mut at = 0;
        for _ in 0..fields {
            let rest = &l[at..];
            let start = rest.len() - rest.trim_start().len();
            let end = rest[start..].find(char::is_whitespace);
            at += start + end.unwrap_or(rest.len() - start);
        }
        let (when, rest) = l.split_at(at);
        // Comments and settings such as `SHELL=/bin/sh` are not times.
        let Some(cron) = Cron::parse(when) else {
            continue;
        };
        // After a bare percent sign comes what the command reads.
        let end = rest
            .char_indices()
            .find(|(n, c)| *c == '%' && !rest[..*n].ends_with('\\'))
            .map_or(rest.len(), |p| p.0);
        let run = line(split(&rest[..end]));
        if run.command.is_empty() {
            continue;
        }
        let words = cron
            .words()
            .unwrap_or_else(|| format!("at the times \"{when}\""));
        let same = all.iter().filter(|p| p.id.starts_with(l)).count();
        all.push(Plan {
            id: format!("{l}{}", "+".repeat(same)),
            command: run.command,
            folder: run.folder,
            by: "cron",
            words,
            times: Times::At(vec![cron]),
            next: None,
            last_exit: None,
            followed: run.followed,
            past: Vec::new(),
        });
    }
    all
}

fn span(s: u64) -> String {
    let (n, unit) = match s {
        s if s % DAY == 0 => (s / DAY, "day"),
        s if s % 3600 == 0 => (s / 3600, "hour"),
        s if s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    if n == 1 {
        format!("every {unit}")
    } else {
        format!("every {n} {unit}s")
    }
}

/// A launchd agent, when it runs at set times. The rest are ordinary background programs.
fn agent(v: &Value) -> Option<Plan> {
    let id = v.get("Label")?.as_str()?.to_string();
    let times = if let Some(at) = v.get("StartCalendarInterval") {
        let all = at
            .as_array()
            .map_or_else(|| vec![at], |a| a.iter().collect());
        let all: Option<Vec<Cron>> = all.into_iter().map(Cron::from_plist).collect();
        Times::At(all.filter(|a| !a.is_empty())?)
    } else {
        Times::Every(v.get("StartInterval")?.as_u64().filter(|s| *s > 0)?)
    };
    let words = match &times {
        Times::At(all) if all.len() == 1 => all[0].words().unwrap_or_else(|| "at set times".into()),
        Times::Every(s) => span(*s),
        _ => "at set times".into(),
    };
    let mut command: Vec<String> = v
        .get("ProgramArguments")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |a| {
            a.iter()
                .filter_map(|s| Some(s.as_str()?.to_string()))
                .collect()
        });
    if command.is_empty() {
        command.push(v.get("Program")?.as_str()?.to_string());
    }
    let run = line(command);
    let folder = v.get("WorkingDirectory").and_then(Value::as_str);
    Some(Plan {
        id,
        command: run.command,
        folder: folder.map(PathBuf::from).or(run.folder),
        by: "launchd",
        words,
        times,
        next: None,
        last_exit: None,
        followed: run.followed,
        past: Vec::new(),
    })
    .filter(|p| !p.command.is_empty())
}

/// How often launchd ran something, and the error it last ended with.
fn counts(text: &str) -> (Option<u64>, Option<i32>) {
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(k)?.trim().strip_prefix("= "))
    };
    let exit = get("last exit code").and_then(|s| s.split(':').next()?.trim().parse().ok());
    (get("runs").and_then(|s| s.parse().ok()), exit)
}

/// Timers of the user as `systemctl` lists them.
fn timers(text: &str) -> Vec<Plan> {
    let Ok(Value::Array(all)) = serde_json::from_str(text) else {
        return Vec::new();
    };
    all.iter()
        .filter_map(|v| {
            let unit = v.get("activates")?.as_str()?;
            let next = v.get("next").and_then(Value::as_u64).filter(|n| *n > 0);
            Some(Plan {
                id: v.get("unit")?.as_str()?.to_string(),
                command: vec![unit.trim_end_matches(".service").to_string()],
                folder: None,
                by: "systemd",
                words: "when its timer says so".into(),
                times: Times::Told,
                next: next.map(|n| n / 1_000_000),
                last_exit: None,
                followed: false,
                past: Vec::new(),
            })
        })
        .collect()
}

/// Fills in what a systemd timer starts, from `systemctl show`.
fn service(p: &mut Plan, text: &str) {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
    let command = get("ExecStart=")
        .and_then(|l| l.split_once("argv[]="))
        .and_then(|(_, l)| l.split(" ;").next());
    let Some(command) = command else { return };
    let run = line(split(command));
    if run.command.is_empty() {
        return;
    }
    let folder = get("WorkingDirectory=").filter(|f| f.starts_with('/'));
    p.folder = folder.map(PathBuf::from).or(run.folder);
    p.followed = run.followed;
    p.command = run.command;
}

/// How the runs that termi followed went. Only from `since` on is it known when they were due.
fn past(p: &Plan, jobs: &[Job], since: u64, now: u64) -> Vec<Past> {
    let mut runs: Vec<&Job> = jobs.iter().filter(|j| p.ran(j)).collect();
    runs.sort_by_key(|j| j.started);
    let Some(first) = runs.first() else {
        return Vec::new();
    };
    let mut all: Vec<Past> = runs
        .iter()
        .filter(|j| j.ended.is_some())
        .map(|j| {
            let last = j.tail.iter().rfind(|l| !l.trim().is_empty());
            let last = last.map_or("", |l| l.trim());
            let (run, last) = match j.exit {
                Some(c) if j.failed() => (Run::Failed, format!("failed with error {c}. {last}")),
                _ => (Run::Good, last.to_string()),
            };
            Past {
                at: j.started,
                run,
                last,
            }
        })
        .collect();
    let due = p.times.before(now, since.max(first.started));
    for (n, at) in due.iter().enumerate() {
        let until = due.get(n + 1).copied().unwrap_or(u64::MAX);
        // A computer that wakes up late still starts it, which is not a miss.
        let ran = |j: &&Job| j.started + 5 >= *at && j.started + 5 < until;
        if now - at > 120 && !runs.iter().any(ran) {
            all.push(Past {
                at: *at,
                run: Run::Missed,
                last: String::new(),
            });
        }
    }
    all.sort_by_key(|p| p.at);
    all.split_off(all.len().saturating_sub(PAST))
}

/// When each schedule was first seen, so that a new one is not blamed for the time before it.
fn first_seen(all: &[Plan], now: u64) -> HashMap<String, u64> {
    let path = state_dir().join("schedules.json");
    let old: HashMap<String, u64> = std::fs::read(&path)
        .ok()
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default();
    let new: HashMap<String, u64> = all
        .iter()
        .filter(|p| p.followed)
        .map(|p| {
            let key = p.key();
            let at = old.get(&key).copied().unwrap_or(now);
            (key, at)
        })
        .collect();
    if new != old && job::make_dir().is_ok() {
        if let Ok(text) = serde_json::to_vec(&new) {
            // Without it, misses are only counted from the next start on.
            let _ = std::fs::write(path, text);
        }
    }
    new
}

#[derive(Default)]
pub struct Reader {
    /// How often each agent had run, and when that number last went up.
    seen: HashMap<String, (u64, Option<u64>)>,
}

impl Reader {
    pub fn read(&mut self) -> Vec<Plan> {
        let now = job::now();
        let mut all = output("crontab", &["-l"]).map_or_else(Vec::new, |t| crontab(&t));
        if cfg!(target_os = "macos") {
            all.extend(self.agents(&home().join("Library/LaunchAgents"), now));
        } else {
            let args = ["--user", "list-timers", "--output=json", "--no-pager"];
            let mut found = output("systemctl", &args).map_or_else(Vec::new, |t| timers(&t));
            for p in &mut found {
                let unit = format!("{}.service", p.command[0]);
                let args = ["--user", "show", "-p", "ExecStart,WorkingDirectory", &unit];
                if let Some(text) = output("systemctl", &args) {
                    service(p, &text);
                }
            }
            all.extend(found);
        }
        let jobs = if all.iter().any(|p| p.followed) {
            job::read_all()
        } else {
            Vec::new()
        };
        let since = first_seen(&all, now);
        for p in &mut all {
            p.next = p.next.or_else(|| p.times.next(now));
            if p.followed {
                let since = since.get(&p.key()).copied().unwrap_or(now);
                p.past = past(p, &jobs, since, now);
            }
        }
        all
    }

    fn agents(&mut self, folder: &Path, now: u64) -> Vec<Plan> {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        // SAFETY: getuid cannot fail.
        let user = unsafe { libc::getuid() };
        files
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|x| x == "plist"))
            .filter_map(|path| {
                let json = output(
                    "plutil",
                    &["-convert", "json", "-o", "-", "--", path.to_str()?],
                )?;
                let mut p = agent(&serde_json::from_str(&json).ok()?)?;
                // One that is not loaded never runs.
                let text = output("launchctl", &["print", &format!("gui/{user}/{}", p.id)])?;
                let (runs, exit) = counts(&text);
                p.last_exit = exit;
                if let (Times::Every(s), Some(n)) = (&p.times, runs) {
                    let seen = self.seen.entry(p.id.clone()).or_insert((n, None));
                    if seen.0 != n {
                        *seen = (n, Some(now));
                    }
                    p.next = seen.1.map(|at| at + s).filter(|t| *t > now);
                }
                Some(p)
            })
            .collect()
    }
}

/// Reads the schedules in the background from time to time.
#[derive(Clone, Default)]
pub struct Watcher(Arc<Mutex<Vec<Plan>>>);

impl Watcher {
    pub fn start() -> Watcher {
        let w = Watcher::default();
        let shared = w.clone();
        thread::spawn(move || {
            let mut reader = Reader::default();
            loop {
                let found = reader.read();
                *shared.0.lock().unwrap_or_else(PoisonError::into_inner) = found;
                thread::sleep(Duration::from_secs(20));
            }
        });
        w
    }

    pub fn found(&self) -> Vec<Plan> {
        let mut all = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let now = job::now();
        for p in &mut all {
            if p.next.is_some_and(|t| t <= now) {
                p.next = p.times.next(now);
            }
        }
        all
    }
}

/// A made up one, for the picture next to the settings.
pub fn example() -> Plan {
    let mut p = crontab("0 2 * * * termi run ./backup.sh\n").remove(0);
    p.past = (0..PAST as u64)
        .map(|n| Past {
            at: job::now().saturating_sub((PAST as u64 - n) * DAY),
            run: if n == 9 { Run::Missed } else { Run::Good },
            last: "copied 312 files".into(),
        })
        .collect();
    p
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn nightly() -> Plan {
        crontab("0 2 * * * cd /code/notes && termi run ./backup.sh --all >> backup.log 2>&1\n")
            .remove(0)
    }

    #[test]
    fn a_crontab_becomes_plans() {
        let all = crontab(
            "# mine\nSHELL=/bin/sh\n*/15 9-17 * * mon-fri /usr/bin/sync --a 'b c'%input\n\
             @hourly tidy\n@reboot start-me\nbad line here\n5 * * * * A=1 tick\n",
        );
        let what: Vec<(Vec<String>, &str)> = all
            .iter()
            .map(|p| (p.command.clone(), p.words.as_str()))
            .collect();
        assert_eq!(what[0].0, ["/usr/bin/sync", "--a", "b c"]);
        assert_eq!(what[0].1, "at the times \"*/15 9-17 * * mon-fri\"");
        assert_eq!((what[1].0[0].as_str(), what[1].1), ("tidy", "every hour"));
        assert_eq!(what[2].0, ["tick"]);
        assert_eq!(what.len(), 3);

        let p = nightly();
        assert_eq!(p.command, ["./backup.sh", "--all"]);
        assert_eq!(p.folder, Some("/code/notes".into()));
        assert!(p.followed && p.words == "every day at 02:00");
    }

    #[test]
    fn schedules_read_as_words() {
        for (text, words) in [
            ("* * * * *", Some("every minute")),
            ("*/10 * * * *", Some("every 10 minutes")),
            ("30 7 * * 1-5", Some("every weekday at 07:30")),
            ("0 9 * * 7", Some("every Sunday at 09:00")),
            ("0 9 1 * *", Some("on day 1 of each month at 09:00")),
            ("0 9 1 6 *", None),
        ] {
            assert_eq!(
                Cron::parse(text).unwrap().words().as_deref(),
                words,
                "{text}"
            );
        }
        for bad in [
            "61 * * * *",
            "* * * *",
            "a b c d e",
            "*/0 * * * *",
            "9-3 * * * *",
        ] {
            assert_eq!(Cron::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_next_time_is_on_the_clock_here() {
        let now = job::now();
        let next = |s: &str| Times::At(vec![Cron::parse(s).unwrap()]).next(now);
        let t = next("0 2 * * *").unwrap();
        let tm = local(t);
        assert_eq!((tm.tm_hour, tm.tm_min), (2, 0));
        // Two hours more or less, for days when the clocks change.
        assert!(t > now && t - now <= 26 * 3600);
        assert_eq!(local(next("0 12 29 2 *").unwrap()).tm_mday, 29);
        assert_eq!(next("0 12 31 2 *"), None);
        // With a day of the month and a weekday, either one is enough.
        assert!(next("0 12 1 * 1").unwrap() - now <= 8 * DAY);
    }

    #[test]
    fn launchd_agents_with_times_count() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let p = agent(&v(
            r#"{"Label":"a.b","ProgramArguments":["/bin/sh","-c","termi run tidy up"],"StartInterval":3600}"#,
        ))
        .unwrap();
        assert_eq!(p.command, ["tidy", "up"]);
        assert!(p.followed && p.words == "every hour" && p.times.next(job::now()).is_none());
        let p = agent(&v(
            r#"{"Label":"a.b","Program":"/bin/x","StartCalendarInterval":{"Hour":2,"Minute":0}}"#,
        ))
        .unwrap();
        assert_eq!(p.words, "every day at 02:00");
        assert_eq!(
            agent(&v(r#"{"Label":"a.b","Program":"/x","KeepAlive":true}"#)),
            None
        );

        let told = "\tstate = not running\n\truns = 12\n\tlast exit code = 78: EX_CONFIG\n";
        assert_eq!(counts(told), (Some(12), Some(78)));
        assert_eq!(
            counts("runs = 0\nlast exit code = (never exited)"),
            (Some(0), None)
        );
    }

    #[test]
    fn systemd_timers_say_when_they_are_next() {
        let all = timers(
            r#"[{"next":1700000000000000,"left":1,"last":0,"passed":0,"unit":"tidy.timer","activates":"tidy.service"}]"#,
        );
        assert_eq!(
            (all[0].command[0].as_str(), all[0].next),
            ("tidy", Some(1_700_000_000))
        );
        assert!(timers("not json").is_empty());
    }

    #[test]
    fn a_service_tells_its_command() {
        let mut p =
            timers(r#"[{"next":1,"unit":"tidy.timer","activates":"tidy.service"}]"#).remove(0);
        service(
            &mut p,
            "ExecStart={ path=/bin/sh ; argv[]=/bin/termi run tidy --all ; ignore_errors=no ; pid=0 }\nWorkingDirectory=/code\n",
        );
        assert_eq!(p.command, ["tidy", "--all"]);
        assert!(p.followed && p.folder == Some("/code".into()));
    }

    fn run(p: &Plan, at: u64, exit: i32) -> Job {
        Job {
            command: p.command.clone(),
            folder: p.folder.clone().unwrap(),
            by: "cron".into(),
            started: at + 1,
            ended: Some(at + 60),
            exit: Some(exit),
            tail: vec!["copied 312 files".into(), " ".into()],
            ..Job::default()
        }
    }

    #[test]
    fn runs_are_told_apart_by_command_folder_and_who_started_them() {
        let p = nightly();
        assert!(p.ran(&run(&p, 0, 0)));
        for change in [
            |j: &mut Job| j.folder = "/code/other".into(),
            |j: &mut Job| j.by = "You, in zsh".into(),
            |j: &mut Job| j.command = vec!["./backup.sh".into()],
        ] {
            let mut j = run(&p, 0, 0);
            change(&mut j);
            assert!(!p.ran(&j));
        }
        let text = "0 2 * * * cd /code/notes && termi run ~/b.sh --day $(date +\\%F)";
        let p = crontab(text).remove(0);
        let mut j = run(&p, 0, 0);
        j.command = vec![
            home().join("b.sh").to_string_lossy().into_owned(),
            "--day".into(),
            "2026-01-02".into(),
        ];
        assert!(p.ran(&j));
    }

    #[test]
    fn past_runs_show_what_failed_and_what_was_missed() {
        let p = nightly();
        let now = job::now();
        let due = p.times.before(now, now - 5 * DAY);
        assert!(due.len() >= 4);
        let n = due.len();
        // The third from last is missing, and one run by hand does not replace it.
        let mut by_hand = run(&p, due[n - 3] + 600, 0);
        by_hand.by = "You, in zsh".into();
        let jobs = [
            run(&p, due[n - 4], 0),
            by_hand,
            run(&p, due[n - 2] + 3000, 1),
            run(&p, due[n - 1], 0),
        ];
        let how = |since: u64| -> Vec<Run> {
            let all = past(&p, &jobs, since, due[n - 1] + 4000);
            all.iter().map(|p| p.run).collect()
        };
        assert_eq!(how(0), [Run::Good, Run::Missed, Run::Failed, Run::Good]);
        // A schedule that was only seen later is not blamed for the time before.
        assert_eq!(how(due[n - 2] - 60), [Run::Good, Run::Failed, Run::Good]);
        let all = past(&p, &jobs, 0, due[n - 1] + 4000);
        assert!(all[0].line(now).ends_with("02:00  copied 312 files"));
        assert!(all[2].last.starts_with("failed with error 1. copied"));
        assert!(past(&p, &jobs[1..2], 0, now).is_empty());
    }
}
