//! What each item says about itself: its state, its words and the facts its drawing may use.

use crate::{
    config::{home, Config},
    containers::{Condition, OUT_OF_MEMORY},
    forms::{Facts, Form, Mood, Progress},
    known::Kind,
    landed::Place,
    procs::Item,
};
use std::path::Path;

/// Silence longer than this counts as quiet, unless the job is a server.
const QUIET: u64 = 5 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Running,
    Working,
    Asks,
    Quiet,
    Failed,
    Done,
    Restarts,
    Unhealthy,
    Paused,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Running => "Running",
            State::Working => "Working",
            State::Asks => "Asks you",
            State::Quiet => "Quiet",
            State::Failed => "Failed",
            State::Done => "Finished",
            State::Restarts => "Restarting",
            State::Unhealthy => "Unhealthy",
            State::Paused => "Paused",
        }
    }

    pub fn live(self) -> bool {
        matches!(self, State::Running | State::Working | State::Unhealthy)
    }

    /// States that use the accent, because they need the user.
    pub fn calls(self) -> bool {
        matches!(
            self,
            State::Asks | State::Failed | State::Restarts | State::Unhealthy
        )
    }
}

pub fn state(i: &Item, now: u64) -> State {
    if let Some(c) = &i.container {
        return match c.condition {
            Condition::Running => State::Running,
            Condition::Unhealthy => State::Unhealthy,
            Condition::Restarting => State::Restarts,
            Condition::Paused => State::Paused,
            Condition::Failed(_) => State::Failed,
        };
    }
    let Some(j) = &i.job else {
        return State::Running;
    };
    if j.ended.is_some() {
        return if j.failed() {
            State::Failed
        } else {
            State::Done
        };
    }
    if j.question.is_some() {
        return State::Asks;
    }
    if stays(i.kind) {
        State::Running
    } else if now.saturating_sub(j.last_output) > QUIET && i.cpu < 1.0 {
        State::Quiet
    } else {
        State::Working
    }
}

/// Kinds that run until they are stopped.
fn stays(k: Kind) -> bool {
    matches!(
        k,
        Kind::Server | Kind::Database | Kind::Watcher | Kind::Tunnel | Kind::Editor
    )
}

/// How far it is. A server that once printed "100%" is not a job that is done.
fn progress(i: &Item) -> Option<&Progress> {
    i.job.as_ref()?.progress.as_ref().filter(|_| !stays(i.kind))
}

/// The drawings that make sense for an item. The first is the default.
pub fn views(i: &Item) -> Vec<Form> {
    use Form::*;
    let job = i.job.as_ref();
    match progress(i) {
        Some(Progress::Steps { .. }) => vec![Layers, Ring, Number, Log],
        Some(Progress::Bytes { .. }) => vec![Capsule, Fill, Spiral, Ring, Number, Log],
        Some(Progress::Percent(_)) => vec![Spiral, Fill, Ring, Capsule, Number, Log],
        Some(Progress::Count { .. }) => vec![Fill, Spiral, Ring, Capsule, Number, Log],
        None => {
            let mut v = match i.kind {
                Kind::Server | Kind::Tunnel => vec![Wave, Pulse, Ring, Tape, Number],
                Kind::Database => vec![Ring, Wave, Pulse, Tape, Number],
                Kind::Other | Kind::Editor => vec![Tape, Pulse, Wave, Ring, Number],
                _ => vec![Pulse, Wave, Ring, Tape, Number],
            };
            if job.is_some_and(|_| !matches!(i.kind, Kind::Server | Kind::Database)) {
                v.insert(0, Loop);
            }
            v.push(Log);
            v
        }
    }
}

/// The drawing to use now: the one the user chose, if it still fits.
pub fn form(i: &Item, config: &Config) -> Form {
    let views = views(i);
    config
        .views
        .get(i.kind.key())
        .copied()
        .filter(|f| views.contains(f))
        .unwrap_or(views[0])
}

