//! Finds what is running and folds each program and its helpers into one item.

use crate::{
    config::{home, Show},
    containers::{Condition, Container},
    heard,
    job::{self, Job},
    known::{self, Kind, SHELLS},
    landed::{Place, Trail},
    notes,
    plans::Plan,
};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// One process as the system reports it.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    pub pid: u32,
    pub parent: u32,
    pub command: Vec<String>,
    pub exe: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    pub cpu: f32,
    pub memory: u64,
    pub start: u64,
    /// Processor time since it started, in milliseconds.
    pub work: u64,
    pub ports: BTreeSet<Port>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Port {
    pub number: u16,
    /// Whether other computers can reach it.
    pub open: bool,
}

/// One card on the screen.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub pid: u32,
    /// Every process that belongs to it, with its start time.
    pub members: Vec<(u32, u64)>,
    pub name: String,
    pub kind: Kind,
    pub project: Option<String>,
    /// The folder of its project. Two projects can have the same name.
    pub root: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    pub by: String,
    /// The AI tool that started it.
    pub starter: Option<u32>,
    pub ports: BTreeSet<Port>,
    pub cpu: f32,
    pub memory: u64,
    pub start: u64,
    pub job: Option<Job>,
    pub container: Option<Container>,
    /// Set for what starts by itself later on.
    pub plan: Option<Plan>,
    /// Whether it is a part of the operating system.
    pub system: bool,
    /// Files that a download started without termi is writing.
    pub landed: Vec<Place>,
    /// Processor time of all its processes since they started, in milliseconds.
    pub work: u64,
    /// The port this one could not get, and the program that has it.
    pub rival: Option<(u16, String)>,
    /// What it is for, in the words of the AI tool that started it.
    pub purpose: Option<String>,
}

impl Item {
    /// Whether the user wants to see things like this.
    pub fn wanted(&self, show: &Show) -> bool {
        (show.docker || self.container.is_none())
            && (show.ended || self.job.as_ref().is_none_or(|j| j.ended.is_none()))
            && (show.system || !self.system)
    }

