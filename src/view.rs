//! What each item says about itself: its state, its words and the facts its drawing may use.

use crate::{
    config::{home, Config},
    containers::{Condition, OUT_OF_MEMORY},
    forms::{Facts, Form, Mood, Progress},
    job::{self, Job},
    known::Kind,
    landed::Place,
    plans::{self, Plan, Run},
    procs::Item,
    signs::{Metric, Report},
};
use std::{cmp::Ordering, path::Path};

/// Silence longer than this counts as quiet, unless the job is a server.
const QUIET: u64 = 5 * 60;
/// A server without a port is still starting for this long.
const SETTLING: u64 = 60;
const FORGOTTEN: u64 = 3 * 86_400;
/// The exit code of a command that was killed, which it cannot prevent.
const FORCED: i32 = 137;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Running,
    Working,
    Asks,
    Quiet,
    Failed,
    Done,
    /// It is over, and nothing says how it went.
    Ended,
    Restarts,
    Unhealthy,
    Paused,
    Starting,
    Retries,
    Warned,
    Blocked,
    /// Ended by force, from outside.
    Killed,
    Forgotten,
    /// Not running now. It starts by itself later.
    Planned,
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
            State::Ended => "Ended",
            State::Restarts => "Restarting",
            State::Unhealthy => "Unhealthy",
            State::Paused => "Paused",
            State::Starting => "Starting",
            State::Retries => "Trying again",
            State::Warned => "Has warnings",
            State::Blocked => "Blocked",
            State::Killed => "Forced to stop",
            State::Forgotten => "Forgotten?",
            State::Planned => "Scheduled",
        }
    }

    pub fn live(self) -> bool {
        matches!(
            self,
            State::Running | State::Working | State::Unhealthy | State::Starting
        )
    }

    /// States that use the accent, because they need the user.
    pub fn calls(self) -> bool {
        matches!(
            self,
            State::Asks
                | State::Failed
                | State::Restarts
                | State::Unhealthy
                | State::Blocked
                | State::Killed
        )
    }
}

pub fn state(i: &Item, now: u64) -> State {
    if i.plan.is_some() {
        return State::Planned;
    }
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
        return lasting(i, now);
    };
    if j.ended.is_some() {
        return match j.exit {
            Some(FORCED) => State::Killed,
            _ if j.failed() && j.signs.taken.is_some() => State::Blocked,
            _ if j.failed() => State::Failed,
            None => State::Ended,
            _ if j.signs.warnings > 0 => State::Warned,
            _ => State::Done,
        };
    }
    if j.question.is_some() {
        return State::Asks;
    }
    if retry(j, now).is_some() {
        State::Retries
    } else if stays(i.kind) {
        lasting(i, now)
    } else if !j.signs.screen.is_empty() {
        State::Running
    } else if now.saturating_sub(j.last_output) > QUIET && i.cpu < 1.0 {
        // Output that was found in a file does not make it less forgotten.
        if j.watcher == 0 && idle(i, now.saturating_sub(i.start)) {
            return State::Forgotten;
        }
        State::Quiet
    } else {
        State::Working
    }
}

/// The state of something that has no end of its own.
fn lasting(i: &Item, now: u64) -> State {
    let age = now.saturating_sub(i.start);
    let serves = matches!(i.kind, Kind::Server | Kind::Database);
    if serves && i.ports.is_empty() && age < SETTLING {
        State::Starting
    } else if idle(i, age) {
        State::Forgotten
    } else {
        State::Running
    }
}

/// Whether it has been there for days and has hardly used the processor in all that time.
fn idle(i: &Item, age: u64) -> bool {
    !i.system && age >= FORGOTTEN && i.kind != Kind::Assistant && i.cpu < 1.0 && i.work < age / 2
}