pub fn facts(i: &Item, history: &[f32], now: u64) -> Facts {
    let st = state(i, now);
    let progress = progress(i).cloned();
    let (big, big_note) = match &progress {
        Some(Progress::Steps { now, total }) => (
            now.to_string(),
            format!("The current step, out of {total}."),
        ),
        Some(p) => (
            format!("{}%", (p.share() * 100.0).floor()),
            "The share that is done.".into(),
        ),
        None => (
            format!("{}%", i.cpu.round().min(999.0)),
            "CPU use now. 100% is one full core.".into(),
        ),
    };
    Facts {
        seed: f64::from(i.pid % 97),
        progress,
        history: history.to_vec(),
        measure: "CPU use",
        lines: i.job.as_ref().map_or(0, |j| j.lines),
        big,
        big_note,
        left: left(i, now).map(clock),
        live: st.live(),
        failed: st == State::Failed,
        finished: st == State::Done,
    }
}

pub fn mood(i: &Item, now: u64) -> Option<Mood> {
    let j = match (&i.job, state(i, now)) {
        (_, State::Restarts) => return Some(Mood::Restarts),
        (_, State::Unhealthy) => return Some(Mood::Warns),
        (None, State::Failed) => return Some(Mood::Failed),
        (job, _) => job.as_ref()?,
    };
    Some(match state(i, now) {
        State::Asks => Mood::Asks,
        State::Quiet => Mood::Quiet(short(now.saturating_sub(j.last_output))),
        State::Failed => Mood::Failed,
        State::Done => {
            let ended = j.ended.unwrap_or(now);
            let age = now.saturating_sub(ended) as f64 * 9.0;
            Mood::Done(clock(ended.saturating_sub(j.started)), age)
        }
        _ => return None,
    })
}

/// Seconds left, once enough is done to tell.
fn left(i: &Item, now: u64) -> Option<u64> {
    let j = i.job.as_ref()?;
    let p = progress(i)?;
    let (since, had) = j.first?;
    let (q, spent) = (p.share(), now.saturating_sub(since));
    let steps = matches!(p, Progress::Steps { .. });
    (j.ended.is_none() && !steps && spent >= 5 && q - had > 0.01 && q < 1.0)
        .then(|| (spent as f64 * (1.0 - q) / (q - had)) as u64)
        .filter(|s| *s < 100 * 3600)
}