    pub fn running(&self) -> bool {
        !self.members.is_empty() || self.container.as_ref().is_some_and(Container::alive)
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum Role {
    /// An interactive shell or terminal. What it starts stands alone.
    Host,
    /// `sh -c`: only a step on the way to the real command.
    Passage,
    /// An AI tool. It is shown, and what it starts stands alone.
    Assistant,
    /// Part of the system or a desktop app, so not shown.
    App,
    /// termi itself.
    Own,
    Normal,
}

fn role(p: &Raw) -> Role {
    let name = known::program(&p.command);
    let exe = p.exe.as_deref().unwrap_or(Path::new("")).to_string_lossy();
    if name == "termi" {
        return Role::Own;
    }
    if known::lookup(&p.command).is_some_and(|k| k.1 == Kind::Assistant) {
        return Role::Assistant;
    }
    if SHELLS.contains(&name.as_str()) {
        let args = p.command.get(1..).unwrap_or_default();
        let dash_c = args
            .iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.ends_with('c'));
        return if dash_c {
            Role::Passage
        } else if args.iter().any(|a| !a.starts_with('-')) {
            Role::Normal
        } else {
            Role::Host
        };
    }
    if matches!(
        name.as_str(),
        "login" | "tmux" | "screen" | "zellij" | "tmux: server"
    ) || name.starts_with("iTermServer")
    {
        return Role::Host;
    }
    let system = [
        "/System/",
        "/usr/libexec/",
        "/usr/sbin/",
        "/Library/",
        "/usr/lib/",
        "/sbin/",
    ];
    // Python on a Mac runs from inside an app bundle of its own.
    let bundled = exe.contains(".app/Contents/") && !exe.contains("Python.app");
    // Apple keeps Git, Python and the build tools in folders like these.
    let tool = [
        "/Contents/Developer/",
        "/Library/Developer/CommandLineTools/",
        "/Library/Frameworks/Python.framework/",
        "/Library/Java/",
    ]
    .iter()
    .any(|s| exe.contains(s));
    // A server or database counts even when an app brings it along.
    let serves =
        known::lookup(&p.command).is_some_and(|k| matches!(k.1, Kind::Server | Kind::Database));
    let hidden = !tool && !serves && (bundled || system.iter().any(|s| exe.starts_with(s)));
    if hidden || p.command.is_empty() {
        return Role::App;
    }
    Role::Normal
}

/// The name of the desktop app that holds this program, such as "Cursor".
fn app_name(p: &Raw) -> Option<String> {
    p.exe
        .as_deref()?
        .iter()
        .find_map(|part| part.to_str()?.strip_suffix(".app").map(String::from))
}

/// Folds processes into items. `me` is this copy of termi.
pub fn fold(raw: &[Raw], jobs: &[Job], now: u64) -> Vec<Item> {
    let by_pid: HashMap<u32, &Raw> = raw.iter().map(|p| (p.pid, p)).collect();
    let job_of: HashMap<u32, &Job> = jobs
        .iter()
        .filter(|j| j.ended.is_none())
        .filter(|j| {
            by_pid
                .get(&j.pid)
                .is_some_and(|p| p.start.abs_diff(j.started) <= 3)
        })
        .map(|j| (j.pid, j))
        .collect();
    let roles: HashMap<u32, Role> = raw
        .iter()
        .map(|p| {
            let r = role(p);
            // A job is always shown, whatever kind of command it is.
            let r = if job_of.contains_key(&p.pid) && r != Role::Assistant {
                Role::Normal
            } else {
                r
            };
            (p.pid, r)
        })
        .collect();

    // The process each one belongs to, or nothing when it is not shown.
    let root = |p: &Raw| -> Option<u32> {
        let mut best = match roles[&p.pid] {
            Role::Normal | Role::Assistant => Some(p.pid),
            _ => None,
        };
        let mut at = p;
        for _ in 0..64 {
            let stands_alone = job_of.contains_key(&at.pid) || roles[&at.pid] == Role::Assistant;
            let Some(parent) = by_pid.get(&at.parent).filter(|q| q.pid != at.pid) else {
                break;
            };
            if stands_alone {
                break;
            }
            match roles[&parent.pid] {
                Role::Normal => best = Some(parent.pid),
                Role::Passage => {}
                Role::Assistant => {
                    let helper = best
                        .and_then(|b| by_pid.get(&b))
                        .is_some_and(|b| known::is_tool_helper(&b.command));
                    if helper {
                        best = Some(parent.pid);
                    }
                    break;
                }
                Role::Host | Role::App | Role::Own => break,
            }
            at = parent;
        }
        best
    };

    let mut groups: HashMap<u32, Vec<&Raw>> = HashMap::new();
    for p in raw {
        if let Some(r) = root(p) {
            groups.entry(r).or_default().push(p);
        }
    }

    let mut items: Vec<Item> = groups
        .into_iter()
        .filter_map(|(pid, mut members)| {
            let top = by_pid[&pid];
            let job = job_of.get(&pid).copied();
            let ports: BTreeSet<Port> = members.iter().flat_map(|p| p.ports.clone()).collect();
            // Commands that come and go in a blink would only flicker.
            let brief = now.saturating_sub(top.start) < 2;
            // What a desktop app starts for itself is part of that app.
            let inner = roles[&pid] == Role::Normal
                && ports.is_empty()
                && by_pid
                    .get(&top.parent)
                    .is_some_and(|p| roles[&p.pid] == Role::App);
            let small = known::is_shell_helper(&known::program(&top.command));
            if job.is_none() && (brief || inner || small) {
                return None;
            }
            members.sort_by_key(|p| (p.pid != pid, p.start, p.pid));
            let folder = job.map(|j| j.folder.clone()).or(top.folder.clone());
            let (name, kind) = if roles[&pid] == Role::Assistant {
                known::lookup(&top.command).map(|k| (k.0.to_string(), k.1))?
            } else {
                members
                    .iter()
                    .find_map(|p| known::lookup(&p.command))
                    .map(|k| (k.0.to_string(), k.1))
                    .unwrap_or_else(|| known::guess(&top.command, folder.as_deref()))
            };
            let kind = match kind {
                Kind::Script | Kind::Other if !ports.is_empty() => Kind::Server,
                k => k,
            };
            let (by, starter) = started_by(top, &by_pid, &roles);
            Some(Item {
                key: job.map_or_else(|| format!("{pid}-{}", top.start), |j| j.id.clone()),
                pid,
                name,
                kind,
                project: None,
                root: None,
                by,
                starter,
                ports,
                cpu: members.iter().map(|p| p.cpu).sum(),
                memory: members.iter().map(|p| p.memory).sum(),
                start: top.start,
                members: members.iter().map(|p| (p.pid, p.start)).collect(),
                folder,
                job: job.cloned(),
                container: None,
                plan: None,
                system: false,
                landed: Vec::new(),
                work: members.iter().map(|p| p.work).sum(),
                rival: None,
                purpose: None,
            })
        })
        .collect();

    // Between the end of a command and its last record, the job is still there.
    let closing = |j: &Job| {
        j.ended.is_none()
            && !by_pid.contains_key(&j.pid)
            && by_pid
                .get(&j.watcher)
                .is_some_and(|w| roles[&w.pid] == Role::Own)
    };
    items.extend(jobs.iter().filter_map(|j| {
        if known_better(j, jobs) {
            None
        } else if closing(j) {
            Some(without_process(j))
        } else {
            ended(j, now)
        }
    }));
    sort(&mut items);
    items
}

fn sort(items: &mut [Item]) {
    items.sort_by(|a, b| {
        let boxed = |i: &Item| i.container.is_some();
        let both = boxed(a) && boxed(b);
        order(a)
            .cmp(&order(b))
            .then(boxed(a).cmp(&boxed(b)))
            // Docker rounds its times, so containers go by project and name.
            .then_with(|| {
                if both {
                    (&a.project, &a.name).cmp(&(&b.project, &b.name))
                } else {
                    b.start.cmp(&a.start)
                }
            })
            .then_with(|| a.key.cmp(&b.key))
    });
}

/// Puts containers among the other items.
pub fn add_containers(items: &mut Vec<Item>, found: Vec<Container>, now: u64) {
    items.extend(found.into_iter().map(|c| Item {
        key: format!("container-{}", c.id),
        pid: c.id.bytes().map(u32::from).sum(),
        members: Vec::new(),
        name: c.name.clone(),
        kind: c.kind,
        project: c.project.clone(),
        folder: c.folder.clone(),
        root: c.folder.as_deref().and_then(project),
        by: "Docker".into(),
        starter: None,
        ports: c.ports.clone(),
        cpu: c.cpu,
        memory: c.memory,
        start: now.saturating_sub(c.age),
        job: None,
        container: Some(c),
        plan: None,
        system: false,
        landed: Vec::new(),
        work: 0,
        rival: None,
        purpose: None,
    }));
    sort(items);
}

/// Puts what is planned for later after everything else.
pub fn add_plans(items: &mut Vec<Item>, plans: Vec<Plan>, now: u64) {
    // A run that went well is part of its plan soon after, so that they do not pile up.
    items.retain(|i| {
        !i.job.as_ref().is_some_and(|j| {
            let over = j.ended.is_some_and(|t| now.saturating_sub(t) > 120);
            over && !j.failed() && plans.iter().any(|p| p.ran(j))
        })
    });
    items.extend(plans.into_iter().map(|p| {
        let (name, kind) = known::describe(&p.command, p.folder.as_deref());
        let root = p.folder.as_deref().and_then(project);
        let folder_name = root.as_ref().and_then(|r| r.file_name());
        Item {
            key: format!("plan-{}-{}", p.by, p.id),
            pid: p.id.bytes().map(u32::from).sum(),
            members: Vec::new(),
            name,
            kind,
            project: folder_name.map(|n| n.to_string_lossy().into_owned()),
            root,
            folder: p.folder.clone(),
            by: p.by.into(),
            starter: None,
            ports: BTreeSet::new(),
            cpu: 0.0,
            memory: 0,
            start: 0,
            job: None,
            container: None,
            plan: Some(p),
            system: false,
            landed: Vec::new(),
            work: 0,
            rival: None,
            purpose: None,
        }
    }));
    sort(items);
}

/// Whether an AI tool told termi about the same download, and so knows more about it. What cannot be
/// matched for sure is shown twice, because hiding one that is not the same would be worse.
fn known_better(j: &Job, all: &[Job]) -> bool {
    let what = |j: &Job| known::describe(&j.command, Some(&j.folder));
    // The title that npm gives itself leaves its options out.
    let subject = |j: &Job| {
        let mut words = j.command.iter().rev();
        words.find(|a| !a.starts_with('-')).cloned()
    };
    let end = |j: &Job| j.ended.unwrap_or(u64::MAX - 9);
    j.watched
        && all.iter().any(|o| {
            heard::is_from(o)
                && subject(o) == subject(j)
                && o.folder == j.folder
                && o.started <= end(j) + 2
                && end(o) + 9 >= j.started
                && what(o) == what(j)
        })
}

/// Finished jobs stay for half an hour, failed ones for two. What was only seen in the background
/// stays for a day, because the user was not there.
fn ended(j: &Job, now: u64) -> Option<Item> {
    let ago = now.saturating_sub(j.ended?);
    let most = match () {
        () if j.watched => job::KEEP_FOR,
        () if j.failed() => 7200,
        () => 1800,
    };
    if ago > most {
        return None;
    }
    Some(without_process(j))
}

fn without_process(j: &Job) -> Item {
    let (name, kind) = known::describe(&j.command, Some(&j.folder));
    Item {
        key: j.id.clone(),
        pid: j.pid,
        members: Vec::new(),
        name,
        kind,
        project: None,
        root: None,
        starter: None,
        folder: Some(j.folder.clone()),
        by: if j.by.is_empty() {
            "Not known".into()
        } else {
            j.by.clone()
        },
        ports: BTreeSet::new(),
        cpu: 0.0,
        memory: 0,
        start: j.started,
        job: Some(j.clone()),
        container: None,
        plan: None,
        system: false,
        landed: Vec::new(),
        work: 0,
        rival: None,
        purpose: Some(j.purpose.clone()).filter(|p| !p.is_empty()),
    }
}

/// All that runs now or is planned, read once. It takes a second or so.
pub fn gather() -> Vec<Item> {
    let mut scanner = Scanner::default();
    let mut docker = crate::containers::Reader::default();
    let nobody = std::collections::HashSet::new();
    scanner.scan();
    docker.read(&nobody);
    // CPU use is measured between two readings.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let now = job::now();
    let mut items = scanner.scan();
    add_containers(&mut items, docker.read(&nobody).unwrap_or_default(), now);
    add_plans(&mut items, crate::plans::Reader::default().read(), now);
    let show = crate::config::Config::load().unwrap_or_default().show;
    items.retain(|i| i.wanted(&show));
    items
}

/// Parts of the system that use a port. They are only shown when the user wants them.
fn system_parts(raw: &[Raw], items: &[Item]) -> Vec<Item> {
    let own = |p: &Raw| {
        let exe = p.exe.as_deref().unwrap_or(Path::new(""));
        ["/System/", "/usr/libexec/", "/usr/sbin/", "/usr/lib/"]
            .iter()
            .any(|s| exe.starts_with(s))
    };
    let shown = |p: &Raw| items.iter().any(|i| i.members.iter().any(|m| m.0 == p.pid));
    raw.iter()
        .filter(|p| !p.ports.is_empty() && role(p) == Role::App && own(p) && !shown(p))
        .map(|p| {
            let name = p.exe.as_deref().and_then(Path::file_name);
            let mut i = Item {
                key: format!("{}-{}", p.pid, p.start),
                pid: p.pid,
                members: vec![(p.pid, p.start)],
                name: name.unwrap_or_default().to_string_lossy().into_owned(),
                kind: Kind::Server,
                project: None,
                root: None,
                folder: None,
                by: String::new(),
                starter: None,
                ports: p.ports.clone(),
                cpu: p.cpu,
                memory: p.memory,
                start: p.start,
                job: None,
                container: None,
                plan: None,
                system: false,
                landed: Vec::new(),
                work: p.work,
                rival: None,
                purpose: None,
            };
            part_of_system(&mut i);
            i
        })
        .collect()
}

pub fn part_of_system(i: &mut Item) {
    i.system = true;
    i.by = if cfg!(target_os = "macos") {
        "macOS".into()
    } else {
        "The system".into()
    };
}

/// What needs the user comes first, background tools last.
fn order(i: &Item) -> u8 {
    if i.system {
        return 9;
    }
    if let Some(p) = &i.plan {
        return if p.trouble() { 2 } else { 8 };
    }
    if let Some(c) = &i.container {
        return match c.condition {
            Condition::Running | Condition::Paused => 4,
            _ => 2,
        };
    }
    match (&i.job, i.kind) {
        (Some(j), _) if j.question.is_some() => 0,
        (Some(j), _) if j.ended.is_none() => 1,
        (Some(j), _) if j.failed() => 2,
        (None, Kind::Build | Kind::Install | Kind::Download | Kind::Test) => 3,
        (None, Kind::Server | Kind::Database) => 4,
        (Some(_), _) => 5,
        (None, Kind::Assistant) => 7,
        (None, _) => 6,
    }
}

fn started_by(
    p: &Raw,
    by_pid: &HashMap<u32, &Raw>,
    roles: &HashMap<u32, Role>,
) -> (String, Option<u32>) {
    let mut shell = None;
    let mut at = p;
    for _ in 0..64 {
        let Some(parent) = by_pid.get(&at.parent).filter(|q| q.pid != at.pid) else {
            break;
        };
        match roles[&parent.pid] {
            Role::Assistant => {
                let name =
                    known::lookup(&parent.command).map_or_else(String::new, |k| k.0.to_string());
                return (name, Some(parent.pid));
            }
            Role::Host if shell.is_none() => {
                let name = known::program(&parent.command);
                if SHELLS.contains(&name.as_str()) {
                    shell = Some(format!("You, in {name}"));
                } else if name.starts_with("tmux") {
                    shell = Some("tmux".into());
                }
            }
            Role::App if shell.is_none() => {
                if let Some(app) = app_name(parent) {
                    return (app, None);
                }
            }
            _ => {}
        }
        at = parent;
    }
    (shell.unwrap_or_else(|| "Not known".into()), None)
}

/// The timer that started this copy of termi. `above` holds the names of the processes above it,
/// the nearest first. Timers belong to the system, so nothing but their name can be read.
fn timer(above: &[String], first_session: bool, service: bool) -> Option<&'static str> {
    const STEPS: [&str; 5] = ["env", "nice", "timeout", "caffeinate", "ionice"];
    let first = above
        .iter()
        .map(|n| n.trim_start_matches('-'))
        .find(|n| !SHELLS.contains(n) && !STEPS.contains(n));
    match first {
        Some("cron" | "crond" | "CRON") => Some("cron"),
        // What a closed terminal leaves behind ends up under launchd too, in a session of its own.
        Some("launchd") | None if first_session => Some("launchd"),
        Some("systemd") if service => Some("systemd"),
        _ => None,
    }
}

