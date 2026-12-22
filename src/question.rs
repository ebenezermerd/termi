//! Questions that a command asks, and how an answer typed in termi reaches it.

use crate::{job, progress};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        mpsc::{channel, Sender},
        LazyLock,
    },
    thread,
    time::Duration,
};

/// The longest path that every system accepts for a socket.
const LONGEST_PATH: usize = 100;
const LARGEST_ANSWER: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub text: String,
    pub choices: Vec<Choice>,
    /// The choice that the command points at, when arrow keys move it.
    pub at: Option<usize>,
    /// Choices next to each other, moved with left and right.
    pub sideways: bool,
    /// Whether it takes words of the user's own.
    pub typing: bool,
    /// A password or a code. termi never takes those.
    pub secret: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub name: String,
    /// What to type for it. Empty when arrow keys choose it.
    pub keys: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// The question the user saw, by its number. A late answer must not reach the next one.
    pub asked: u64,
    pub reply: Reply,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reply {
    Choice(String),
    Text(String),
}

fn regex(s: &str) -> Regex {
    Regex::new(s).expect("a fixed pattern")
}

static YES_NO: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)[\[(<]\s*(y(?:es)?)\s*[/|,]\s*(n(?:o)?)\b"));
static NUMBERED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*[\[(]?(\d)\s*[\]).:]\)?\s+(\S.*?)\s*$"));
static PICKS_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(number|choose|choice|select|selection|option|which|pick|enter|\d\s*-\s*\d)\b")
});
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)pass\s?(word|phrase|code)|secret|\btoken\b|\bpin\b|\botp\b|\bcvv\b|(api|access|private) key|credential|\bcodes?\b|\b(mfa|2fa|recovery|hidden)\b|seed phrase",
    )
});
static KEY_HINT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\s*[›(\[-]*\s*-?\s*(use|press) (the )?(arrow|up|space|enter).*$"));
static MANY: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\bspace\b.*\b(select|toggle)"));

const POINTERS: [char; 6] = ['❯', '›', '▸', '▶', '»', '→'];
const BOXES: [char; 9] = ['◯', '◉', '◻', '◼', '☐', '☑', '⬡', '⬢', '☒'];

/// Removes the frame that some tools draw beside their questions.
fn unframed(row: &str) -> &str {
    row.trim_start_matches(['│', '┃', '|', ' ']).trim_end()
}

enum Row {
    Here(String),
    Other(String),
    /// Several can be ticked, which one answer cannot say.
    Many,
    Skip,
    End,
}

fn option(row: &str) -> Row {
    let s = unframed(row);
    let Some(first) = s.chars().next() else {
        return Row::End;
    };
    let rest = s[first.len_utf8()..].trim_start();
    let here = POINTERS.contains(&first) || first == '●' || (first == '>' && s.starts_with("> "));
    let body = if here || first == '○' { rest } else { s };
    let ticks = ["[ ]", "[x]", "[X]", "[*]"];
    if body.starts_with(BOXES) || ticks.iter().any(|t| body.starts_with(t)) {
        return Row::Many;
    }
    if ['└', '╰', '('].contains(&first) {
        return Row::End;
    }
    let body = body.trim_start_matches(['●', '○']).trim();
    match (body.chars().any(char::is_alphanumeric), here) {
        (false, _) => Row::Skip,
        (true, true) => Row::Here(body.into()),
        (true, false) => Row::Other(body.into()),
    }
}

/// How far into the row the words begin.
fn column(row: &str, words: &str) -> usize {
    row.find(words).map_or(0, |at| row[..at].chars().count())
}

/// Reads a menu that arrow keys move, and says how many rows it takes.
/// Nothing is returned unless one choice is clearly pointed at.
fn menu(rows: &[String]) -> Option<(Question, usize)> {
    let mut q = Question::default();
    let choice = |name: &str| Choice {
        name: name.into(),
        keys: String::new(),
    };
    // Choices stand under each other. Anything else is no longer the menu.
    let mut place = None;
    let mut used = 0;
    for (y, row) in rows.iter().enumerate() {
        // Choices side by side, as in "● Yes / ○ No".
        let parts: Vec<&str> = unframed(row).split(" / ").map(str::trim).collect();
        let round = |p: &&str| p.starts_with(['●', '○']);
        if q.choices.is_empty() && parts.len() > 1 && parts.iter().all(round) {
            q.at = parts.iter().position(|p| p.starts_with('●'));
            q.choices = parts
                .iter()
                .map(|p| choice(p.trim_start_matches(['●', '○', ' '])))
                .collect();
            q.sideways = true;
            used = y + 1;
            break;
        }
        let (name, here) = match option(row) {
            Row::Many => return Some((Question::default(), rows.len())),
            Row::Skip => continue,
            Row::End if q.choices.is_empty() => continue,
            Row::End => break,
            Row::Here(name) => (name, true),
            Row::Other(name) => (name, false),
        };
        let at = column(row, &name);
        if *place.get_or_insert(at) != at {
            break;
        }
        if here && q.at.is_some() {
            return None;
        }
        if here {
            q.at = Some(q.choices.len());
        }
        q.choices.push(choice(&name));
        used = y + 1;
    }
    (q.at.is_some() && q.choices.len() > 1).then_some((q, used))
}

/// Whether a command went on after its menu, which then only looks like a question.
fn moved_on(after: &[String]) -> bool {
    after
        .iter()
        // A framed row still belongs to the question.
        .filter(|r| !r.trim_start().starts_with(['│', '┃']))
        .map(|r| unframed(r))
        .any(|r| r.chars().any(char::is_alphanumeric) && !r.starts_with(['(', '└', '╰', '↑']))
}

fn numbered(rows: &[String]) -> Vec<Choice> {
    let mut found: Vec<Choice> = Vec::new();
    let mut gap = 0;
    for row in rows {
        match NUMBERED.captures(row) {
            Some(c) => {
                if &c[1] == "1" {
                    found.clear();
                }
                if c[1] == (found.len() + 1).to_string() {
                    found.push(Choice {
                        name: c[2].into(),
                        keys: c[1].into(),
                    });
                }
                gap = 0;
            }
            None if row.trim().is_empty() => {}
            None => gap += 1,
        }
        if gap > 1 {
            found.clear();
        }
    }
    found
}

/// The part of a question that stays when a hint or a default is replaced by typing.
pub fn stem(text: &str) -> &str {
    let stem = text.split(['(', '[', ':', '?']).next().unwrap_or("").trim();
    if stem.is_empty() {
        text
    } else {
        stem
    }
}

/// Finds what is being asked on a terminal's screen. `hidden` means that typing is not shown.
pub fn read(rows: &[String], cursor: usize, hidden: bool) -> Option<Question> {
    let line = rows.get(cursor)?.trim();
    let end = rows.iter().rposition(|r| !r.trim().is_empty())? + 1;
    let from = end.saturating_sub(30);
    let marked = |r: &String| unframed(r).starts_with(['?', '◆']);
    let mut q = None;
    if let Some(at) = rows[from..end].iter().rposition(marked) {
        let at = from + at;
        let title = unframed(&rows[at]);
        let found = menu(&rows[at + 1..end]);
        let below = at + 1 + found.as_ref().map_or(0, |f| f.1);
        // Some tools put the cursor back at the top and explain a choice underneath.
        let old = cursor >= below && at != cursor && moved_on(&rows[below..=cursor]);
        let found = found.map(|f| f.0);
        if !old && (found.is_some() || title.starts_with('◆') || at == cursor) {
            let mut f = found.unwrap_or(Question {
                typing: true,
                ..Question::default()
            });
            if MANY.is_match(title) {
                (f.choices, f.at) = (Vec::new(), None);
            }
            let title = title.trim_start_matches(['?', '◆', ' ']);
            f.text = KEY_HINT.replace(title, "").trim().into();
            q = Some(f);
        }
    }
    let mut q = match q {
        Some(q) => q,
        None if !line.is_empty() && (progress::asks(line) || hidden) => Question {
            text: line.into(),
            choices: if PICKS_NUMBER.is_match(line) {
                numbered(&rows[cursor.saturating_sub(15)..cursor])
            } else {
                Vec::new()
            },
            typing: true,
            ..Question::default()
        },
        None => return None,
    };
    if q.choices.is_empty() && q.typing {
        if let Some(c) = YES_NO.captures(&q.text) {
            q.choices = [("Yes", &c[1]), ("No", &c[2])]
                .map(|(name, keys)| Choice {
                    name: name.into(),
                    keys: keys.to_lowercase(),
                })
                .into();
        }
    }
    q.secret = hidden || SECRET.is_match(&q.text);
    if q.secret {
        q.choices.clear();
        q.typing = false;
    }
    Some(q)
}

fn address(id: &str) -> PathBuf {
    job::dir().join(format!("{id}.sock"))
}

/// Lets termi hand over answers. Dropping this stops it.
pub struct Listener(PathBuf);

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub type Asked = (Answer, Sender<Result<(), String>>);

/// Listens for answers in the jobs folder, which only its owner can open.
pub fn listen(id: &str, hand_over: impl Fn(Asked) + Send + 'static) -> Option<Listener> {
    let path = address(id);
    if path.as_os_str().len() > LONGEST_PATH {
        return None;
    }
    let door = UnixListener::bind(&path).ok()?;
    let own = Listener(path.clone());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).ok()?;
    thread::spawn(move || {
        for s in door.incoming().flatten() {
            let _ = serve(s, &hand_over);
        }
    });
    Some(own)
}

fn serve(mut s: UnixStream, hand_over: &impl Fn(Asked)) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut data = Vec::new();
    (&s).take(LARGEST_ANSWER).read_to_end(&mut data)?;
    let answer: Answer = serde_json::from_slice(&data)?;
    let (tx, rx) = channel();
    hand_over((answer, tx));
    let result = rx
        .recv_timeout(Duration::from_secs(4))
        .unwrap_or_else(|_| Err("The program did not take the answer.".into()));
    s.write_all(&serde_json::to_vec(&result.err())?)
}

