//! What an AI tool downloaded or installed. The tool tells termi after a command has ended, in the
//! background, so nothing here can hold a command up, change it or allow it.

use crate::{
    config::home,
    job::{self, Job},
    known::{self, Kind},
    landed::{told, Trail},
    progress::{self, Lines, Output},
};
use serde_json::{json, Map, Value};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const TOOL: &str = "Claude Code";
const EVENTS: [&str; 2] = ["PostToolUse", "PostToolUseFailure"];
/// How termi finds its own entries again.
const MARK: &str = "termi' heard";
const TAIL: usize = 200;

/// One command of a line for the shell.
#[derive(Debug, Default, PartialEq)]
struct Part {
    words: Vec<String>,
    /// Where its output was sent.
    into: Option<String>,
    /// What stands before it, such as `&&`.
    after: String,
}

/// Takes a line apart. Nothing comes back for lines that need a real shell to be understood.
fn parts(line: &str) -> Option<Vec<Part>> {
    let mut all = vec![Part::default()];
    let mut word: Option<String> = None;
    // Set after `>`: whether the next word is a place that the user would look in.
    let mut target: Option<bool> = None;
    let mut c = line.chars().peekable();
    fn end(word: &mut Option<String>, target: &mut Option<bool>, all: &mut [Part]) {
        let (Some(w), Some(last)) = (word.take(), all.last_mut()) else {
            return;
        };
        match target.take() {
            Some(true) => last.into = Some(w),
            Some(false) => {}
            None => last.words.push(w),
        }
    }
    while let Some(x) = c.next() {
        match x {
            '\'' => {
                let w = word.get_or_insert_default();
                loop {
                    match c.next()? {
                        '\'' => break,
                        y => w.push(y),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match c.next()? {
                        '"' => break,
                        '\\' if matches!(c.peek(), Some('"' | '\\' | '$' | '`')) => {
                            w.push(c.next()?)
                        }
                        y => w.push(y),
                    }
                }
            }
            '\\' => match c.next()? {
                '\n' => {}
                y => word.get_or_insert_default().push(y),
            },
            '#' if word.is_none() => while c.next_if(|y| *y != '\n').is_some() {},
            '(' | ')' | '`' => return None,
            '<' if c.peek() == Some(&'<') => return None,
            '<' => {
                end(&mut word, &mut target, &mut all);
                target = Some(false);
            }
            '>' => {
                let errors = word.as_deref() == Some("2");
                if word.as_deref().is_some_and(|w| w == "1" || w == "2") {
                    word = None;
                }
                end(&mut word, &mut target, &mut all);
                c.next_if_eq(&'>');
                if c.next_if_eq(&'&').is_some() {
                    while c.next_if(|y| y.is_ascii_digit() || *y == '-').is_some() {}
                } else {
                    target = Some(!errors);
                }
            }
            '&' if c.peek() == Some(&'>') => {
                end(&mut word, &mut target, &mut all);
            }
            // What goes on in the background is not over when the line is.
            '&' if c.peek() != Some(&'&') => return None,
            '&' | '|' | ';' | '\n' => {
                end(&mut word, &mut target, &mut all);
                let mut after = x.to_string();
                if x == '&' || x == '|' {
                    after.extend(c.next_if_eq(&x));
                    if x == '|' {
                        c.next_if_eq(&'&');
                    }
                }
                if all.last().is_some_and(|p| p.words.is_empty()) {
                    // An empty line, or a separator at the end of one.
                    all.pop();
                }
                all.push(Part {
                    after,
                    ..Part::default()
                });
            }
            ' ' | '\t' | '\r' => end(&mut word, &mut target, &mut all),
            y => word.get_or_insert_default().push(y),
        }
    }
    end(&mut word, &mut target, &mut all);
    all.retain(|p| !p.words.is_empty());
    let control = [
        "for", "while", "until", "if", "case", "function", "{", "[[", "eval", "pushd", "popd",
        "exit", "return",
    ];
    let known = |p: &Part| !control.contains(&p.words[0].as_str());
    all.iter().all(known).then_some(all)
}

/// The command without what only prepares it, such as `sudo` or `A=1`.
fn bare(words: &[String]) -> &[String] {
    let mut w = words;
    while let [first, rest @ ..] = w {
        let name = first.split_once('=').map(|p| p.0);
        let sets = name.is_some_and(|n| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        let helper = matches!(
            first.as_str(),
            "sudo" | "time" | "nohup" | "env" | "command" | "exec" | "rtk" | "timeout" | "gtimeout"
        );
        if !sets && !helper {
            break;
        }
        w = rest;
        if helper {
            while let [flag, rest @ ..] = w {
                let limit = first.ends_with("timeout") && flag.starts_with(char::is_numeric);
                if !flag.starts_with('-') && !limit {
                    break;
                }
                w = rest;
            }
        }
    }
    w
}

/// Whether it leaves something behind that the user may look for later.
pub fn keeps(command: &[String], kind: Kind, into: Option<&str>) -> bool {
    let asks = |a: &String| matches!(a.as_str(), "--help" | "--version" | "--dry-run");
    if !matches!(kind, Kind::Download | Kind::Install) || command.iter().any(asks) {
        return false;
    }
    let real = |p: &str| p != "-" && !p.starts_with("/dev/");
    let args = &command[1..];
    match known::program(command).as_str() {
        // Most uses of curl only look at an answer.
        "curl" => {
            into.is_some_and(real)
                || told(command, kind)
                    .iter()
                    .any(|p| real(&p.to_string_lossy()))
        }
        "wget" => {
            let place = args.iter().enumerate().find_map(|(n, a)| {
                let next = args.get(n + 1).map_or("", String::as_str);
                if let Some(long) = a.strip_prefix("--") {
                    let v = long.strip_prefix("output-document")?;
                    return Some(v.strip_prefix('=').unwrap_or(next));
                }
                let v = a.strip_prefix('-')?.split_once('O')?.1;
                Some(if v.is_empty() { next } else { v })
            });
            into.is_some_and(real)
                || (place.is_none_or(real) && !args.iter().any(|a| a == "--spider"))
        }
        "git" => args.iter().any(|a| a == "clone"),
        _ => true,
    }
}

/// The download or install in a line.
struct Found {
    command: Vec<String>,
    kind: Kind,
    folder: PathBuf,
    into: Option<String>,
    /// Other commands ran in the same line.
    within: bool,
    exit: Option<i32>,
}

/// Finds it, if it surely ran and its folder is known. `after` is the folder that the tool names,
/// and `code` the result of the whole line.
fn find(line: &str, after: &Path, code: i32, reset: bool) -> Option<Found> {
    let all = parts(line)?;
    let is = |p: &Part, names: &[&str]| names.contains(&p.words[0].as_str());
    let (n, command, kind) = all.iter().enumerate().find_map(|(n, p)| {
        let command = bare(&p.words);
        let kind = known::describe(command, Some(after)).1;
        // What `termi run` starts has a record of its own.
        let ours = command.is_empty() || known::program(command) == "termi";
        (!ours && keeps(command, kind, p.into.as_deref())).then_some((n, command, kind))
    })?;

    let moves = |p: &Part| is(p, &["cd"]);
    let folder = if !all.iter().any(moves) {
        after.to_path_buf()
    } else if code == 0 && !reset && !all[n..].iter().any(moves) {
        // After a success, the tool names the folder that the line ended in.
        after.to_path_buf()
    } else {
        // After a failure, it names the one that the line began in.
        let mut at = (code != 0).then(|| after.to_path_buf());
        for p in all[..n].iter().filter(|p| moves(p)) {
            let [_, to] = p.words.as_slice() else {
                return None;
            };
            if to.contains('$') || to == "-" {
                return None;
            }
            at = match to.strip_prefix("~/") {
                Some(rest) => Some(home().join(rest)),
                None if to.starts_with('/') => Some(to.into()),
                None => at.map(|a| a.join(to)),
            };
        }
        at?
    };
    // Without the folder, `cd` failed.
    let folder = folder.canonicalize().ok().filter(|f| f.is_dir())?;

    // These do not fail once the folder is known to be there.
    let prepares = |p: &Part| is(p, &["cd", "export"]);
    let within = all.iter().filter(|p| !prepares(p)).count() > 1;
    let last = n + 1 == all.len();
    let good_is_good =
        all[n + 1..].iter().all(|p| p.after == "&&") && all[1..=n].iter().all(|p| p.after != "||");
    let exit = match code {
        0 => good_is_good.then_some(0),
        c => (last && !within).then_some(c),
    };
    let always = !all.iter().any(|p| is(p, &["set"]))
        && (1..=n).all(|i| match all[i].after.as_str() {
            "&&" => prepares(&all[i - 1]),
            a => a != "||",
        });
    (exit.is_some() || always).then(|| Found {
        command: command.to_vec(),
        kind,
        folder,
        into: all[n].into.clone(),
        within,
        exit,
    })
}

/// The command without what may be a password.
pub fn hidden(command: Vec<String>) -> Vec<String> {
    let mut hide = false;
    let secret = ["-H", "--header", "-u", "--user", "--password", "--token"];
    let one = |a: String| {
        let named = a.split_once('=').filter(|p| secret.contains(&p.0));
        let out = match (named, a.split_once("://")) {
            _ if hide => "…".into(),
            (Some((name, _)), _) => format!("{name}=…"),
            // An address can hold a name and a password before its host.
            (_, Some((how, rest))) => match rest.split_once('@') {
                Some((who, host)) if !who.contains('/') => format!("{how}://…@{host}"),
                _ => a.clone(),
            },
            _ => a.clone(),
        };
        hide = secret.contains(&a.as_str());
        out
    };
    command.into_iter().map(one).collect()
}

/// Whether this record was made here.
pub fn is_from(j: &Job) -> bool {
    j.id.starts_with("0-")
}

/// Turns what the tool says into a record. Only downloads and installs that really ran get one.
fn record(said: &Value, now: u64) -> Option<Job> {
    let input = &said["tool_input"];
    let answer = &said["tool_response"];
    // In the background it has only just begun. termi sees it running like any other program.
    if said["tool_name"] != "Bash"
        || !answer["backgroundTaskId"].is_null()
        || answer["interrupted"] == true
        || said["is_interrupt"] == true
    {
        return None;
    }
    let (output, code) = if said["hook_event_name"] == "PostToolUseFailure" {
        // Without a code it was refused or cut short, and may never have run.
        let text = said["error"].as_str()?;
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        let code: i32 = first.strip_prefix("Exit code ")?.trim().parse().ok()?;
        (rest.to_string(), code)
    } else {
        let text = |k: &str| answer[k].as_str().unwrap_or_default();
        (format!("{}\n{}\n", text("stdout"), text("stderr")), 0)
    };
    let folder = PathBuf::from(said["cwd"].as_str()?);
    let reset = output.contains("Shell cwd was reset to ");
    let found = find(input["command"].as_str()?, &folder, code, reset)?;

    let mut id = DefaultHasher::new();
    // The same command again takes the place of the earlier one, so that they do not pile up.
    (&found.command, &found.folder, TOOL).hash(&mut id);
    let took = said["duration_ms"].as_u64().unwrap_or(0).div_ceil(1000);
    let mut job = Job {
        id: format!("0-{}", id.finish()),
        started: now.saturating_sub(took),
        last_output: now,
        ended: Some(now),
        exit: found.exit,
        by: TOOL.into(),
        within: found.within,
        ..Job::default()
    };
    let mut trail = Trail::new(&found.command, found.kind, &found.folder, job.started);
    if let Some(p) = &found.into {
        trail.read(&format!("saved to '{p}'"));
    }
    let mut lines = Lines::default();
    for o in lines.feed(format!("{output}\n").as_bytes()) {
        let (Output::Line(text) | Output::Redraw(text)) = o;
        if text.trim().is_empty() {
            continue;
        }
        trail.read(&text);
        job.signs.read(&text, true);
        if let Some(p) = progress::read(&text) {
            job.progress = Some(progress::merge(job.progress.take(), p));
        }
        job.lines += 1;
        job.tail.push(text);
    }
    job.tail.drain(..job.tail.len().saturating_sub(TAIL));
    // After a failure, what is there may be from an earlier run.
    if code == 0 {
        job.landed = trail.places();
    }
    (job.command, job.folder) = (hidden(found.command), found.folder);
    Some(job)
}

/// Reads what the tool says. It never complains, because nobody would see it.
pub fn listen() {
    let Ok(said) = serde_json::from_reader::<_, Value>(io::stdin().lock()) else {
        return;
    };
    if let Some(job) = record(&said, job::now()) {
        job::tidy();
        let _ = job.save();
    }
}

fn settings_file() -> PathBuf {
    let folder = env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty());
    let file = folder
        .map_or_else(|| home().join(".claude"), PathBuf::from)
        .join("settings.json");
    // Many people keep this file elsewhere and link to it. The link must survive.
    file.canonicalize().unwrap_or(file)
}

fn ours(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|c| c.contains(MARK))
}