/// The processes above this one, the nearest first.
pub fn above() -> Vec<u32> {
    let mut system = System::new();
    let mut at = Pid::from_u32(std::process::id());
    let mut all = Vec::new();
    while all.len() < 8 {
        let (one, what) = ([at], ProcessRefreshKind::nothing());
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&one), true, what);
        let Some(p) = system.process(at).and_then(|p| p.parent()) else {
            break;
        };
        all.push(p.as_u32());
        at = p;
    }
    all
}

/// All processes of the user.
pub fn running() -> Vec<Raw> {
    let mut scanner = Scanner::default();
    scanner.refresh();
    scanner.raw()
}

/// Names whoever started this copy of termi, such as "Claude Code".
pub fn who_started_this() -> String {
    let mut scanner = Scanner::default();
    scanner.refresh();
    let mut above = Vec::new();
    let mut at = Pid::from_u32(std::process::id());
    while let Some(p) = scanner.system.process(at).and_then(|p| p.parent()) {
        let Some(name) = scanner.system.process(p).map(|p| p.name()) else {
            break;
        };
        above.push(name.to_string_lossy().into_owned());
        if p == at || above.len() > 64 {
            break;
        }
        at = p;
    }
    // SAFETY: getsid only reads.
    let first_session = cfg!(target_os = "macos") && unsafe { libc::getsid(0) } == 1;
    let service = std::env::var_os("INVOCATION_ID").is_some();
    if let Some(timer) = timer(&above, first_session, service) {
        return timer.into();
    }
    let raw = scanner.raw();
    let by_pid: HashMap<u32, &Raw> = raw.iter().map(|p| (p.pid, p)).collect();
    let roles = raw.iter().map(|p| (p.pid, role(p))).collect();
    by_pid
        .get(&std::process::id())
        .map_or_else(String::new, |p| started_by(p, &by_pid, &roles).0)
}