/// Seconds until it tries again, and how long the wait is.
fn retry(j: &Job, now: u64) -> Option<(u64, u64)> {
    let r = j.signs.retry.as_ref()?;
    let left = (r.at + r.wait).checked_sub(now)?;
    j.ended.is_none().then_some((left, r.wait))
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

/// A number worth following, once it has moved a few times.
fn trend(j: &Job) -> Option<&Metric> {
    j.signs.metric.as_ref().filter(|m| m.values.len() >= 4)
}

/// How many are waiting, unless it said so too long ago.
fn waiting(j: &Job) -> Option<usize> {
    let w = j.signs.waiting.as_ref()?;
    (j.ended.is_none() && job::now().saturating_sub(w.at) < 120).then_some(w.count)
}

/// The results it gave. A job that failed without a bad result failed for another reason, and
/// then "all good" would be wrong.
fn results(j: &Job) -> Option<&Report> {
    let r = j.signs.report.as_ref()?;
    (r.bad > 0 || !j.failed()).then_some(r)
}

/// The share that is done, when it is known.
pub fn share(i: &Item) -> Option<f64> {
    progress(i).map(Progress::share)
}

/// The drawings that make sense for an item. The first is the default.
pub fn views(i: &Item) -> Vec<Form> {
    use Form::*;
    if i.plan.is_some() {
        return vec![Blocks, Number, Log];
    }
    let job = i.job.as_ref();
    let mut own = Vec::new();
    if let Some(j) = job {
        let s = &j.signs;
        let told = [
            (Screen, !s.screen.is_empty()),
            (Columns, s.has_parts()),
            (Ridges, trend(j).is_some()),
            (Stars, results(j).is_some()),
            (Queue, waiting(j).is_some()),
            (Ripple, i.kind == Kind::Watcher),
        ];
        own.extend(told.into_iter().filter(|t| t.1).map(|t| t.0));
    }
    if i.kind == Kind::Tunnel {
        own.push(Tunnel);
    }
    let usual = usual_views(i);
    // Results only say everything once it is over.
    if own == [Stars] && job.is_some_and(|j| j.ended.is_none()) {
        own.insert(0, usual[0]);
    }
    let rest = usual.into_iter().filter(|v| !own.contains(v));
    let mut all = own.clone();
    all.extend(rest);
    all
}

fn usual_views(i: &Item) -> Vec<Form> {
    usual_forms(i.kind, progress(i), i.job.is_some())
}

fn usual_forms(kind: Kind, progress: Option<&Progress>, job: bool) -> Vec<Form> {
    use Form::*;
    match progress {
        Some(Progress::Steps { .. }) => vec![Layers, Ring, Number, Log],
        Some(Progress::Bytes { .. }) => vec![Capsule, Fill, Spiral, Ring, Number, Log],
        Some(Progress::Percent(_)) => vec![Spiral, Fill, Ring, Capsule, Number, Log],
        Some(Progress::Count { .. }) => vec![Fill, Spiral, Ring, Capsule, Number, Log],
        None => {
            let mut v = match kind {
                Kind::Server | Kind::Tunnel => vec![Wave, Pulse, Ring, Tape, Number],
                Kind::Database => vec![Ring, Wave, Pulse, Tape, Number],
                Kind::Other | Kind::Editor => vec![Tape, Pulse, Wave, Ring, Number],
                _ => vec![Pulse, Wave, Ring, Tape, Number],
            };
            if job && !matches!(kind, Kind::Server | Kind::Database) {
                // What is not known starts with the drawing that claims the least.
                v.insert(usize::from(kind == Kind::Other), Loop);
            }
            v.push(Log);
            v
        }
    }
}

/// All drawings that can fit a kind, the usual one first.
pub fn offers(kind: Kind) -> Vec<Form> {
    let some = |progress: Option<Progress>| {
        let job = Job {
            progress,
            ..Job::default()
        };
        usual_forms(kind, job.progress.as_ref(), true)
    };
    let count = Progress::Count {
        done: 1.0,
        total: 2.0,
        unit: String::new(),
    };
    let bytes = Progress::Bytes {
        done: 1.0,
        total: 2.0,
    };
    let steps = Progress::Steps { now: 1, total: 2 };
    let known = match kind {
        k if stays(k) || k == Kind::Assistant => vec![],
        Kind::Download => vec![Some(bytes), Some(Progress::Percent(1.0))],
        Kind::Build => vec![Some(steps), Some(count)],
        _ => vec![Some(count), Some(steps)],
    };
    let mut all: Vec<Form> = Vec::new();
    let own = match kind {
        Kind::Watcher => vec![Form::Ripple],
        Kind::Tunnel => vec![Form::Tunnel],
        Kind::Editor => vec![Form::Screen],
        _ => vec![],
    };
    let unknown = some(None);
    for f in own
        .into_iter()
        .chain(known.into_iter().flat_map(some))
        .chain(unknown)
    {
        if !all.contains(&f) {
            all.push(f);
        }
    }
    all
}

/// The drawing to use now: the one the user chose, if it still fits.
pub fn form(i: &Item, config: &Config) -> Form {
    let views = views(i);
    let taught = config.taught.get(&i.name).filter(|_| unknown(i));
    [taught, config.views.get(key(i))]
        .into_iter()
        .flatten()
        .find(|f| views.contains(f))
        .copied()
        .unwrap_or(views[0])
}

/// The name in the settings file for the drawing of things like this.
pub fn key(i: &Item) -> &'static str {
    match i.plan {
        Some(_) => "scheduled",
        None => i.kind.key(),
    }
}