/// Whether Claude Code tells termi, and the termi it tells is still there.
pub fn on() -> bool {
    let Ok(text) = fs::read_to_string(settings_file()) else {
        return false;
    };
    let all: Value = serde_json::from_str(&text).unwrap_or_default();
    EVENTS.iter().all(|e| {
        let groups = all["hooks"][e].as_array().into_iter().flatten();
        let mut hooks = groups.flat_map(|g| g["hooks"].as_array().into_iter().flatten());
        hooks.any(|h| ours(h) && program(h).is_some_and(|p| Path::new(&p).exists()))
    })
}

fn program(hook: &Value) -> Option<String> {
    let c = hook["command"].as_str()?;
    let quoted = c.strip_prefix("[ -x '")?.split_once("' ] &&")?.0;
    Some(quoted.replace(r"'\''", "'"))
}

/// The settings with or without termi in them. All else stays as it is.
fn changed(mut all: Value, termi: Option<&Path>) -> Result<Value, String> {
    let odd = || "its settings have a form that termi does not know".to_string();
    let top = all.as_object_mut().ok_or_else(odd)?;
    let mut left = !top.contains_key("hooks");
    let hooks = top.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or_else(odd)?;
    for e in EVENTS {
        if let Some(groups) = hooks.get_mut(e) {
            let groups = groups.as_array_mut().ok_or_else(odd)?;
            groups.retain_mut(|g| match g["hooks"].as_array_mut() {
                Some(h) if h.iter().any(ours) => {
                    h.retain(|h| !ours(h));
                    !h.is_empty()
                }
                _ => true,
            });
            if groups.is_empty() {
                hooks.shift_remove(e);
                left = true;
            }
        }
        if let Some(termi) = termi {
            let path = termi.to_string_lossy().replace('\'', r"'\''");
            let entry = json!({"matcher": "Bash", "hooks": [{
                "type": "command",
                // When termi is gone, this does nothing.
                "command": format!("[ -x '{path}' ] && '{path}' heard || true"),
                "async": true,
                "timeout": 30,
            }]});
            let groups = hooks.entry(e).or_insert_with(|| json!([]));
            groups.as_array_mut().ok_or_else(odd)?.push(entry);
        }
    }
    if hooks.is_empty() && left {
        top.shift_remove("hooks");
    }
    Ok(all)
}