/// A download or install that runs without `termi run`.
#[derive(Clone)]
pub struct Fetch {
    pub pid: u32,
    pub start: u64,
    pub command: Vec<String>,
    pub kind: Kind,
    pub folder: PathBuf,
    pub by: String,
    pub family: Vec<u32>,
}

/// Reads the process table. Keep one of these, because CPU use needs two readings.
pub struct Scanner {
    system: System,
    uid: u32,
    ports: HashMap<u32, BTreeSet<Port>>,
    projects: HashMap<PathBuf, Option<PathBuf>>,
    trails: HashMap<String, Trail>,
    round: u32,
    /// Where the files are of downloads that were seen in the background.
    found: HashMap<(String, Option<u64>), Vec<Place>>,
}

impl Default for Scanner {
    fn default() -> Self {
        Scanner {
            system: System::new(),
            // SAFETY: getuid cannot fail and touches no memory.
            uid: unsafe { libc::getuid() },
            ports: HashMap::new(),
            projects: HashMap::new(),
            trails: HashMap::new(),
            round: 0,
            found: HashMap::new(),
        }
    }
}

impl Scanner {
    fn refresh(&mut self) {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_user(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cwd(UpdateKind::OnlyIfNotSet)
                .without_tasks(),
        );
    }

    pub fn scan(&mut self) -> Vec<Item> {
        self.refresh();
        // Ports change rarely and cost more to read.
        if self.round.is_multiple_of(3) {
            self.read_ports();
        }
        self.round = self.round.wrapping_add(1);
        let raw = self.raw();
        let mut items = fold(&raw, &job::read_all(), job::now());
        for i in &mut items {
            if let Some(folder) = &i.folder {
                i.root = self
                    .projects
                    .entry(folder.clone())
                    .or_insert_with(|| project(folder))
                    .clone();
                let name = i.root.as_ref().and_then(|r| r.file_name());
                i.project = name.map(|n| n.to_string_lossy().into_owned());
            }
        }
        let notes = notes::all();
        if !notes.is_empty() {
            let by_pid: HashMap<u32, &Raw> = raw.iter().map(|p| (p.pid, p)).collect();
            for i in items.iter_mut().filter(|i| i.purpose.is_none()) {
                let tool = i.starter.filter(|_| !i.members.is_empty());
                i.purpose = tool.and_then(|t| notes::about(&notes, &by_pid, i.pid, t));
            }
        }
        self.follow_downloads(&mut items);
        name_rivals(&mut items);
        items.extend(system_parts(&raw, &items));
        items
    }