/// Whether termi has no idea what this program does, so that each one gets a drawing of its own.
pub fn unknown(i: &Item) -> bool {
    matches!(i.kind, Kind::Other | Kind::Script) && i.container.is_none() && i.plan.is_none()
}

/// What is left until a planned job runs.
fn due(i: &Item, now: u64) -> Option<u64> {
    Some(i.plan.as_ref()?.next?.saturating_sub(now))
}

/// The wait in large digits, and what they mean.
fn wait(p: &Plan, now: u64) -> (String, String) {
    let Some(left) = p.next.map(|t| t.saturating_sub(now)) else {
        return ("?".into(), "It is not known when it runs next.".into());
    };
    match left {
        0..=3599 => (
            format!("{}m", left.div_ceil(60)),
            "Minutes until the next run.".into(),
        ),
        3600..=172_799 => (
            format!("{}:{:02}", left / 3600, left / 60 % 60),
            "Hours and minutes until the next run.".into(),
        ),
        _ => (
            format!("{}d", left / 86_400),
            "Days until the next run.".into(),
        ),
    }
}

pub fn facts(i: &Item, history: &[f32], now: u64) -> Facts {
    let st = state(i, now);
    let progress = progress(i).cloned();
    let signs = i.job.as_ref().map(|j| &j.signs);
    let metric = signs.and_then(|s| s.metric.as_ref());
    let told = match &i.plan {
        Some(p) => Some(wait(p, now)),
        None => i.job.as_ref().and_then(number),
    };
    let (big, big_note) = match &progress {
        _ if told.is_some() => told.unwrap_or_default(),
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
        failed: matches!(st, State::Failed | State::Killed | State::Blocked),
        finished: matches!(st, State::Done | State::Warned),
        parts: signs.map_or_else(Vec::new, |s| s.parts.iter().map(|p| p.1).collect()),
        values: metric.map_or_else(Vec::new, |m| m.values.iter().copied().collect()),
        value_name: metric.map_or_else(String::new, |m| m.name.replace('_', " ")),
        results: i
            .job
            .as_ref()
            .and_then(results)
            .map(|r| (r.total, r.bad, r.unit.clone())),
        waiting: i.job.as_ref().and_then(waiting).unwrap_or(0),
        bursts: signs.map_or_else(Vec::new, |s| {
            let ms = job::now_ms();
            let ago = |t: &u64| ms.saturating_sub(*t) as f64 / 1000.0;
            s.woke.iter().map(ago).collect()
        }),
        due: due(i, now),
        past: i
            .plan
            .as_ref()
            .map_or_else(Vec::new, |p| p.past.iter().map(|x| x.run).collect()),
    }
}

/// The number that says most about a job, and what it means.
fn number(j: &Job) -> Option<(String, String)> {
    if let Some(m) = trend(j) {
        let better = if m.falling_is_good() {
            " Lower is better."
        } else {
            ""
        };
        return Some((
            value(*m.values.back()?),
            format!("The latest {}.{better}", m.name.replace('_', " ")),
        ));
    }
    if let Some(r) = results(j) {
        let note = format!("To fix, out of {} {}s.", r.total, r.unit);
        return Some((r.bad.to_string(), note));
    }
    waiting(j).map(|n| (n.to_string(), "Waiting now.".into()))
}

/// A measurement with as many places as it needs.
fn value(v: f64) -> String {
    match v.abs() {
        a if a >= 100.0 => format!("{v:.0}"),
        a if a >= 0.01 || a == 0.0 => format!("{v:.2}"),
        _ => format!("{v:.4}"),
    }
}

