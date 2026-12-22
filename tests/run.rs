//! Runs the real program the way scripts and AI tools do.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};
use termi::{forms::Progress, job::Job};

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("termi-test-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Place(dir)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_termi"));
        c.arg("run").args(args).env("XDG_STATE_HOME", &self.0);
        c.stdin(Stdio::null());
        c
    }

    fn run(&self, script: &str) -> Output {
        self.command(&["sh", "-c", script]).output().unwrap()
    }

    fn job(&self) -> Job {
        self.find().unwrap()
    }

    fn find(&self) -> Option<Job> {
        let mut files = fs::read_dir(self.0.join("termi/jobs")).ok()?.flatten();
        let file = files.find(|f| f.path().extension().is_some_and(|e| e == "json"))?;
        serde_json::from_slice(&fs::read(file.path()).ok()?).ok()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn output_and_exit_code_pass_through_unchanged() {
    let place = Place::new("pass");
    let out = place.run("printf 'one\\ntwo'; printf 'bad\\n' >&2; exit 7");
    assert_eq!(out.stdout, b"one\ntwo");
    assert_eq!(out.stderr, b"bad\n");
    assert_eq!(out.status.code(), Some(7));
    let job = place.job();
    assert_eq!(job.exit, Some(7));
    assert!(job.failed());
    assert_eq!(job.tail.len(), 3);
}

#[test]
fn progress_is_recorded() {
    let place = Place::new("progress");
    place.run("printf '10/40 files\\r'; printf '40/40 files\\n'");
    assert_eq!(
        place.job().progress,
        Some(Progress::Count {
            done: 40.0,
            total: 40.0,
            unit: "files".into()
        })
    );
}

#[test]
fn large_output_arrives_whole() {
    let place = Place::new("large");
    let out = place.run("head -c 3000000 /dev/zero | tr '\\0' x");
    assert_eq!(out.stdout.len(), 3_000_000);
}

#[test]
fn a_slow_reader_still_gets_everything() {
    let place = Place::new("slow");
    let sizes = [40_000, 100_000, 140_000];
    let readers: Vec<_> = sizes
        .iter()
        .map(|n| {
            let mut c = place.command(&["head", "-c", &n.to_string(), "/dev/zero"]);
            c.stdout(Stdio::piped()).spawn().unwrap()
        })
        .collect();
    std::thread::sleep(std::time::Duration::from_secs(1));
    for (child, n) in readers.into_iter().zip(sizes) {
        assert_eq!(child.wait_with_output().unwrap().stdout.len(), n);
    }
}

#[test]
fn old_records_are_removed_even_when_a_job_was_cut_short() {
    let place = Place::new("tidy");
    let dir = place.0.join("termi/jobs");
    fs::create_dir_all(&dir).unwrap();
    let old = Job {
        id: "1-1".into(),
        watcher: 0,
        last_output: 1,
        ..Job::default()
    };
    fs::write(dir.join("1-1.json"), serde_json::to_vec(&old).unwrap()).unwrap();
    place.run("true");
    assert!(!dir.join("1-1.json").exists());
}

#[test]
fn input_reaches_the_command() {
    let place = Place::new("input");
    let mut c = place.command(&["cat"]);
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"hello").unwrap();
    assert_eq!(child.wait_with_output().unwrap().stdout, b"hello");
}

#[test]
fn a_command_that_leaves_a_helper_behind_does_not_hang() {
    let place = Place::new("helper");
    let start = std::time::Instant::now();
    let out = place.run("sleep 20 & echo done");
    assert_eq!(out.stdout, b"done\n");
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn stopping_termi_run_stops_the_command() {
    let place = Place::new("stop");
    let mut child = place.command(&["sleep", "20"]).spawn().unwrap();
    let saved = place.0.join("termi/jobs");
    let is_saved = || {
        let mut files = fs::read_dir(&saved).into_iter().flatten().flatten();
        files.any(|f| f.path().extension().is_some_and(|x| x == "json"))
    };
    for _ in 0..200 {
        if is_saved() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    assert_eq!(child.wait().unwrap().code(), Some(143));
    assert_eq!(place.job().exit, Some(143));
}

#[test]
fn a_missing_command_is_explained() {
    let place = Place::new("missing");
    let out = place.command(&["no-such-program-here"]).output().unwrap();
    assert_eq!(out.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot start no-such-program-here"));
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_a_record() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new("private");
    place.run("echo secret");
    let dir = place.0.join("termi/jobs");
    let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    assert_eq!(
        fs::metadata(file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn a_script_that_says_nothing_still_shows_where_its_file_is() {
    let place = Place::new("landed");
    let out = place.0.join("out");
    fs::create_dir_all(&out).unwrap();
    let out = out.canonicalize().unwrap();
    let script = "cd \"$1\"; exec 3>m.part; head -c 900000 /dev/zero >&3; sleep 1; exec 3>&-; mv m.part m.gguf";
    let mut c = place.command(&["sh", "-c", script, "sh", out.to_str().unwrap()]);
    assert!(c.status().unwrap().success());
    let landed = place.job().landed;
    assert_eq!(landed.len(), 1, "{landed:?}");
    assert_eq!(landed[0].path, out.join("m.gguf"));
    assert_eq!(landed[0].size, Some(900_000));
}

#[test]
fn a_program_that_fills_the_window_is_shown_and_then_forgotten() {
    let place = Place::new("screen");
    let pty = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize {
            rows: 10,
            cols: 40,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut c = portable_pty::CommandBuilder::new(env!("CARGO_BIN_EXE_termi"));
    for (k, v) in place.command(&[]).get_envs() {
        c.env(k, v.unwrap_or_default());
    }
    let script = "printf '\\033[?1049h\\033[2;3Hhello there\\r\\n144 passed; 4 failed\\r\\n'; \
                  read x; printf '\\033[?1049l'";
    c.args(["run", "sh", "-c", script]);
    let mut child = pty.slave.spawn_command(c).unwrap();
    let mut out = pty.master.try_clone_reader().unwrap();
    std::thread::spawn(move || std::io::copy(&mut out, &mut std::io::sink()));
    let start = std::time::Instant::now();
    let shown = loop {
        // The record may not be there yet, or be half a second behind.
        let screen = place.find().map(|j| j.signs.screen).unwrap_or_default();
        if screen.len() > 1 || start.elapsed().as_secs() > 20 {
            break screen;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(shown.get(1).map(String::as_str), Some("  hello there"));
    pty.master.take_writer().unwrap().write_all(b"\r").unwrap();
    child.wait().unwrap();
    let signs = place.job().signs;
    assert!(signs.screen.is_empty());
    // What an open document says is not about the job.
    assert_eq!(signs.report, None);
}

#[test]
fn results_of_a_second_run_replace_the_first() {
    let place = Place::new("rerun");
    place.run("echo '5 passed; 1 failed'; echo '4 passed; 0 failed'");
    let report = |p: &Place| p.job().signs.report.map(|r| (r.total, r.bad));
    assert_eq!(report(&place), Some((10, 1)));
    let place = Place::new("rerun-clear");
    place.run(
        "echo '5 passed; 1 failed'; sleep 0.3; printf '\\033[2J\\033[H'; echo '6 passed; 0 failed'",
    );
    assert_eq!(report(&place), Some((6, 0)));
}
