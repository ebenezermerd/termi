//! What an AI tool says about its commands while they run. Its plugin passes on the few words that
//! describe a command, and later that a command in the background has ended. A note never makes a
//! card by itself, because the user may still refuse what the tool wants to run.

use crate::{
    config::state_dir,
    job::{self, Job},
    known::{program, SHELLS},
    procs::Raw,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
};

/// Notes about programs that run for longer than this are given up.
const KEEP_FOR: u64 = 7 * 24 * 60 * 60;
const LONGEST: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    id: u64,
    /// Stands for the command, which is not kept.
    print: u64,
    /// The processes above the hook. The tool is one of them.
    above: Vec<u32>,
    session: u64,
    at: u64,
    pub purpose: String,
    /// Set for a command in the background: its number, its output, and what to show at its end.
    task: Option<String>,
    pub output: Option<PathBuf>,
    pub job: Option<Job>,
}

fn number(x: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// Two lines with the same print are the same command. Some people let `rtk` run what the tool
/// asks for, which puts that word into the line after the tool has told termi.
fn print(line: &str) -> u64 {
    let words: Vec<&str> = line.split_whitespace().filter(|w| *w != "rtk").collect();
    number(words.join(" "))
}

/// The words of the tool, fit for one line of the screen.
pub fn purpose(said: &Value) -> String {
    let text = said["tool_input"]["description"].as_str().unwrap_or("");
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_end_matches('.');
    match line.char_indices().nth(LONGEST) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.into(),
    }
}

fn dir() -> PathBuf {
    state_dir().join("notes")
}

impl Note {
    /// What the tool says about a command that it wants to run.
    pub fn new(said: &Value, above: Vec<u32>, now: u64) -> Option<Note> {
        Some(Note {
            id: number(said["tool_use_id"].as_str()?),
            print: print(said["tool_input"]["command"].as_str()?),
            above,
            session: session(said)?,
            at: now,
            purpose: purpose(said),
            ..Note::default()
        })
    }

    /// The same for one that went to the background, with what to show when it has ended.
    pub fn aside(mut self, said: &Value, job: Option<Job>) -> Note {
        let answer = &said["tool_response"];
        self.task = answer["backgroundTaskId"].as_str().map(String::from);
        self.output = answer["backgroundOutputPath"].as_str().map(PathBuf::from);
        self.job = job;
        self
    }

    /// A command that goes to the background does so at once, so what the tool says before and after
    /// it can arrive in any order. Each has a file of its own.
    fn path(&self) -> PathBuf {
        let end = if self.task.is_some() { "-1" } else { "" };
        dir().join(format!("{}{end}.json", self.id))
    }

    pub fn save(&self) {
        let made = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir());
        let text = serde_json::to_vec(self).unwrap_or_default();
        let _ = made.and_then(|()| job::write(&self.path(), &text));
    }

    pub fn remove(&self) {
        let _ = fs::remove_file(self.path());
    }
}

fn session(said: &Value) -> Option<u64> {
    said["session_id"].as_str().map(number)
}

/// Forgets a command that was refused or has ended.
pub fn forget(said: &Value) {
    if let Some(id) = said["tool_use_id"].as_str() {
        let id = number(id);
        Note {
            id,
            ..Note::default()
        }
        .remove();
    }
}

pub fn all() -> Vec<Note> {
    let files = fs::read_dir(dir()).into_iter().flatten().flatten();
    files
        .filter(|f| f.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|f| serde_json::from_slice(&fs::read(f.path()).ok()?).ok())
        .collect()
}

/// Notes that nobody ended, as when the tool was cut short.
pub fn tidy(now: u64) {
    for n in all() {
        if now.saturating_sub(n.at) > KEEP_FOR {
            n.remove();
        }
    }
}