pub fn mood(i: &Item, now: u64) -> Option<Mood> {
    let j = match (&i.job, state(i, now)) {
        (_, State::Restarts) => return Some(Mood::Restarts),
        (_, State::Unhealthy) => return Some(Mood::Warns),
        (None, State::Failed) => return Some(Mood::Failed),
        (_, State::Starting) => return Some(Mood::Starting),
        (_, State::Forgotten) => return Some(Mood::Forgotten),
        (job, _) => job.as_ref()?,
    };
    Some(match state(i, now) {
        State::Asks => Mood::Asks,
        State::Quiet => Mood::Quiet(short(now.saturating_sub(j.last_output))),
        State::Failed | State::Killed => Mood::Failed,
        State::Blocked => Mood::Blocked,
        State::Warned => Mood::Warned,
        State::Retries => {
            let (left, wait) = retry(j, now)?;
            Mood::Retries(left as f64 / wait as f64)
        }
        // Its own time is not known when it ran together with others.
        State::Done if !j.within => {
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
    if let Some(p) = &i.plan {
        return p
            .next
            .map_or_else(|| p.words.clone(), |t| plans::moment(t, now));
    }
    let job = i.job.as_ref();
    if let Some(j) = job.filter(|j| j.ended.is_some()) {
        return format!("{} ago", short(now.saturating_sub(j.ended.unwrap_or(now))));
    }
    if let Some(j) = job {
        if j.signs.has_parts() {
            return format!("{} parts", j.signs.parts.len());
        }
        if let Some(m) = trend(j) {
            let last = m.values.back().copied().unwrap_or(0.0);
            let name = m.name.split(['_', ' ', '/']).next_back();
            return format!("{} {}", value(last), name.unwrap_or(""));
        }
        if let Some(n) = waiting(j) {
            return format!("{n} waiting");
        }
    }
    if let Some((left, _)) = job.and_then(|j| retry(j, now)) {
        return format!("in {}", short(left));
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
    if let Some(p) = &i.plan {
        let left = due(i, job::now()).map(|s| match (s / 3600, s / 60 % 60) {
            (h @ 1..=47, m) if m > 0 => format!("{} {}", long(h * 3600), long(m * 60)),
            _ => long(s),
        });
        return left.map_or_else(
            || format!("Runs {}", p.words),
            |l| format!("Next run in {l}"),
        );
    }
    let last = i.job.as_ref().and_then(|j| j.tail.last());
    if let (true, Form::Tape, Some(l)) = (unknown(i), form, last) {
        return format!("Last line: {}", l.trim());
    }
    if let Some(text) = i.job.as_ref().and_then(|j| told(j, form)) {
        return text;
    }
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
        None if form == Form::Loop && i.job.as_ref().is_none_or(|j| !j.late) => {
            let n = i.job.as_ref().map_or(0, |j| j.lines);
            format!("{n} lines printed")
        }
        None => format!("Using {:.1}% CPU", i.cpu),
    }
}

/// The caption for a drawing of something that the job said itself.
fn told(j: &Job, form: Form) -> Option<String> {
    let s = &j.signs;
    Some(match form {
        Form::Columns if s.has_parts() => {
            let here = s.parts.iter().filter(|p| p.1 >= 1.0).count();
            format!("{here} of {} parts done", s.parts.len())
        }
        Form::Ripple => match s.bursts {
            0 => "Waiting for a change".into(),
            1 => "Had work once so far".into(),
            n => format!("Had work {n} times"),
        },
        Form::Ridges => {
            let m = trend(j)?;
            let (first, last) = (*m.values.front()?, *m.values.back()?);
            let way = match last.total_cmp(&first) {
                Ordering::Less => "down from",
                Ordering::Greater => "up from",
                Ordering::Equal => "the same as",
            };
            let name = m.name.replace('_', " ");
            format!("{name} {}, {way} {}", value(last), value(first))
        }
        Form::Stars => {
            let r = results(j)?;
            let plural = if r.total == 1 { "" } else { "s" };
            let unit = &r.unit;
            match r.bad {
                0 => format!("{} {unit}{plural} checked, all good", r.total),
                n => format!("{} {unit}{plural} checked, {n} to fix", r.total),
            }
        }
        Form::Queue => format!("{} waiting", waiting(j)?),
        Form::Screen => "Its own screen".into(),
        _ => return None,
    })
}

/// One or two plain sentences about what it is and how it is going.
pub fn say(i: &Item, now: u64) -> String {
    let place = i
        .project
        .as_ref()
        .map_or_else(String::new, |p| format!(" in {p}"));
    let purpose = match &i.purpose {
        Some(p) => format!(" {} says: “{p}”.", i.by),
        None => String::new(),
    };
    let what = format!("{}{place}.{purpose}", i.kind.words());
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
    if let Some(p) = &i.plan {
        return say_plan(p, &what);
    }
    if i.system {
        return format!(
            "Part of {}. {}",
            if cfg!(target_os = "macos") {
                "macOS"
            } else {
                "the system"
            },
            reach(i)
        );
    }
    if state(i, now) == State::Forgotten {
        return format!(
            "{what} It has been running for {} and used the processor for {} in all that time. You may have forgotten it. Stopping it frees {}.",
            long(now.saturating_sub(i.start)),
            long(i.work / 1000),
            size(i.memory as f64)
        );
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
        State::Retries => format!(
            "{what} Something did not work, so it waits and tries again in {}.",
            long(retry(j, now).map_or(0, |r| r.0))
        ),
        State::Blocked => {
            match (j.wanted_port(), &i.rival) {
                (_, Some((port, name))) => format!(
                    "{what} It could not start, because {name} has port {port}. Stop {name} or give this one another port."
                ),
                (Some(port), None) => format!(
                    "{what} It could not start, because port {port} was taken. Nothing termi can see has that port now, so starting it again may work."
                ),
                (None, _) => format!(
                    "{what} It could not start, because another program had the port it needs. Its last lines are under Log."
                ),
            }
        }
        State::Killed => format!(
            "{what} It was forced to stop after {}. The computer does this when memory runs out, but a person or another program can do it too.",
            took(j.ended.unwrap_or(now))
        ),
        State::Failed | State::Done | State::Warned if results(j).is_some() => {
            let r = results(j).cloned().unwrap_or_default();
            let all = format!("It checked {} {}s in", r.total, r.unit);
            let end = match r.bad {
                0 => "All of them are good.".to_string(),
                1 => "One needs fixing. Its last lines are under Log.".into(),
                n => format!("{n} need fixing. The last lines are under Log."),
            };
            format!("{what} {all} {}. {end}", took(j.ended.unwrap_or(now)))
        }
        State::Failed => format!(
            "{what} It stopped after {} with error {}. Its last lines are under Log.",
            took(j.ended.unwrap_or(now)),
            j.exit.unwrap_or(1)
        ),
        State::Ended if j.watched => format!(
            "{what} It ran for about {}. termi only saw it from outside, so nothing says how it went.{}",
            took(j.ended.unwrap_or(now)),
            wrote(places(i))
        ),
        State::Ended if j.aside => format!(
            "{what} It ran in the background for at most {}. It has ended, and nothing says how it went.{}",
            took(j.ended.unwrap_or(now)),
            wrote(places(i))
        ),
        State::Ended => format!(
            "{what} It ran together with other commands, which took {} in all. Nothing says how it went by itself.{}",
            took(j.ended.unwrap_or(now)),
            saved(places(i))
        ),
        State::Done | State::Warned => {
            let most = if j.within { "at most " } else { "" };
            let warned = match j.signs.warnings {
                0 => String::new(),
                1 => " It gave one warning, which is under Log.".into(),
                n => format!(" It gave {n} warnings. The latest are under Log."),
            };
            format!(
                "{what} It finished in {most}{}.{}{warned}",
                took(j.ended.unwrap_or(now)),
                saved(places(i))
            )
        }
        _ => match left(i, now) {
            Some(s) => format!("{what} About {} left at this pace.", long(s)),
            None if !i.ports.is_empty() => format!("{what} {}", reach(i)),
            None if i.kind == Kind::Other => {
                let prints = now.saturating_sub(j.last_output) < 10;
                let how = if prints { "alive and still printing" } else { "alive" };
                format!("{what} termi does not know this program, so it does not guess what it does. It is {how}.")
            }
            None => what,
        },
    }
}

fn say_plan(p: &Plan, what: &str) -> String {
    let count = |r: Run| p.past.iter().filter(|x| x.run == r).count();
    let (missed, failed) = (count(Run::Missed), count(Run::Failed));
    let times = |n: usize| match n {
        1 => "once".to_string(),
        n => format!("{n} times"),
    };
    let past = match (p.past.len(), p.last_exit) {
        (0, Some(0)) => " Its last run went well.".to_string(),
        (0, Some(c)) => format!(" Its last run ended with error {c}."),
        (0, None) if p.followed => " No run has been seen yet.".into(),
        (0, None) => " Put termi run in front of its command to see how each run went.".into(),
        (n, _) if missed + failed == 0 => format!(" Its last {n} runs went well."),
        (n, _) => {
            let mut bad = Vec::new();
            if failed > 0 {
                bad.push(format!("failed {}", times(failed)));
            }
            if missed > 0 {
                bad.push(format!("did not start {}", times(missed)));
            }
            format!(" Of its last {n} runs, it {}.", bad.join(" and "))
        }
    };
    format!("{what} It runs {}.{past}", p.words)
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

/// The same for files that may not be complete.
fn wrote(all: &[Place]) -> String {
    saved(all).replacen(" It saved ", " It wrote ", 1)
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
    if let Some(p) = &i.plan {
        d.push(("Runs", p.words.clone()));
        if let Some(t) = p.next {
            d.push(("Next run", plans::moment(t, now)));
        }
        d.push(("Command", p.command.join(" ")));
        return d;
    }
    if let Some(p) = places(i).first() {
        let word = match &i.job {
            Some(j) if j.watched => "Wrote to",
            Some(j) if j.ended.is_some() => "Saved in",
            _ => "Saving to",
        };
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
    use crate::signs::Waiting;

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
            root: Some("/code/shop".into()),
            starter: None,
            ports: Default::default(),
            cpu: 3.0,
            memory: 240_000_000,
            start: 100,
            job,
            container: None,
            plan: None,
            system: false,
            landed: Vec::new(),
            work: 1000,
            rival: None,
            purpose: None,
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

        // Seen from outside, it may be only a part of the file.
        let mut i = i;
        i.job
            .iter_mut()
            .for_each(|j| (j.exit, j.watched) = (None, true));
        assert!(say(&i, 200).ends_with("how it went. It wrote m.gguf, 4.2 GB, in ~/models."));
        assert!(details(&i, 200).contains(&("Wrote to", "~/models".into())));
    }

    #[test]
    fn what_a_job_says_picks_its_drawing() {
        let first = |change: &dyn Fn(&mut Job)| {
            let mut j = Job {
                started: 100,
                last_output: 150,
                ..Job::default()
            };
            change(&mut j);
            let mut i = item(Some(j));
            i.kind = Kind::Script;
            views(&i)[0]
        };
        assert_eq!(first(&|_| {}), Form::Loop);
        assert_eq!(
            first(&|j| j.signs.parts = vec![("a".into(), 0.1), ("b".into(), 0.4)]),
            Form::Loop
        );
        let layers = |j: &mut Job| {
            j.signs.parts = vec![("a".into(), 0.1), ("b".into(), 0.4)];
            j.signs.together = true;
        };
        assert_eq!(first(&layers), Form::Columns);
        let losses = |j: &mut Job| {
            for v in ["0.9", "0.7", "0.5", "0.4"] {
                j.signs.read(&format!("loss: {v}"), true);
            }
        };
        assert_eq!(first(&losses), Form::Ridges);
        let report = |j: &mut Job| {
            j.signs.report = Some(Report {
                total: 40,
                bad: 2,
                unit: "test".into(),
            });
        };
        // Results that are still coming in do not replace the usual drawing.
        assert_eq!(first(&report), Form::Loop);
        let over = |j: &mut Job| {
            report(j);
            j.ended = Some(160);
        };
        assert_eq!(first(&over), Form::Stars);
        let line = |at| move |j: &mut Job| j.signs.waiting = Some(Waiting { count: 3, at });
        assert_eq!(first(&line(job::now())), Form::Queue);
        assert_eq!(first(&line(job::now() - 600)), Form::Loop);
    }

    #[test]
    fn results_are_told_in_words() {
        let mut j = job(100.0);
        j.ended = Some(103);
        j.exit = Some(1);
        j.signs.read("144 passed; 4 failed", true);
        let i = item(Some(j));
        assert_eq!(caption(&i, Form::Stars), "148 tests checked, 4 to fix");
        assert!(say(&i, 110).contains("4 need fixing"));

        // It failed for a reason that is not in the results.
        let mut j = i.job.clone().unwrap();
        j.signs = Default::default();
        j.signs.read("144 passed; 0 failed", true);
        let i = item(Some(j));
        assert!(!views(&i).contains(&Form::Stars));
        assert!(!caption(&i, Form::Stars).contains("good"));
        assert!(say(&i, 110).contains("with error 1"));
    }

    #[test]
    fn the_rarer_states_need_proof() {
        let ended = |code, change: &dyn Fn(&mut Job)| {
            let mut j = job(5.0);
            j.ended = Some(150);
            j.exit = Some(code);
            change(&mut j);
            item(Some(j))
        };
        let taken = |j: &mut Job| j.signs.taken = Some(3000);
        assert_eq!(state(&ended(137, &|_| {}), 160), State::Killed);
        assert_eq!(state(&ended(1, &taken), 160), State::Blocked);
        // It found another port and went on.
        assert_eq!(state(&ended(0, &taken), 160), State::Done);
        assert_eq!(
            state(&ended(0, &|j| j.signs.warnings = 2), 160),
            State::Warned
        );
        let mut i = ended(1, &taken);
        assert!(say(&i, 160).contains("port 3000 was taken"));
        // A number that nobody proved to be a port is not called one.
        let mut j = i.job.clone().unwrap();
        j.signs.taken = Some(0);
        j.command = ["serve", "--timeout", "300"].map(String::from).into();
        assert_eq!((j.wanted_port(), j.numbers()), (None, vec![300]));
        j.command = ["serve", "--port", "8080"].map(String::from).into();
        assert_eq!(j.wanted_port(), Some(8080));
        i.rival = Some((3000, "Vite".into()));
        assert!(say(&i, 160).contains("Vite has port 3000"));

        let mut j = job(5.0);
        j.signs.retry = Some(crate::signs::Retry { at: 150, wait: 8 });
        let i = item(Some(j));
        assert_eq!(state(&i, 152), State::Retries);
        assert_eq!(side(&i, 152), "in 6s");
        assert_eq!(state(&i, 159), State::Working);
    }

    #[test]
    fn servers_start_and_old_ones_are_forgotten() {
        let mut i = item(None);
        i.kind = Kind::Server;
        i.cpu = 0.0;
        assert_eq!(state(&i, 110), State::Starting);
        assert_eq!(state(&i, 200), State::Running);
        let later = 100 + 9 * 86_400;
        assert_eq!(state(&i, later), State::Forgotten);
        assert!(say(&i, later).contains("9 days"));
        i.work = 86_400_000;
        assert_eq!(state(&i, later), State::Running);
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

    #[test]
    fn a_planned_job_says_when_and_how_it_went() {
        let mut p = plans::tests::nightly();
        let now = job::now();
        p.next = Some(now + 4 * 3600 + 25 * 60);
        let mut all = Vec::new();
        crate::procs::add_plans(&mut all, vec![p], now);
        let mut i = all.remove(0);
        assert!(!i.running() && !unknown(&i));
        assert_eq!(state(&i, now).word(), "Scheduled");
        assert_eq!(facts(&i, &[], now).big, "4:25");
        assert!(say(&i, now).contains("every day at 02:00. No run has been seen yet."));
        let p = i.plan.as_mut().unwrap();
        p.past = [Run::Good, Run::Missed, Run::Good]
            .map(|run| plans::Past {
                at: now,
                run,
                last: String::new(),
            })
            .into();
        assert!(say(&i, now).contains("Of its last 3 runs, it did not start once."));
        i.plan.as_mut().unwrap().next = None;
        assert_eq!(side(&i, now), "every day at 02:00");
        assert_eq!(facts(&i, &[], now).due, None);
    }

    #[test]
    fn each_unknown_program_can_have_its_own_drawing() {
        let mut i = item(Some(Job {
            tail: vec!["shard 3 flushed".into()],
            last_output: job::now(),
            ..Job::default()
        }));
        i.kind = Kind::Other;
        i.name = "ingest".into();
        let mut c = Config::default();
        assert_eq!(form(&i, &c), Form::Tape);
        assert!(caption(&i, Form::Tape).contains("shard 3 flushed"));
        assert!(say(&i, job::now()).contains("does not guess"));
        c.taught.insert("ingest".into(), Form::Wave);
        assert_eq!(form(&i, &c), Form::Wave);
        i.name = "other".into();
        assert_eq!(form(&i, &c), Form::Tape);
    }
}
