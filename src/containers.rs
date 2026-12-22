//! Reads containers from Docker, or from anything that answers in the same way.
//!
//! termi talks to the local socket itself, so the `docker` command is not needed.

use crate::{
    config::home,
    known::Kind,
    procs::Port,
    progress::{Lines, Output},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

const PROJECT: &str = "com.docker.compose.project";
const FOLDER: &str = "com.docker.compose.project.working_dir";
const NEEDS: &str = "com.docker.compose.depends_on";
const SERVICE: &str = "com.docker.compose.service";
/// A container that failed longer ago than this is old news.
const RECENT: u64 = 3600;
/// Also how a container ends when it is forced to stop, so it needs a second look.
pub const OUT_OF_MEMORY: i64 = 137;
const LARGEST_ANSWER: u64 = 16_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Condition {
    Running,
    Unhealthy,
    Restarting,
    Paused,
    /// It stopped with this error.
    Failed(i64),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub kind: Kind,
    pub project: Option<String>,
    /// Its name within the project, and the ones it needs before it starts.
    pub service: Option<String>,
    pub needs: Vec<String>,
    pub folder: Option<PathBuf>,
    pub ports: BTreeSet<Port>,
    pub condition: Condition,
    /// Seconds in this condition, as Docker rounds it.
    pub age: u64,
    pub cpu: f32,
    pub memory: u64,
    /// Its latest output, read only while someone looks at it.
    pub log: Option<Vec<String>>,
}

impl Container {
    pub fn alive(&self) -> bool {
        !matches!(self.condition, Condition::Failed(_))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", default)]
#[derive(Default)]
struct Listed {
    id: String,
    names: Vec<String>,
    image: String,
    state: String,
    status: String,
    ports: Option<Vec<ListedPort>>,
    labels: Option<HashMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListedPort {
    #[serde(rename = "IP", default)]
    ip: String,
    public_port: Option<u16>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Stats {
    cpu_stats: Cpu,
    memory_stats: Memory,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Cpu {
    cpu_usage: Usage,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Usage {
    /// Nanoseconds of processor time since it started.
    total_usage: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Memory {
    usage: u64,
    stats: HashMap<String, u64>,
}

fn condition(l: &Listed) -> Option<(Condition, u64)> {
    let age = age(&l.status);
    let c = match l.state.as_str() {
        "running" if l.status.contains("(unhealthy)") => Condition::Unhealthy,
        "running" => Condition::Running,
        "restarting" => Condition::Restarting,
        "paused" => Condition::Paused,
        "exited" => {
            let code = l.status.split(['(', ')']).nth(1)?.parse().ok()?;
            // 143 is how a normal stop ends, and 255 is Docker itself stopping.
            if matches!(code, 0 | 143 | 255) || age > RECENT {
                return None;
            }
            Condition::Failed(code)
        }
        _ => return None,
    };
    Some((c, age))
}

/// Reads the seconds from words like "Up 15 hours (healthy)" or "Exited (1) About a minute ago".
fn age(status: &str) -> u64 {
    let words: Vec<&str> = status.split_whitespace().collect();
    let unit = |w: &str| {
        Some(match w.trim_end_matches('s') {
            "second" => 1,
            "minute" => 60,
            "hour" => 3600,
            "day" => 86_400,
            "week" => 604_800,
            "month" => 2_592_000,
            "year" => 31_536_000,
            _ => return None,
        })
    };
    words
        .windows(2)
        .find_map(|w| Some(w[0].parse().unwrap_or(1) * unit(w[1])?))
        .unwrap_or(0)
}

fn kind(words: &str) -> Kind {
    const STORES: [&str; 14] = [
        "postgres",
        "pgvector",
        "postgis",
        "timescale",
        "mysql",
        "mariadb",
        "redis",
        "valkey",
        "mongo",
        "clickhouse",
        "elasticsearch",
        "cassandra",
        "memcached",
        "mssql",
    ];
    // A tool for a database, such as phpmyadmin, only names it in part.
    let last = words.rsplit('/').next().unwrap_or(words);
    let last = last.split([':', '@']).next().unwrap_or(last);
    let tool = [
        "express",
        "exporter",
        "insight",
        "commander",
        "admin",
        "backup",
    ];
    let is_tool = tool.iter().any(|t| last.contains(t));
    if !is_tool && STORES.iter().any(|s| last.starts_with(s)) {
        Kind::Database
    } else {
        Kind::Server
    }
}

fn describe(l: Listed) -> Option<Container> {
    let (condition, age) = condition(&l)?;
    // The id goes into addresses, so it must be nothing but an id.
    if l.id.is_empty() || !l.id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let labels = l.labels.unwrap_or_default();
    let label = |k: &str| labels.get(k).filter(|v| !v.is_empty()).cloned();
    let own = l.names.first().map_or_else(
        || l.id.chars().take(12).collect(),
        |n| n.trim_start_matches('/').to_string(),
    );
    let project = label(PROJECT);
    // Compose names things "project-service-1". The project has its own line on the card.
    let name = match (label(SERVICE), &project) {
        (Some(s), Some(p)) if own.starts_with(p.as_str()) => s,
        _ => own,
    };
    Some(Container {
        kind: kind(&l.image),
        name,
        image: l.image,
        project,
        service: label(SERVICE),
        needs: label(NEEDS).map_or_else(Vec::new, |n| {
            // Each one looks like "db:service_started:false".
            let name = |s: &str| s.split(':').next().unwrap_or(s).to_string();
            n.split(',').map(name).collect()
        }),
        folder: label(FOLDER).map(PathBuf::from).filter(|p| p.is_dir()),
        ports: l
            .ports
            .unwrap_or_default()
            .iter()
            .filter_map(|p| {
                Some(Port {
                    number: p.public_port?,
                    open: !matches!(p.ip.as_str(), "127.0.0.1" | "::1"),
                })
            })
            .collect(),
        condition,
        age,
        cpu: 0.0,
        memory: 0,
        log: None,
        id: l.id,
    })
}

/// One container that is not understood must not hide the others.
fn read_list(data: &[u8]) -> Option<Vec<Container>> {
    let all: Vec<serde_json::Value> = serde_json::from_slice(data).ok()?;
    Some(
        all.into_iter()
            .filter_map(|v| describe(serde_json::from_value(v).ok()?))
            .collect(),
    )
}

fn ran_out_of_memory(socket: &Path, id: &str) -> bool {
    ask(
        socket,
        "GET",
        &format!("/containers/{id}/json"),
        Duration::from_secs(3),
    )
    .ok()
    .and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok())
    .is_some_and(|v| v["State"]["OOMKilled"] == true)
}

/// Where Docker listens, in the order the `docker` command would look.
fn sockets() -> Vec<PathBuf> {
    if let Ok(host) = std::env::var("DOCKER_HOST") {
        // Another machine's containers do not run in this terminal.
        return host
            .strip_prefix("unix://")
            .map(PathBuf::from)
            .into_iter()
            .collect();
    }
    let home = home();
    let mut all: Vec<PathBuf> = chosen_context(&home).into_iter().collect();
    all.push("/var/run/docker.sock".into());
    for place in [
        ".orbstack/run/docker.sock",
        ".docker/run/docker.sock",
        ".colima/default/docker.sock",
        ".rd/docker.sock",
    ] {
        all.push(home.join(place));
    }
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
        all.push(Path::new(&run).join("docker.sock"));
        all.push(Path::new(&run).join("podman/podman.sock"));
    }
    all
}

/// The socket picked with `docker context use`.
fn chosen_context(home: &Path) -> Option<PathBuf> {
    let read = |p: PathBuf| -> Option<serde_json::Value> {
        serde_json::from_slice(&fs::read(p).ok()?).ok()
    };
    let docker = home.join(".docker");
    let config = read(docker.join("config.json"))?;
    let name = config["currentContext"].as_str()?;
    fs::read_dir(docker.join("contexts/meta"))
        .ok()?
        .flatten()
        .filter_map(|d| read(d.path().join("meta.json")))
        .find(|m| m["Name"] == name)?["Endpoints"]["docker"]["Host"]
        .as_str()?
        .strip_prefix("unix://")
        .map(PathBuf::from)
}

fn ask(socket: &Path, method: &str, path: &str, patience: Duration) -> io::Result<Vec<u8>> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(patience))?;
    s.set_write_timeout(Some(patience))?;
    // Sent in one piece, so that nobody can answer half a question.
    let question = format!(
        "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    s.write_all(question.as_bytes())?;
    let mut all = Vec::new();
    s.take(LARGEST_ANSWER).read_to_end(&mut all)?;
    body(&all)
}

/// Checks an HTTP answer and returns what it holds.
fn body(all: &[u8]) -> io::Result<Vec<u8>> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_string());
    let end = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad("the answer was cut short"))?;
    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
    let mut rest = &all[end + 4..];
    let mut out = Vec::new();
    if head.contains("transfer-encoding: chunked") {
        loop {
            let line = rest
                .windows(2)
                .position(|w| w == b"\r\n")
                .ok_or_else(|| bad("the answer was cut short"))?;
            let size = std::str::from_utf8(&rest[..line])
                .ok()
                .and_then(|s| usize::from_str_radix(s.split(';').next()?.trim(), 16).ok())
                .ok_or_else(|| bad("the answer was not understood"))?;
            if size == 0 {
                break;
            }
            let from = line + 2;
            let to = from
                .checked_add(size)
                .filter(|t| t + 2 <= rest.len())
                .ok_or_else(|| bad("the answer was cut short"))?;
            out.extend_from_slice(&rest[from..to]);
            rest = &rest[to + 2..];
        }
    } else {
        out.extend_from_slice(rest);
    }
    let code = head.split_whitespace().nth(1).unwrap_or("");
    // 304 means that it had already stopped.
    if code.starts_with('2') || code == "304" {
        Ok(out)
    } else {
        #[derive(Serialize, Deserialize)]
        struct Problem {
            message: String,
        }
        let why = serde_json::from_slice::<Problem>(&out).map(|p| p.message);
        Err(io::Error::other(
            why.unwrap_or_else(|_| format!("Docker answered {code}")),
        ))
    }
}

/// Docker sends output and errors in one stream, each piece with a header of 8 bytes,
/// unless the container has a terminal of its own.
fn log_lines(data: &[u8]) -> Vec<String> {
    let mut pieces: Vec<(usize, &[u8])> = Vec::new();
    let mut rest = data;
    while let [stream @ 0..=2, 0, 0, 0, a, b, c, d, after @ ..] = rest {
        let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        let size = size.min(after.len());
        pieces.push((usize::from(*stream == 2), &after[..size]));
        rest = &after[size..];
    }
    if !rest.is_empty() {
        pieces.push((0, rest));
    }
    let mut readers = [Lines::default(), Lines::default()];
    let mut out = Vec::new();
    for (i, piece) in pieces {
        for o in readers[i].feed(piece) {
            if let Output::Line(s) = o {
                out.push(s);
            }
        }
    }
    out.extend(readers.iter().map(Lines::partial).filter(|l| !l.is_empty()));
    out
}

/// Reads containers. Keep one of these, because CPU use needs two readings.
#[derive(Default)]
pub struct Reader {
    socket: Option<PathBuf>,
    /// Processor time of each container, and when it was read.
    before: HashMap<String, (u64, Instant)>,
    /// Containers seen starting again that have not settled yet.
    restarts: HashSet<String>,
}

impl Reader {
    /// One that keeps restarting runs for a moment each time. It is still in trouble then.
    fn note_restarts(&mut self, all: &mut [Container]) {
        const SETTLED: u64 = 30;
        self.restarts
            .retain(|id| all.iter().any(|c| c.id == *id && c.alive()));
        for c in all {
            if c.condition == Condition::Restarting {
                self.restarts.insert(c.id.clone());
            } else if c.condition == Condition::Running && self.restarts.contains(&c.id) {
                if c.age < SETTLED {
                    c.condition = Condition::Restarting;
                } else {
                    self.restarts.remove(&c.id);
                }
            }
        }
    }

    /// Returns nothing when Docker is not running.
    pub fn read(&mut self, look_at: &HashSet<String>) -> Option<Vec<Container>> {
        const PATIENCE: Duration = Duration::from_secs(3);
        let list = |s: &Path| ask(s, "GET", "/containers/json?all=1", PATIENCE).ok();
        let known = self.socket.take();
        let (socket, data) = known
            .into_iter()
            .chain(sockets())
            .find_map(|s| Some((s.clone(), list(&s)?)))?;
        let mut all = read_list(&data)?;
        all.retain(|c| {
            c.condition != Condition::Failed(OUT_OF_MEMORY) || ran_out_of_memory(&socket, &c.id)
        });
        self.note_restarts(&mut all);
        let mut after = HashMap::new();
        for c in all.iter_mut() {
            if look_at.contains(&c.id) {
                let path = format!("/containers/{}/logs?stdout=1&stderr=1&tail=80", c.id);
                c.log = Some(match ask(&socket, "GET", &path, PATIENCE) {
                    Ok(d) => log_lines(&d),
                    Err(e) => vec![format!("Docker could not give its output: {e}")],
                });
            }
            if !c.alive() || c.condition == Condition::Restarting {
                continue;
            }
            let path = format!("/containers/{}/stats?stream=false&one-shot=true", c.id);
            let stats = ask(&socket, "GET", &path, PATIENCE)
                .ok()
                .and_then(|d| serde_json::from_slice::<Stats>(&d).ok());
            let Some(s) = stats else { continue };
            let (used, now) = (s.cpu_stats.cpu_usage.total_usage, Instant::now());
            if let Some((had, then)) = self.before.get(&c.id) {
                let passed = now.duration_since(*then).as_nanos().max(1) as f64;
                c.cpu = (used.saturating_sub(*had) as f64 / passed * 100.0) as f32;
            }
            after.insert(c.id.clone(), (used, now));
            // Files kept in memory for speed can be dropped, so they do not count.
            let files = s.memory_stats.stats.get("inactive_file").copied();
            c.memory = s.memory_stats.usage.saturating_sub(files.unwrap_or(0));
        }
        self.before = after;
        self.socket = Some(socket);
        Some(all)
    }
}

/// Stops a container. Docker gives it ten seconds to finish its work.
pub fn stop(id: &str, force: bool) -> io::Result<()> {
    let socket = sockets()
        .into_iter()
        .find(|s| UnixStream::connect(s).is_ok())
        .ok_or_else(|| io::Error::other("Docker is not running"))?;
    let what = if force { "kill" } else { "stop?t=10" };
    let path = format!("/containers/{id}/{what}");
    ask(&socket, "POST", &path, Duration::from_secs(30)).map(|_| ())
}

pub fn start(id: &str) -> io::Result<()> {
    let socket = sockets()
        .into_iter()
        .find(|s| UnixStream::connect(s).is_ok())
        .ok_or_else(|| io::Error::other("Docker is not running"))?;
    let path = format!("/containers/{id}/start");
    ask(&socket, "POST", &path, Duration::from_secs(30)).map(|_| ())
}

/// Puts what others need first.
pub fn in_order(mut left: Vec<Container>) -> Vec<Container> {
    let mut all = Vec::new();
    while !left.is_empty() {
        let ready = |c: &Container| {
            !left
                .iter()
                .any(|o| o.id != c.id && o.service.as_ref().is_some_and(|s| c.needs.contains(s)))
        };
        // Two that need each other can start in any order.
        let next = left.iter().position(ready).unwrap_or(0);
        all.push(left.remove(next));
    }
    all
}

#[derive(Default)]
struct Shared {
    found: Vec<Container>,
    look_at: HashSet<String>,
    problems: Vec<String>,
}

/// Reads containers in the background, so that a slow Docker never holds up the screen.
#[derive(Clone, Default)]
pub struct Watcher(Arc<Mutex<Shared>>);

impl Watcher {
    pub fn start() -> Watcher {
        let w = Watcher::default();
        let shared = w.clone();
        thread::spawn(move || {
            let mut reader = Reader::default();
            let mut quick = true;
            loop {
                let began = Instant::now();
                let look_at = shared.lock().look_at.clone();
                let found = reader.read(&look_at);
                let pause = match (&found, quick) {
                    // CPU use needs two readings, so the second one comes quickly.
                    (Some(_), true) => Duration::from_millis(300),
                    (Some(_), false) => Duration::from_secs(1),
                    (None, _) => Duration::from_secs(5),
                };
                quick = found.is_none();
                shared.lock().found = found.unwrap_or_default();
                thread::sleep(pause.saturating_sub(began.elapsed()).max(pause / 4));
            }
        });
        w
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn found(&self) -> Vec<Container> {
        self.lock().found.clone()
    }

    /// Says whose output is on the screen now.
    pub fn look_at(&self, ids: HashSet<String>) {
        self.lock().look_at = ids;
    }

    #[cfg(test)]
    pub fn look_at_now(&self) -> HashSet<String> {
        self.lock().look_at.clone()
    }

    pub fn stop(&self, id: String, name: String, force: bool) {
        let shared = self.clone();
        thread::spawn(move || {
            if let Err(e) = stop(&id, force) {
                let text = format!("{name} could not be stopped: {e}");
                shared.lock().problems.push(text);
            }
        });
    }

    /// Starts containers again, each one after those it needs.
    pub fn start_again(&self, all: Vec<Container>) {
        let shared = self.clone();
        thread::spawn(move || {
            for c in in_order(all) {
                if let Err(e) = start(&c.id) {
                    let text = format!("{} could not be started: {e}", c.name);
                    shared.lock().problems.push(text);
                    break;
                }
            }
        });
    }

    pub fn problem(&self) -> Option<String> {
        self.lock().problems.pop()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn listed(state: &str, status: &str) -> Option<Container> {
        let text = format!(
            r#"{{"Id":"abc123","Names":["/shop-db-1"],"Image":"docker.io/library/postgres:17",
            "State":"{state}","Status":"{status}",
            "Ports":[{{"IP":"127.0.0.1","PrivatePort":5432,"PublicPort":5442,"Type":"tcp"}},
            {{"PrivatePort":9000,"Type":"tcp"}}],
            "Labels":{{"{PROJECT}":"shop","{SERVICE}":"db","{NEEDS}":"cache:service_started:false,mail:service_healthy:true","{FOLDER}":"/no/such/folder"}}}}"#
        );
        describe(serde_json::from_str(&text).unwrap())
    }

    #[test]
    fn a_compose_container_is_described_in_plain_parts() {
        let c = listed("running", "Up 15 hours (healthy)").unwrap();
        assert_eq!((c.name.as_str(), c.kind), ("db", Kind::Database));
        assert_eq!(c.project.as_deref(), Some("shop"));
        assert_eq!(c.age, 15 * 3600);
        assert_eq!(c.folder, None);
        let ports: Vec<_> = c.ports.iter().map(|p| (p.number, p.open)).collect();
        assert_eq!(ports, [(5442, false)]);
    }

    #[test]
    fn conditions_follow_what_docker_says() {
        let of = |a, b| listed(a, b).map(|c| c.condition);
        assert_eq!(
            of("running", "Up 2 minutes (unhealthy)"),
            Some(Condition::Unhealthy)
        );
        assert_eq!(
            of("restarting", "Restarting (1) 3 seconds ago"),
            Some(Condition::Restarting)
        );
        assert_eq!(of("paused", "Up 2 hours (Paused)"), Some(Condition::Paused));
        assert_eq!(
            of("exited", "Exited (1) About a minute ago"),
            Some(Condition::Failed(1))
        );
        // Old failures and normal stops are not news.
        assert_eq!(of("exited", "Exited (1) 3 weeks ago"), None);
        assert_eq!(of("exited", "Exited (143) 3 seconds ago"), None);
        assert_eq!(of("exited", "Exited (0) 3 seconds ago"), None);
        assert_eq!(of("created", "Created"), None);
    }

    #[test]
    fn a_short_run_between_restarts_is_not_called_running() {
        let mut r = Reader::default();
        let mut see = |state, status| {
            let mut all = vec![listed(state, status).unwrap()];
            r.note_restarts(&mut all);
            all[0].condition
        };
        assert_eq!(see("running", "Up 1 second"), Condition::Running);
        assert_eq!(
            see("restarting", "Restarting (3) 1 second ago"),
            Condition::Restarting
        );
        assert_eq!(see("running", "Up 1 second"), Condition::Restarting);
        assert_eq!(see("running", "Up 31 seconds"), Condition::Running);
        assert_eq!(see("running", "Up 1 second"), Condition::Running);
    }

    #[test]
    fn a_database_tool_is_not_a_database() {
        assert_eq!(kind("pgvector/pgvector:pg17"), Kind::Database);
        assert_eq!(kind("redis:7-alpine"), Kind::Database);
        assert_eq!(kind("phpmyadmin:latest"), Kind::Server);
        assert_eq!(kind("mysql/app"), Kind::Server);
        assert_eq!(kind("mongo-express:1"), Kind::Server);
        assert_eq!(kind("redis/redisinsight"), Kind::Server);
        assert_eq!(kind("clickhouse/clickhouse-server:25"), Kind::Database);
    }

    #[test]
    fn one_odd_container_does_not_hide_the_rest() {
        let list = br#"[{"Id":"a","Names":null,"State":5},{"Id":"b","Names":["/ok"],"State":"running","Status":"Up 1 second"}]"#;
        let names: Vec<_> = read_list(list)
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["ok"]);
    }

    #[test]
    fn answers_are_read_whole_or_refused() {
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nab\r\n\r\n1\r\nc\r\n0\r\n\r\n";
        assert_eq!(body(chunked).unwrap(), b"ab\r\nc");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\n\r\nhi").unwrap(), b"hi");
        assert!(body(&chunked[..55]).is_err());
        assert!(body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nx"
        )
        .is_err());
        let refused = body(b"HTTP/1.1 404 Not Found\r\n\r\n{\"message\":\"No such container\"}");
        assert_eq!(refused.unwrap_err().to_string(), "No such container");
    }

    #[test]
    fn logs_lose_their_headers_and_colours() {
        let mut d = vec![1, 0, 0, 0, 0, 0, 0, 5];
        d.extend(b"one\nt");
        d.extend([2, 0, 0, 0, 0, 0, 0, 4]);
        d.extend(b"bad\n");
        d.extend([1, 0, 0, 0, 0, 0, 0, 3]);
        d.extend(b"wo\n");
        assert_eq!(log_lines(&d), ["one", "bad", "two"]);
        assert_eq!(log_lines(b"\x1b[31mplain\x1b[0m\r\nend"), ["plain", "end"]);
        // A header that promises more than there is.
        assert_eq!(log_lines(&[1, 0, 0, 0, 255, 255, 255, 255, b'x']), ["x"]);
    }

    #[test]
    fn cpu_is_measured_between_two_readings() {
        use std::os::unix::net::UnixListener;
        let path = std::env::temp_dir().join(format!("termi-{}.sock", std::process::id()));
        let _ = fs::remove_file(&path);
        let server = UnixListener::bind(&path).unwrap();
        thread::spawn(move || {
            let mut used = 0u64;
            for s in server.incoming() {
                let mut s = s.unwrap();
                let mut asked = Vec::new();
                while !asked.ends_with(b"\r\n\r\n") {
                    let mut buf = [0; 1000];
                    let n = s.read(&mut buf).unwrap();
                    assert!(n > 0, "the question was cut short");
                    asked.extend_from_slice(&buf[..n]);
                }
                let text = if asked.starts_with(b"GET /containers/json") {
                    r#"[{"Id":"a1","Names":["/x"],"Image":"y","State":"running","Status":"Up 1 second"}]"#.to_string()
                } else {
                    used += 50_000_000;
                    format!(
                        r#"{{"cpu_stats":{{"cpu_usage":{{"total_usage":{used}}}}},
                        "memory_stats":{{"usage":300,"stats":{{"inactive_file":100}}}}}}"#
                    )
                };
                write!(s, "HTTP/1.1 200 OK\r\n\r\n{text}").unwrap();
            }
        });
        let mut r = Reader {
            socket: Some(path.clone()),
            ..Reader::default()
        };
        assert_eq!(r.read(&HashSet::new()).unwrap()[0].cpu, 0.0);
        thread::sleep(Duration::from_millis(100));
        let c = r.read(&HashSet::new()).unwrap().remove(0);
        fs::remove_file(path).unwrap();
        // 50 ms of work in at least 100 ms.
        assert!(c.cpu > 1.0 && c.cpu <= 50.5, "{}", c.cpu);
        assert_eq!(c.memory, 200);
    }

    #[test]
    fn containers_start_after_what_they_need() {
        let make = |name: &str, needs: &[&str]| {
            let mut c = listed("running", "Up 2 hours").unwrap();
            c.id = name.into();
            c.service = Some(name.into());
            c.needs = needs.iter().map(|n| n.to_string()).collect();
            c
        };
        let all = vec![
            make("web", &["api"]),
            make("api", &["db", "gone"]),
            make("db", &[]),
        ];
        let order: Vec<String> = in_order(all).into_iter().map(|c| c.id).collect();
        assert_eq!(order, ["db", "api", "web"]);
        let round = vec![make("a", &["b"]), make("b", &["a"])];
        assert_eq!(in_order(round).len(), 2);
    }
}