/// The notes of this session about commands in the background that have ended since. When the tool
/// does not say which ones still run, nothing is known.
fn over(notes: Vec<Note>, said: &Value) -> Vec<Note> {
    let (Some(run), Some(session)) = (said["background_tasks"].as_array(), session(said)) else {
        return Vec::new();
    };
    let runs = |task: &String| run.iter().any(|r| r["id"] == task.as_str());
    let ended = |n: &Note| n.session == session && n.task.as_ref().is_some_and(|t| !runs(t));
    notes.into_iter().filter(ended).collect()
}

/// The notes of commands in the background that the tool no longer lists.
pub fn ended(said: &Value) -> Vec<Note> {
    over(all(), said)
}

/// Forgets what a session said about its commands, once it is over. The tool does not wait for the
/// last hooks before that, so the news of an end can get lost. `raw` shows which commands in the
/// background are gone. The others outlive the session, and keep their notes.
pub fn close(said: &Value, raw: impl Fn() -> Vec<Raw>) -> Vec<Note> {
    let session = session(said);
    let ours = all().into_iter().filter(|n| Some(n.session) == session);
    let (aside, front): (Vec<Note>, Vec<Note>) = ours.partition(|n| n.task.is_some());
    front.iter().for_each(Note::remove);
    if aside.is_empty() {
        return aside;
    }
    gone(aside, &raw())
}

/// The notes whose command no shell runs any more.
fn gone(notes: Vec<Note>, raw: &[Raw]) -> Vec<Note> {
    let run: Vec<u64> = raw.iter().flat_map(prints).collect();
    let over = |n: &Note| !run.contains(&n.print);
    notes.into_iter().filter(over).collect()
}

/// The commands that a shell was started for.
fn prints(p: &Raw) -> Vec<u64> {
    if !SHELLS.contains(&program(&p.command).as_str()) {
        return Vec::new();
    }
    let lines = p.command.iter().flat_map(|a| {
        a.match_indices("eval ")
            .filter_map(|(n, e)| word(&a[n + e.len()..]))
    });
    lines.map(|l| print(&l)).collect()
}

/// One word of a line for the shell, without its quotes.
fn word(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut c = text.chars();
    while let Some(x) = c.next() {
        match x {
            '\'' => loop {
                match c.next()? {
                    '\'' => break,
                    y => out.push(y),
                }
            },
            '"' => loop {
                match c.next()? {
                    '"' => break,
                    '\\' => match c.next()? {
                        y @ ('"' | '\\' | '$' | '`') => out.push(y),
                        y => out.extend(['\\', y]),
                    },
                    y => out.push(y),
                }
            },
            '\\' => out.push(c.next()?),
            x if x.is_whitespace() => break,
            x => out.push(x),
        }
    }
    Some(out)
}