/// Gives an answer to the job with this id. It waits until the answer was typed.
pub fn send(id: &str, answer: &Answer) -> Result<(), String> {
    let talk = || -> io::Result<Option<String>> {
        let mut s = UnixStream::connect(address(id))?;
        s.set_read_timeout(Some(Duration::from_secs(6)))?;
        s.write_all(&serde_json::to_vec(answer)?)?;
        s.shutdown(std::net::Shutdown::Write)?;
        let mut data = Vec::new();
        s.read_to_end(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    };
    match talk() {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(why),
        Err(_) => Err("The answer could not be delivered. Use its own window.".into()),
    }
}

/// Removes doors left behind by a `termi run` that was cut short.
pub fn tidy() {
    for f in fs::read_dir(job::dir()).into_iter().flatten().flatten() {
        let p = f.path();
        if p.extension().is_some_and(|x| x == "sock") {
            let closed = UnixStream::connect(&p)
                .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused);
            if closed {
                let _ = fs::remove_file(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(screen: &str) -> Option<Question> {
        let rows: Vec<String> = screen.lines().map(String::from).collect();
        let cursor = rows.len() - 1;
        read(&rows, cursor, false)
    }

    fn names(q: &Question) -> Vec<&str> {
        q.choices.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn yes_or_no_keeps_the_words_the_command_wants() {
        let q = on("copying\nOverwrite existing files? [y/N]").unwrap();
        assert_eq!(q.text, "Overwrite existing files? [y/N]");
        assert_eq!(names(&q), ["Yes", "No"]);
        assert_eq!(q.choices[0].keys, "y");
        let q = on("Continue connecting (yes/no/[fingerprint])?").unwrap();
        assert_eq!(q.choices[1].keys, "no");
    }

    #[test]
    fn arrow_menus_are_read_from_the_screen() {
        let q = on("? Which template? (Use arrow keys)\n  Plain\n❯ React\n  Svelte\n").unwrap();
        assert_eq!(q.text, "Which template?");
        assert_eq!(
            (names(&q), q.at),
            (vec!["Plain", "React", "Svelte"], Some(1))
        );
        assert!(!q.typing);
        let q = on("│\n◆  Which one?\n│  ● Plain (small)\n│  ○ React\n└\n").unwrap();
        assert_eq!((names(&q), q.at), (vec!["Plain (small)", "React"], Some(0)));
        let q = on("◆  Install now?\n│  ● Yes / ○ No\n└\n").unwrap();
        assert!(q.sideways && names(&q) == ["Yes", "No"]);
        // Help under the menu, with the cursor back on the question.
        let rows: Vec<String> = "? Which?\n❯ One\n  Two\n\nOne is small"
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(names(&read(&rows, 0, false).unwrap()), ["One", "Two"]);
    }

    #[test]
    fn framed_text_prompts_ask_too() {
        let q = on("│\n◆  Project name?\n│  my-app\n└\n").unwrap();
        assert_eq!((q.text.as_str(), q.typing), ("Project name?", true));
    }

    #[test]
    fn a_list_with_boxes_to_tick_offers_no_answers() {
        for s in [
            "? Pick some (Press <space> to select)\n❯ ◯ One\n  ◯ Two\n",
            "◆  Pick some\n│  ◻ One\n│  ◻ Two\n└\n",
        ] {
            let q = on(s).unwrap();
            assert!(q.choices.is_empty() && !q.typing, "{s}");
        }
    }

    #[test]
    fn numbered_lists_become_choices() {
        let q = on("Pick a database\n  1) Postgres\n  2) SQLite\n\nEnter a number:").unwrap();
        assert_eq!(names(&q), ["Postgres", "SQLite"]);
        assert_eq!(q.choices[1].keys, "2");
        // Steps that were listed earlier are not choices.
        let q = on("1. Fetch\n2. Build\nContinue? [y/N]").unwrap();
        assert_eq!(names(&q), ["Yes", "No"]);
    }

    #[test]
    fn passwords_are_never_taken() {
        for s in [
            "Password:",
            "Enter passphrase for key 'id':",
            "One-time code:",
            "Enter MFA code:",
            "Enter the 6 digit code:",
        ] {
            let q = on(s).unwrap();
            assert!(q.secret && !q.typing && q.choices.is_empty(), "{s}");
        }
        let rows = vec!["Unlock:".to_string()];
        assert!(read(&rows, 0, true).unwrap().secret);
    }

    #[test]
    fn an_answered_or_ordinary_screen_asks_nothing() {
        assert_eq!(on("? Which template? React\nCopying files\n"), None);
        assert_eq!(on("◇  Which one?\n│  React\nInstalling"), None);
        assert_eq!(on("Listening on port 3000"), None);
        let old = "? Which one?\n  Plain\n❯ React\nchose React\n";
        assert_eq!(on(old), None);
        let q = on(&format!("{old}Project name:")).unwrap();
        assert_eq!((q.text.as_str(), q.choices.len()), ("Project name:", 0));
        assert_eq!(read(&[], 0, false), None);
    }
}