    /// Downloads started without termi do not say where they write, but the system knows.
    fn follow_downloads(&mut self, items: &mut [Item]) {
        self.trails.retain(|k, _| items.iter().any(|i| i.key == *k));
        for i in items {
            if i.kind != Kind::Download || i.job.is_some() {
                continue;
            }
            let folder = i.folder.clone().unwrap_or_else(home);
            let trail = self
                .trails
                .entry(i.key.clone())
                .or_insert_with(|| Trail::new(&[], i.kind, &folder, i.start));
            let pids: Vec<u32> = i.members.iter().map(|m| m.0).collect();
            trail.watch(&pids);
            i.landed = trail.places();
        }
    }

    /// What was only seen in the background left notes. The files are looked for here, once.
    /// Only the screen does this. The Mac app would have to ask the user for permission.
    pub fn find_watched(&mut self, items: &mut [Item]) {
        let end = |i: &Item| i.job.as_ref().and_then(|j| j.ended);
        self.found
            .retain(|k, _| items.iter().any(|i| i.key == k.0 && end(i) == k.1));
        for i in items {
            // The same command again has the same name, but not the same end.
            let (key, kind) = ((i.key.clone(), end(i)), i.kind);
            let Some(j) = i.job.as_mut().filter(|j| j.watched) else {
                continue;
            };
            let look = || {
                let trail = Trail::new(&j.command, kind, &j.folder, j.started);
                trail.again(&j.wrote).places()
            };
            j.landed = self.found.entry(key).or_insert_with(look).clone();
        }
    }