/// The words for a program, if the shell that started it runs a command with a note. `tool` is the
/// process of the AI tool.
pub fn about(notes: &[Note], raw: &HashMap<u32, &Raw>, pid: u32, tool: u32) -> Option<String> {
    let mut at = raw.get(&pid)?;
    for _ in 0..64 {
        if at.pid == tool {
            return None;
        }
        let prints = prints(at);
        if !prints.is_empty() {
            let fits = |n: &&Note| n.above.contains(&tool) && prints.contains(&n.print);
            let found = notes.iter().filter(fits).max_by_key(|n| n.at);
            if let Some(n) = found.filter(|n| !n.purpose.is_empty()) {
                return Some(n.purpose.clone());
            }
        }
        at = raw.get(&at.parent)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn said(id: &str, command: &str, words: &str) -> Value {
        json!({"session_id": "s", "tool_use_id": id,
            "tool_input": {"command": command, "description": words}})
    }

    fn raw(pid: u32, parent: u32, command: &[&str]) -> Raw {
        Raw {
            pid,
            parent,
            command: command.iter().map(|a| a.to_string()).collect(),
            ..Raw::default()
        }
    }

    #[test]
    fn words_go_to_the_program_they_are_about() {
        let all = [
            raw(5, 1, &["claude"]),
            raw(
                6,
                5,
                &["/bin/zsh", "-c", "source x && eval 'npm test' < /dev/null"],
            ),
            raw(7, 6, &["node", "npm"]),
            raw(8, 7, &["node", "worker.js"]),
            raw(
                9,
                5,
                &[
                    "/bin/zsh",
                    "-c",
                    r#"eval 'cd a && rtk echo '"'"'b'"'"'; x' && pwd"#,
                ],
            ),
            raw(10, 9, &["x"]),
            raw(11, 5, &["/bin/zsh", "-c", "eval 'other'"]),
            raw(12, 11, &["other"]),
            raw(20, 1, &["claude"]),
            raw(21, 20, &["/bin/zsh", "-c", "eval 'npm test'"]),
            raw(22, 21, &["node", "npm"]),
        ];
        let by: HashMap<u32, &Raw> = all.iter().map(|r| (r.pid, r)).collect();
        let note = |id, command, words, at| Note::new(&said(id, command, words), vec![5, 1], at);
        let notes: Vec<Note> = [
            note("1", "npm test", "Older words", 1),
            note("2", "npm test", "Run the tests.", 2),
            note("3", "cd a && echo 'b'; x", "Do x", 2),
        ]
        .into_iter()
        .flatten()
        .collect();
        let words = |pid, tool| about(&notes, &by, pid, tool);
        assert_eq!(words(7, 5).as_deref(), Some("Run the tests"));
        assert_eq!(words(8, 5).as_deref(), Some("Run the tests"));
        assert_eq!(words(10, 5).as_deref(), Some("Do x"));
        assert_eq!(words(12, 5), None);
        // Another session of the tool runs the same command, and said nothing about it.
        assert_eq!(words(22, 20), None);
    }

    #[test]
    fn a_command_that_outlives_its_session_is_not_over() {
        let line = "cd 'my app'\nnpm test \"$X\"";
        let note = |id, line| Note::new(&said(id, line, "Test"), vec![5], 1).unwrap();
        let shell = r#"eval 'cd '"'"'my app'"'"'
npm test "$X"' < /dev/null && pwd"#;
        let run = [raw(6, 1, &["/bin/zsh", "-c", shell]), raw(7, 6, &["node"])];
        let left = gone(vec![note("1", line), note("2", "npm run other")], &run);
        assert_eq!(left, [note("2", "npm run other")]);
        assert_eq!(gone(vec![note("1", line)], &[]).len(), 1);
    }

    #[test]
    fn words_fit_on_one_line() {
        let of = |s: &str| purpose(&said("1", "x", s));
        assert_eq!(of("Run\n the \u{1b}[31mtests. "), "Run the [31mtests");
        assert_eq!(of(&"é".repeat(300)).chars().count(), LONGEST + 1);
        assert_eq!(purpose(&json!({})), "");
    }

    #[test]
    fn a_command_is_over_only_when_the_tool_says_so() {
        let one = |id: &str, task: &str| {
            let answer = json!({"tool_response": {"backgroundTaskId": task}});
            let n = Note::new(&said(id, "npm test", "Test"), vec![5], 1).unwrap();
            n.aside(&answer, None)
        };
        let notes = || vec![one("1", "a"), one("2", "b")];
        let left = |said: Value| -> Vec<Option<String>> {
            over(notes(), &said).into_iter().map(|n| n.task).collect()
        };
        let runs = json!([{"id": "a", "type": "shell"}]);
        assert_eq!(
            left(json!({"session_id": "s", "background_tasks": runs})),
            [Some("b".to_string())]
        );
        assert_eq!(
            left(json!({"session_id": "s", "background_tasks": []})).len(),
            2
        );
        assert!(left(json!({"session_id": "s"})).is_empty());
        assert!(left(json!({"session_id": "other", "background_tasks": []})).is_empty());
        let front = Note::new(&said("3", "ls", "List"), vec![5], 1).unwrap();
        assert!(over(
            vec![front],
            &json!({"session_id": "s", "background_tasks": []})
        )
        .is_empty());
    }
}