pub fn clock(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A short length of time for large digits, such as "6m".
fn short(s: u64) -> String {
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=172_799 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

pub fn long(s: u64) -> String {
    let n = |v: u64, w: &str| format!("{v} {w}{}", if v == 1 { "" } else { "s" });
    match s {
        0..=59 => n(s, "second"),
        60..=3599 => n(s / 60, "minute"),
        3600..=172_799 => n(s / 3600, "hour"),
        _ => n(s / 86_400, "day"),
    }
}

pub fn size(bytes: f64) -> String {
    match bytes {
        b if b >= 1e9 => format!("{:.1} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.0} MB", b / 1e6),
        b => format!("{:.0} KB", b / 1e3),
    }
}

/// The small text at the bottom right of a card.
pub fn side(i: &Item, now: u64) -> String {
    let job = i.job.as_ref();
    if let Some(j) = job.filter(|j| j.ended.is_some()) {
        return format!("{} ago", short(now.saturating_sub(j.ended.unwrap_or(now))));
    }
    match progress(i) {
        Some(Progress::Steps { now, total }) => format!("{now} of {total}"),
        Some(p) => format!("{}%", (p.share() * 100.0).floor()),
        None => match i.ports.first() {
            Some(p) => format!(":{}", p.number),
            None => short(now.saturating_sub(i.start)),
        },
    }
}

/// The line above the drawing in the focus view.
pub fn caption(i: &Item, form: Form) -> String {
    match progress(i) {
        Some(Progress::Count { done, total, unit }) => {
            let unit = if unit.is_empty() { "done" } else { unit };
            format!("{done} of {total} {unit}")
        }
        Some(Progress::Percent(p)) => format!("{p}% done"),
        Some(Progress::Bytes { done, total }) => {
            format!("{} of {}", size(*done), size(*total))
        }
        Some(Progress::Steps { now, total }) => format!("Step {now} of {total}"),
        None if form == Form::Loop => {
            let n = i.job.as_ref().map_or(0, |j| j.lines);
            format!("{n} lines printed")
        }
        None => format!("Using {:.1}% CPU", i.cpu),
    }
}

/// One or two plain sentences about what it is and how it is going.
pub fn say(i: &Item, now: u64) -> String {
    let place = i
        .project
        .as_ref()
        .map_or_else(String::new, |p| format!(" in {p}"));
    let what = format!("{}{place}.", i.kind.words());
    if let Some(c) = &i.container {
        let more = match c.condition {
            Condition::Running if i.ports.is_empty() => {
                "It has no port open on this computer.".to_string()
            }
            Condition::Running => reach(i),
            Condition::Unhealthy => {
                "It is running, but its own health check fails. Its output is under Log.".into()
            }
            Condition::Restarting => {
                "It stops soon after it starts, and Docker keeps trying again. The reason is often under Log.".into()
            }
            Condition::Paused => "It is paused in Docker, so it does nothing for now.".into(),
            Condition::Failed(OUT_OF_MEMORY) => {
                "It used up the memory it was allowed, so it was shut down. Its last lines are under Log.".into()
            }
            Condition::Failed(code) => {
                format!("It stopped with error {code}. Its last lines are under Log.")
            }
        };
        return format!("{} container{place}. {more}", i.kind.words());
    }
    let Some(j) = &i.job else {
        let more = match i.kind {
            Kind::Server | Kind::Database if i.ports.is_empty() => {
                " It is not listening on a port yet.".to_string()
            }
            Kind::Server | Kind::Database => format!(" {}", reach(i)),
            _ => " Start it with termi run to see its progress.".into(),
        };
        return format!("{what}{more}");
    };
    let took = |end: u64| long(end.saturating_sub(j.started));
    match state(i, now) {
        State::Asks if j.answerable() => format!(
            "{what} It stopped {} ago to ask you something, and will not go on without you.",
            long(now.saturating_sub(j.last_output))
        ),
        State::Asks => {
            let why = if j.secret {
                " termi never takes passwords or codes."
            } else {
                ""
            };
            format!(
                "{what} It is waiting for an answer in the terminal where it runs: {}{why}",
                j.question.as_deref().unwrap_or("").trim()
            )
        }
        State::Quiet => format!(
            "{what} It has printed nothing for {}, and is barely using the computer.",
            long(now.saturating_sub(j.last_output))
        ),
        State::Failed => format!(
            "{what} It stopped after {} with error {}. Its last lines are under Log.",
            took(j.ended.unwrap_or(now)),
            j.exit.unwrap_or(1)
        ),
        State::Done => format!(
            "{what} It finished in {}.{}",
            took(j.ended.unwrap_or(now)),
            saved(places(i))
        ),
        _ => match left(i, now) {
            Some(s) => format!("{what} About {} left at this pace.", long(s)),
            None if !i.ports.is_empty() => format!("{what} {}", reach(i)),
            None => what,
        },
    }
}

/// Where its files are, or are going.
pub fn places(i: &Item) -> &[Place] {
    i.job.as_ref().map_or(&i.landed, |j| &j.landed)
}

/// The folder that holds what was saved.
pub fn place(p: &Place) -> &Path {
    if p.size.is_none() {
        return &p.path;
    }
    p.path.parent().unwrap_or(&p.path)
}

/// Says in one sentence what was saved and where.
fn saved(all: &[Place]) -> String {
    let Some(first) = all.first() else {
        return String::new();
    };
    let folder = tidy_path(place(first));
    let Some(bytes) = first.size else {
        return format!(" Its files are in {folder}.");
    };
    let name = first.path.file_name().unwrap_or_default().to_string_lossy();
    let more = match all.len() - 1 {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let what = format!("{name}, {}{more}", size(bytes as f64));
    format!(" It saved {what}, in {folder}.")
}

fn reach(i: &Item) -> String {
    if i.ports.iter().any(|p| p.open) {
        "Other devices on your network can reach it.".into()
    } else {
        "Only this computer can reach it.".into()
    }
}

pub fn tidy_path(p: &Path) -> String {
    match p.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

pub fn details(i: &Item, now: u64) -> Vec<(&'static str, String)> {
    let mut d = vec![("Started by", i.by.clone())];
    if let Some(f) = &i.folder {
        d.push(("Folder", tidy_path(f)));
    }
    if let Some(p) = places(i).first() {
        let over = i.job.as_ref().is_some_and(|j| j.ended.is_some());
        let word = if over { "Saved in" } else { "Saving to" };
        d.push((word, tidy_path(place(p))));
    }
    if !i.ports.is_empty() {
        let mut ports: Vec<String> = i
            .ports
            .iter()
            .map(|p| format!("localhost:{}", p.number))
            .collect();
        ports.dedup();
        ports.truncate(3);
        d.push(("Address", ports.join(", ")));
    }
    if let Some(c) = &i.container {
        d.push(("Image", c.image.clone()));
        let word = if c.alive() { "Running for" } else { "Stopped" };
        let ago = if c.alive() { "" } else { " ago" };
        d.push((word, format!("{}{ago}", long(c.age))));
        if c.alive() {
            let using = format!("{:.1}% CPU, {}", i.cpu, size(i.memory as f64));
            d.push(("Using", using));
        }
        return d;
    }
    let end = i.job.as_ref().and_then(|j| j.ended);
    let word = if end.is_some() {
        "Ran for"
    } else {
        "Running for"
    };
    d.push((word, long(end.unwrap_or(now).saturating_sub(i.start))));
    if end.is_none() {
        d.push((
            "Using",
            format!("{:.1}% CPU, {}", i.cpu, size(i.memory as f64)),
        ));
        if i.members.len() > 1 {
            d.push(("Made of", format!("{} processes", i.members.len())));
        }
    }
    d
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::job::Job;

    pub fn item(job: Option<Job>) -> Item {
        Item {
            key: "k".into(),
            pid: 4,
            members: vec![(4, 100)],
            name: "npm install".into(),
            kind: Kind::Install,
            project: Some("shop".into()),
            folder: Some("/code/shop".into()),
            by: "Claude Code".into(),
            ports: Default::default(),
            cpu: 3.0,
            memory: 240_000_000,
            start: 100,
            job,
            container: None,
            landed: Vec::new(),
        }
    }

    fn job(done: f64) -> Job {
        Job {
            started: 100,
            first: Some((100, 0.0)),
            last_output: 150,
            progress: Some(Progress::Count {
                done,
                total: 100.0,
                unit: "packages".into(),
            }),
            ..Job::default()
        }
    }

    #[test]
    fn a_finished_download_says_where_it_is() {
        let mut j = job(1.0);
        j.ended = Some(148);
        j.exit = Some(0);
        j.landed = vec![Place {
            path: home().join("models/m.gguf"),
            size: Some(4_200_000_000),
        }];
        let i = item(Some(j));
        assert!(say(&i, 200).ends_with("It saved m.gguf, 4.2 GB, in ~/models."));
        assert!(details(&i, 200).contains(&("Saved in", "~/models".into())));
    }

    #[test]
    fn states_follow_the_record() {
        assert_eq!(state(&item(None), 160), State::Running);
        assert_eq!(state(&item(Some(job(5.0))), 160), State::Working);
        let mut quiet = item(Some(job(5.0)));
        quiet.cpu = 0.0;
        assert_eq!(state(&quiet, 900), State::Quiet);
        quiet.kind = Kind::Server;
        assert_eq!(state(&quiet, 900), State::Running);
        let asks = Job {
            question: Some("Go on?".into()),
            ..job(5.0)
        };
        assert_eq!(state(&item(Some(asks)), 160), State::Asks);
        for (code, want) in [(0, State::Done), (2, State::Failed)] {
            let j = Job {
                ended: Some(155),
                exit: Some(code),
                ..job(5.0)
            };
            assert_eq!(state(&item(Some(j)), 160), want);
        }
    }

    #[test]
    fn time_left_needs_enough_to_go_on() {
        assert_eq!(left(&item(Some(job(50.0))), 160), Some(60));
        assert_eq!(left(&item(Some(job(1.0))), 160), None);
        assert_eq!(left(&item(None), 160), None);
        // Half was there already, so only the second half counts.
        let resumed = Job {
            first: Some((100, 0.5)),
            ..job(75.0)
        };
        assert_eq!(left(&item(Some(resumed)), 160), Some(60));
    }

    #[test]
    fn a_choice_that_no_longer_fits_is_ignored() {
        let mut c = Config::default();
        c.views.insert("install".into(), Form::Spiral);
        assert_eq!(form(&item(Some(job(5.0))), &c), Form::Spiral);
        assert_eq!(form(&item(None), &c), Form::Pulse);
        let mut server = item(Some(job(5.0)));
        server.kind = Kind::Server;
        assert_eq!(form(&server, &c), Form::Wave);
    }
}