    /// The same without a look at any folder, for watching in the background. The second part has
    /// each download and install that termi did not start: its process, command and family.
    pub fn glance(&mut self) -> (Vec<Item>, Vec<Fetch>) {
        self.refresh();
        // Once a minute is enough to tell a server from a script.
        if self.round.is_multiple_of(12) {
            self.read_ports();
        }
        self.round = self.round.wrapping_add(1);
        let raw = self.raw();
        let items = fold(&raw, &job::read_all(), job::now());
        let fetches = items
            .iter()
            .filter(|i| i.job.is_none() && matches!(i.kind, Kind::Download | Kind::Install))
            .filter_map(|i| {
                let mut all = i.members.iter();
                let p = all.find_map(|m| {
                    let p = raw.iter().find(|p| p.pid == m.0)?;
                    (known::lookup(&p.command)?.1 == i.kind).then_some(p)
                })?;
                Some(Fetch {
                    pid: p.pid,
                    start: p.start,
                    command: p.command.clone(),
                    kind: i.kind,
                    folder: p.folder.clone()?,
                    by: i.by.clone(),
                    family: i.members.iter().map(|m| m.0).collect(),
                })
            })
            .collect();
        (items, fetches)
    }

    /// Whether this very process is still there.
    pub fn lives(&self, pid: u32, start: u64) -> bool {
        let p = self.system.process(Pid::from_u32(pid));
        p.is_some_and(|p| p.start_time() == start)
    }

    fn raw(&self) -> Vec<Raw> {
        self.system
            .processes()
            .values()
            .filter(|p| p.user_id().is_some_and(|u| **u == self.uid))
            .filter(|p| !in_container(p.pid().as_u32()))
            .map(|p| Raw {
                pid: p.pid().as_u32(),
                parent: p.parent().map_or(0, Pid::as_u32),
                command: known::split(
                    &p.cmd()
                        .iter()
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                ),
                exe: p.exe().map(Path::to_path_buf),
                folder: p.cwd().map(Path::to_path_buf),
                cpu: p.cpu_usage(),
                memory: p.memory(),
                start: p.start_time(),
                work: p.accumulated_cpu_time(),
                ports: self
                    .ports
                    .get(&p.pid().as_u32())
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect()
    }

    fn read_ports(&mut self) {
        let Ok(all) = listeners::get_all() else {
            return;
        };
        self.ports.clear();
        for l in all {
            if l.protocol == listeners::Protocol::TCP && l.state == listeners::SocketState::Listen {
                self.ports.entry(l.process.pid).or_default().insert(Port {
                    number: l.socket.port(),
                    open: !l.socket.ip().is_loopback(),
                });
            }
        }
    }
}

/// Finds who has the port that a failed job wanted.
fn name_rivals(items: &mut [Item]) {
    let holders: HashMap<u16, String> = items
        .iter()
        .flat_map(|i| i.ports.iter().map(|p| (p.number, i.name.clone())))
        .collect();
    for i in items {
        let Some(j) = &i.job else { continue };
        let mut ports = j.wanted_port().into_iter().chain(j.numbers());
        i.rival = ports.find_map(|p| Some((p, holders.get(&p)?.clone())));
    }
}

/// On Linux, programs in containers are in the same list. They have cards of their own.
fn in_container(pid: u32) -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|c| {
            ["docker", "containerd", "libpod"]
                .iter()
                .any(|n| c.contains(&format!("/{n}")) || c.contains(&format!("{n}-")))
        })
}

