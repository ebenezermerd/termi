//! Runs real commands in a terminal and answers their questions the way the screen does.

use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use std::{
    fs,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use termi::{
    job::{self, Job},
    question::{send, Answer, Reply},
};

struct Run {
    child: Box<dyn Child + Send + Sync>,
    seen: Arc<Mutex<Vec<u8>>>,
    _keep: Box<dyn portable_pty::MasterPty + Send>,
}

/// All tests here share one jobs folder, because the library finds it through the environment.
fn place() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("termi-a-{}", std::process::id()));
    std::env::set_var("XDG_STATE_HOME", &dir);
    dir
}

fn start(script: &str) -> Run {
    let pty = native_pty_system().openpty(PtySize::default()).unwrap();
    let mut c = CommandBuilder::new(env!("CARGO_BIN_EXE_termi"));
    c.args(["run", "bash", "-c", script]);
    c.env("XDG_STATE_HOME", place());
    let child = pty.slave.spawn_command(c).unwrap();
    let mut out = pty.master.try_clone_reader().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let all = seen.clone();
    thread::spawn(move || {
        let mut buf = [0; 1000];
        while let Ok(n @ 1..) = out.read(&mut buf) {
            all.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    Run {
        child,
        seen,
        _keep: pty.master,
    }
}

impl Run {
    fn job(&self) -> Option<Job> {
        let me = self.child.process_id()?;
        job::read_all().into_iter().find(|j| j.watcher == me)
    }

    fn wait(&self, what: &str, ready: impl Fn(&Job) -> bool) -> Job {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(15) {
            if let Some(j) = self.job().filter(&ready) {
                return j;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("{what} did not happen. {:?}", self.job());
    }

    fn asks(&self) -> Job {
        self.wait("a question", |j| j.question.is_some())
    }

    fn end(mut self) -> String {
        self.wait("the end", |j| j.ended.is_some());
        self.child.wait().unwrap();
        thread::sleep(Duration::from_millis(100));
        let s = String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned();
        s
    }
}

fn give(j: &Job, reply: Reply) -> Result<(), String> {
    let asked = j.asked;
    send(&j.id, &Answer { asked, reply })
}

const MENU: &str = r#"
names=(Plain React Svelte); at=0
show() { printf '? Which template?\n'; for i in 0 1 2; do
  if [ $i = $at ]; then printf '❯ %s\n' ${names[$i]}; else printf '  %s\n' ${names[$i]}; fi; done; }
stty -icanon -echo; show
while IFS= read -rsn1 k; do case "$k" in
  $'\x1b') read -rsn2 r; [ "$r" = '[B' ] && at=$((at+1)); [ "$r" = '[A' ] && at=$((at-1))
    printf '\x1b[4A\x1b[J'; show;;
  '') break;; esac; done
stty sane; echo "chose ${names[$at]}""#;

#[test]
fn questions_are_answered_from_outside_the_window() {
    let yes =
        start("read -p 'Overwrite it? [y/N] ' a; read -p 'Which name: ' b; echo \"got $a $b\"");
    let menu = start(MENU);
    let raw = start("stty -icanon -echo; printf 'Go on? (y/n) '; read -n1 a; printf '\\nDelete old data? [Y/n] '; if read -t 2 -n1 b; then echo leaked; else echo clean; fi; stty sane");
    let twice = start(
        "for i in 1 2 3; do read -p 'Enter a number: ' n; s=\"$s$n,\"; done; echo \"got $s\"",
    );
    let secret = start("read -s -p 'Password: ' a; echo; echo \"length ${#a}\"");
    let key = start(
        "read -rsn1 -p 'Go on? (y/n) ' a; echo; if read -t 2 -rsn1 b; then echo leaked; else echo \"got $a, clean\"; fi",
    );

    let j = yes.asks();
    assert_eq!(j.choices, ["Yes", "No"]);
    assert!(j.answerable());
    // An answer to an older question goes nowhere.
    let old = Answer {
        asked: j.asked + 1,
        reply: Reply::Choice("Yes".into()),
    };
    assert!(send(&j.id, &old).is_err());
    give(&j, Reply::Choice("Yes".into())).unwrap();
    let j = yes.wait("the next question", |j| {
        j.question.as_deref() == Some("Which name:")
    });
    assert!(j.typing && j.choices.is_empty());
    // Control characters are left out, so an answer is always one line.
    give(&j, Reply::Text("har\u{3}bor\n".into())).unwrap();
    assert!(yes.end().contains("got y harbor"));

    let j = menu.asks();
    assert_eq!(j.choices, ["Plain", "React", "Svelte"]);
    give(&j, Reply::Choice("Svelte".into())).unwrap();
    assert!(menu.end().contains("chose Svelte"));

    // One key is enough here, so Return must not reach what comes next.
    let j = key.asks();
    give(&j, Reply::Choice("Yes".into())).unwrap();
    let said = key.end();
    assert!(said.contains("got y, clean"), "{said}");

    let j = raw.asks();
    give(&j, Reply::Choice("Yes".into())).unwrap();
    let said = raw.end();
    assert!(said.contains("clean"), "{said}");

    // The same words can be asked again. Each time is a question of its own.
    let first = twice.asks();
    give(&first, Reply::Text("4".into())).unwrap();
    let second = twice.wait("the second time", |j| {
        j.question.is_some() && j.asked > first.asked
    });
    assert!(give(&first, Reply::Text("5".into())).is_err());
    give(&second, Reply::Text("6".into())).unwrap();
    let third = twice.wait("the third time", |j| {
        j.question.is_some() && j.asked > second.asked
    });
    give(&third, Reply::Text(String::new())).unwrap();
    assert!(twice.end().contains("got 4,6,,"));

    let j = secret.asks();
    assert!(j.secret && !j.answerable());
    assert!(give(&j, Reply::Text("hunter2".into())).is_err());
    let mut secret = secret;
    secret.child.kill().unwrap();
    secret.child.wait().unwrap();
    let _ = fs::remove_dir_all(place());
}