/// Starts or stops the notes from Claude Code, by changing its settings file.
pub fn follow(yes: bool) -> Result<(), String> {
    let file = settings_file();
    let folder = file.parent().unwrap_or(Path::new("/"));
    if !folder.is_dir() {
        return Err(format!("{TOOL} was not found on this computer."));
    }
    let old = match fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("The settings of {TOOL} have a mistake: {e}"))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let termi = env::current_exe().map_err(|e| e.to_string())?;
    if !termi.ends_with("termi") {
        return Err("The program must be called termi.".into());
    }
    let new = changed(old.clone(), yes.then_some(termi.as_path()))?;
    if new == old {
        return Ok(());
    }
    let next = file.with_extension("json.termi");
    let write = || -> io::Result<()> {
        // These settings can hold secrets, so nobody else may read the copy at any time.
        let mut copy = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&next)?;
        copy.write_all((serde_json::to_string_pretty(&new)? + "\n").as_bytes())?;
        if let Ok(m) = fs::metadata(&file) {
            fs::set_permissions(&next, m.permissions())?;
        }
        fs::rename(&next, &file)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&next);
        format!("{}: {e}", file.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with `app` in it.
    fn place(name: &str) -> PathBuf {
        let at = env::temp_dir().join(format!("termi-heard-{name}-{}", std::process::id()));
        fs::create_dir_all(at.join("app/node_modules")).unwrap();
        at.canonicalize().unwrap()
    }

    #[test]
    fn a_download_is_found_inside_a_longer_line() {
        let w = place("find");
        let is = |line: &str, code: i32, want: Option<(&str, bool, Option<i32>)>| {
            let f = find(line, &w, code, false);
            let got = f.map(|f| (f.command.join(" "), f.within, f.exit));
            let want = want.map(|w| (w.0.to_string(), w.1, w.2));
            assert_eq!(got, want, "{line} with {code}");
        };
        let npm = "npm install";
        is(npm, 0, Some((npm, false, Some(0))));
        is(npm, 7, Some((npm, false, Some(7))));
        is(
            "cd app && CI=1 npm install 2>&1",
            0,
            Some((npm, false, Some(0))),
        );
        is("cd app && npm install", 1, Some((npm, false, Some(1))));
        is("npm install &> log", 0, Some((npm, false, Some(0))));
        is("npm install && npm test", 0, Some((npm, true, Some(0))));
        is("npm install && npm test", 1, Some((npm, true, None)));
        // The result belongs to `tail`, so nobody knows how the install went.
        is("npm install 2>&1 | tail -5", 0, Some((npm, true, None)));
        is("npm install |& tail -5", 0, Some((npm, true, None)));
        is("npm install; echo ok", 0, Some((npm, true, None)));
        is("npm install; cd ..", 0, None);
        is("npm install || true", 0, Some((npm, true, None)));
        is(
            "sudo -E timeout 60 pip install x",
            0,
            Some(("pip install x", false, Some(0))),
        );
        is("# first\nnpm install\n", 0, Some((npm, false, Some(0))));
        // It may never have run.
        is("ls || npm install", 0, None);
        is("npm test && npm install", 1, None);
        is("npm test && npm install", 0, Some((npm, true, Some(0))));
        is("set -e; npm test; npm install", 1, None);
        is("cd missing && npm install", 1, None);
        for line in [
            "npm install &",
            "nohup npm install > log 2>&1 &",
            "npm install & echo started",
            "echo 'npm install'",
            "git commit -m \"npm install; done\"",
            "git pull",
            "npm install --help",
            "grep -r npm install.sh",
            "for i in 1 2; do npm install; done",
            "cat <<E\nnpm install\nE",
            "termi run npm install",
            "echo 'unfinished",
            "",
            "curl -s http://localhost:3000/health",
            "curl -s https://x.test/a | jq .",
            "curl -s -o /dev/null -w '%{http_code}' https://x.test",
            "curl https://x.test > /dev/null",
            "wget -qO- https://x.test",
            "wget -O - https://x.test",
            "wget --spider https://x.test",
        ] {
            is(line, 0, None);
        }
        for line in [
            "curl -LO https://x.test/a.zip",
            "curl -o a https://x.test",
            "wget https://x.test/a",
            "git clone https://x.test/a",
        ] {
            is(line, 0, Some((line, false, Some(0))));
        }
        let f = find(
            "curl -s https://x.test/a > 'my file.bin' 2>/dev/null",
            &w,
            0,
            false,
        );
        assert_eq!(f.unwrap().into.as_deref(), Some("my file.bin"));
        fs::remove_dir_all(w).unwrap();
    }

    #[test]
    fn the_folder_is_where_it_ran() {
        let w = place("folder");
        let app = w.join("app");
        let at = |line: &str, named: &Path, code, reset| {
            find(line, named, code, reset).map(|f| f.folder)
        };
        // The tool names the folder after a success, and the one before a failure.
        assert_eq!(
            at("cd app && npm install", &app, 0, false),
            Some(app.clone())
        );
        assert_eq!(at("cd .. && npm install", &w, 0, false), Some(w.clone()));
        assert_eq!(at("cd app && npm install", &w, 1, false), Some(app.clone()));
        // It went back by itself, so where the line began is not known.
        assert_eq!(at("cd app && npm install", &w, 0, true), None);
        let whole = format!("cd {} && npm install", app.display());
        assert_eq!(at(&whole, &w, 0, true), Some(app.clone()));
        assert_eq!(at("cd app && npm install && cd ..", &w, 0, false), None);
        assert_eq!(at("cd $X && npm install", &w, 1, false), None);
        fs::remove_dir_all(w).unwrap();
    }

    fn said(command: &str, more: Value) -> Value {
        let mut all = json!({"tool_name": "Bash", "hook_event_name": "PostToolUse", "cwd": env::temp_dir(),
            "tool_input": {"command": command}, "duration_ms": 4200});
        let top = all.as_object_mut().unwrap();
        top.extend(more.as_object().unwrap().clone());
        all
    }

    #[test]
    fn only_what_really_ran_gets_a_record() {
        let good = json!({"tool_response": {"stdout": "added 90 packages", "stderr": ""}});
        let j = record(&said("npm install", good.clone()), 1000).unwrap();
        assert_eq!((j.exit, j.started, j.ended), (Some(0), 995, Some(1000)));
        assert_eq!((j.tail.len(), j.by.as_str()), (1, "Claude Code"));
        let again = record(&said("npm install -g", good.clone()), 2000).unwrap();
        assert_ne!(j.id, again.id);
        let again = record(&said("npm install", good.clone()), 2000).unwrap();
        assert_eq!(j.id, again.id);
        assert!(j.id.chars().all(|c| c.is_ascii_digit() || c == '-'));

        // A place counts only when the command worked.
        let folder = place("record").join("app");
        let here = json!({"cwd": folder, "tool_response": {"stdout": ""}});
        let now = job::now();
        assert_eq!(
            record(&said("npm install", here), now)
                .unwrap()
                .landed
                .len(),
            1
        );
        let here = json!({"cwd": folder, "hook_event_name": "PostToolUseFailure", "error": "Exit code 1\n"});
        assert!(record(&said("npm install", here), now)
            .unwrap()
            .landed
            .is_empty());
        fs::remove_dir_all(folder.parent().unwrap()).unwrap();

        let bad = |text: &str| json!({"hook_event_name": "PostToolUseFailure", "error": text});
        let j = record(&said("npm install", bad("Exit code 7\nno network")), 1000).unwrap();
        assert_eq!((j.exit, j.tail), (Some(7), vec!["no network".to_string()]));
        let j = record(&said("npm install && npm test", bad("Exit code 1\n")), 1000);
        assert_eq!(j.unwrap().exit, None);
        assert!(record(&said("npm install", bad("Permission denied")), 1000).is_none());
        let back = json!({"tool_response": {"stdout": "", "backgroundTaskId": "x"}});
        assert!(record(&said("npm install", back), 1000).is_none());
        assert!(record(&said("cargo test", good.clone()), 1000).is_none());
        let j = record(&said("curl -H 'Key: 1' -o a https://x.test", good), 1000).unwrap();
        assert_eq!(j.command[2], "…");
    }

    #[test]
    fn other_settings_stay_as_they_are() {
        let text = r#"{"z":1,"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"x"}]}],"PostToolUse":[{"matcher":"Edit","hooks":[{"type":"command","command":"y"}]}]},"a":[2]}"#;
        let old: Value = serde_json::from_str(text).unwrap();
        let path = Path::new("/it's/termi");
        let with = changed(old.clone(), Some(path)).unwrap();
        let hook = &with["hooks"]["PostToolUse"][1]["hooks"][0];
        assert_eq!(hook["async"], true);
        assert_eq!(program(hook).as_deref(), Some("/it's/termi"));
        assert_eq!(changed(with.clone(), Some(path)).unwrap(), with);
        assert_eq!(changed(with, None).unwrap().to_string(), text);
        let empty = changed(json!({}), Some(path)).unwrap();
        assert_eq!(empty["hooks"].as_object().unwrap().len(), 2);
        assert_eq!(changed(empty, None).unwrap(), json!({}));
        assert!(changed(json!([]), Some(path)).is_err());
        assert!(changed(json!({"hooks": 3}), Some(path)).is_err());
    }

    #[test]
    fn passwords_are_left_out() {
        let of = |s: &str| hidden(s.split(' ').map(String::from).collect()).join(" ");
        assert_eq!(of("curl -H A:b -O x"), "curl -H … -O x");
        assert_eq!(of("curl --user=me:key -O x"), "curl --user=… -O x");
        assert_eq!(
            of("git clone https://key@x.org/a"),
            "git clone https://…@x.org/a"
        );
        assert_eq!(
            of("curl -O https://x.org/@me/a"),
            "curl -O https://x.org/@me/a"
        );
    }
}