/// The project a folder belongs to: the nearest one under version control.
fn project(folder: &Path) -> Option<PathBuf> {
    let home = home();
    let inside: Vec<&Path> = folder
        .ancestors()
        .take_while(|p| *p != home && p.parent().is_some())
        .collect();
    let holds = |names: &[&str]| {
        inside
            .iter()
            .find(|p| names.iter().any(|n| p.join(n).exists()))
            .copied()
    };
    holds(&[".git"])
        .or_else(|| holds(&["package.json", "Cargo.toml", "pyproject.toml", "go.mod"]))
        .map(Path::to_path_buf)
}

/// Asks the members of an item to stop. Returns how many were asked.
///
/// Each one is checked again first, because the system reuses process numbers.
pub fn stop(members: &[(u32, u64)], force: bool) -> usize {
    let pids: Vec<Pid> = members.iter().map(|m| Pid::from_u32(m.0)).collect();
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing(),
    );
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    members
        .iter()
        .filter(|(pid, start)| {
            *pid > 1
                && *pid != std::process::id()
                && system
                    .process(Pid::from_u32(*pid))
                    .is_some_and(|p| p.start_time() == *start)
        })
        // SAFETY: kill has no memory effects. The number was checked just above.
        .filter(|(pid, _)| unsafe { libc::kill(*pid as i32, signal) } == 0)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, parent: u32, command: &str) -> Raw {
        Raw {
            pid,
            parent,
            command: command.split(' ').map(String::from).collect(),
            exe: Some(PathBuf::from("/opt/bin/x")),
            folder: Some("/code/shop".into()),
            cpu: 1.0,
            start: 100,
            ..Raw::default()
        }
    }

    fn names(items: &[Item]) -> Vec<(&str, usize)> {
        items
            .iter()
            .map(|i| (i.name.as_str(), i.members.len()))
            .collect()
    }

    #[test]
    fn only_parts_of_the_system_with_a_port_count() {
        let mut a = raw(20, 1, "/usr/libexec/rapportd");
        a.exe = Some("/usr/libexec/rapportd".into());
        let mut b = a.clone();
        b.pid = 21;
        b.ports.insert(Port {
            number: 7000,
            open: true,
        });
        let parts = system_parts(&[a, b], &[]);
        assert_eq!((parts.len(), parts[0].name.as_str()), (1, "rapportd"));
        assert!(!parts[0].wanted(&Show::default()));
    }

    #[test]
    fn timers_are_known_by_what_is_above() {
        let who = |above: &str, first: bool, service: bool| {
            let above: Vec<String> = above.split(' ').map(String::from).collect();
            timer(&above, first, service)
        };
        assert_eq!(who("sh cron cron launchd", false, false), Some("cron"));
        assert_eq!(who("launchd", true, false), Some("launchd"));
        assert_eq!(who("bash sh launchd", true, false), Some("launchd"));
        assert_eq!(who("sh systemd systemd", false, true), Some("systemd"));
        for (above, first, service) in [
            ("-zsh login Terminal launchd", true, false),
            ("zsh launchd", false, false),
            ("zsh tmux launchd", true, false),
            ("bash gnome-terminal- systemd", false, true),
            ("sh node cron", false, false),
        ] {
            assert_eq!(who(above, first, service), None, "{above}");
        }
    }

    #[test]
    fn a_server_and_its_helpers_become_one_item() {
        let mut next = raw(12, 11, "next-server");
        next.ports.insert(Port {
            number: 3000,
            open: false,
        });
        let all = [
            raw(5, 1, "-zsh"),
            raw(10, 5, "npm run dev"),
            raw(11, 10, "sh -c next"),
            next,
        ];
        let items = fold(&all, &[], 1000);
        assert_eq!(names(&items), [("Next.js", 3)]);
        assert_eq!(items[0].by, "You, in zsh");
        assert_eq!(items[0].ports.len(), 1);
        assert_eq!(items[0].cpu, 3.0);
    }

    #[test]
    fn work_started_by_an_ai_tool_stands_alone_but_its_helpers_do_not() {
        let all = [
            raw(5, 1, "claude"),
            raw(6, 5, "node firecrawl-mcp"),
            raw(7, 5, "zsh -c x"),
            raw(8, 7, "npm install"),
        ];
        let items = fold(&all, &[], 1000);
        assert_eq!(names(&items), [("npm install", 1), ("Claude Code", 2)]);
        assert_eq!(items[0].by, "Claude Code");
    }

    #[test]
    fn desktop_apps_shells_and_termi_are_left_out() {
        let mut app = raw(5, 1, "Cursor");
        app.exe = Some("/Applications/Cursor.app/Contents/MacOS/Cursor".into());
        let all = [
            app,
            raw(6, 5, "-zsh"),
            raw(7, 6, "termi"),
            raw(8, 6, "node worker.js"),
        ];
        let items = fold(&all, &[], 1000);
        assert_eq!(names(&items), [("worker", 1)]);
    }

    #[test]
    fn developer_tools_in_system_folders_are_shown() {
        for exe in [
            "/Library/Java/JavaVirtualMachines/jdk-21.jdk/Contents/Home/bin/java",
            "/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework/Versions/3.9/Resources/Python.app/Contents/MacOS/Python",
            "/Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild",
        ] {
            let mut p = raw(5, 1, "tool x");
            p.exe = Some(exe.into());
            assert_eq!(role(&p), Role::Normal, "{exe}");
        }
        let mut p = raw(5, 1, "postgres -D data");
        p.exe = Some("/Applications/Postgres.app/Contents/Versions/17/bin/postgres".into());
        assert_eq!(role(&p), Role::Normal);
    }

    #[test]
    fn a_job_is_shown_even_when_it_is_a_shell_command() {
        let job = Job {
            id: "1".into(),
            pid: 8,
            started: 100,
            command: vec!["sh".into(), "-c".into(), "x".into()],
            ..Job::default()
        };
        let all = [
            raw(7, 1, "termi run"),
            raw(8, 7, "sh -c x"),
            raw(9, 8, "sleep 5"),
        ];
        let items = fold(&all, std::slice::from_ref(&job), 101);
        assert_eq!(items.len(), 1);
        assert!(items[0].job.is_some());
        // The command is gone, but termi run has not written the end yet.
        let mut job = job;
        job.watcher = 7;
        assert_eq!(fold(&all[..1], std::slice::from_ref(&job), 101).len(), 1);
        assert!(fold(&[], std::slice::from_ref(&job), 101).is_empty());
        // Another process that was given the same number is not this job.
        let mut other = all;
        other[1].start = 900;
        assert!(fold(&other, &[job], 1000).iter().all(|i| i.job.is_none()));
    }

    #[test]
    fn a_loop_of_parents_ends() {
        let all = [raw(8, 9, "a"), raw(9, 8, "b")];
        assert!(!fold(&all, &[], 1000).is_empty());
    }

    #[test]
    fn stop_checks_that_it_is_still_the_same_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert_eq!(stop(&[(child.id(), 1)], false), 0);
        assert!(child.try_wait().unwrap().is_none());
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::All, true);
        let start = system
            .process(Pid::from_u32(child.id()))
            .unwrap()
            .start_time();
        assert_eq!(stop(&[(child.id(), start)], false), 1);
        child.wait().unwrap();
    }

    #[test]
    fn a_download_seen_twice_is_shown_once() {
        let seen = Job {
            id: "1-1".into(),
            command: vec!["npm".into(), "install".into()],
            folder: "/code/shop".into(),
            started: 1000,
            ended: Some(1060),
            watched: true,
            ..Job::default()
        };
        let told = Job {
            id: "0-1".into(),
            ended: Some(1055),
            exit: Some(0),
            watched: false,
            ..seen.clone()
        };
        let keys = |jobs: &[Job], now| -> Vec<String> {
            fold(&[], jobs, now).into_iter().map(|i| i.key).collect()
        };
        assert_eq!(keys(&[seen.clone(), told.clone()], 1100), ["0-1"]);
        let other = Job {
            command: vec!["npm".into(), "install".into(), "left".into()],
            ..told.clone()
        };
        assert_eq!(keys(&[seen.clone(), other], 1100).len(), 2);
        let run = Job {
            id: "123-7".into(),
            ended: None,
            ..told.clone()
        };
        assert_eq!(keys(&[seen.clone(), run], 1100), ["1-1"]);
        let earlier = Job {
            started: 100,
            ended: Some(200),
            ..told
        };
        assert_eq!(keys(&[seen.clone(), earlier], 1100).len(), 2);
        // Nobody was there to see it, so it stays longer.
        assert_eq!(keys(std::slice::from_ref(&seen), 1060 + 80_000), ["1-1"]);
        assert!(keys(&[seen], 1060 + 90_000).is_empty());
    }
}
