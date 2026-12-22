//! Reads what else a command says about itself: its parts, a number it is moving, its result.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::LazyLock};

const MOST_PARTS: usize = 300;
const MOST_VALUES: usize = 240;
const MOST_WAKES: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signs {
    /// Pieces that move at the same time, and how far each one is from 0 to 1.
    pub parts: Vec<(String, f64)>,
    /// Whether an earlier part moved after a later one began. Files that come one after
    /// another, and tables with a share in each row, never do that.
    pub together: bool,
    pub metric: Option<Metric>,
    pub report: Option<Report>,
    /// Things waiting in line, when it says so.
    pub waiting: Option<Waiting>,
    /// Times it spoke again after a silence. For a watcher, each one is a rebuild.
    pub bursts: usize,
    /// When the latest ones were, in milliseconds.
    pub woke: VecDeque<u64>,
    /// When it will try again, after something did not work.
    pub retry: Option<Retry>,
    /// Warnings it counted, or the lines that were one.
    pub warnings: usize,
    /// It said the number itself, so lines are no longer counted.
    pub counted: bool,
    /// The start of a message about trying again that goes on in the next line.
    #[serde(skip)]
    unfinished: String,
    /// A port it wanted and could not have, or 0 when it did not say which.
    pub taken: Option<u16>,
    /// The screen of a program that fills its window.
    pub screen: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Retry {
    /// When it said so, in seconds.
    pub at: u64,
    pub wait: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    pub count: usize,
    /// When it said so, in seconds.
    pub at: u64,
}

/// A number that is meant to rise or fall, such as the error of a model in training.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub name: String,
    pub values: VecDeque<f64>,
}

impl Metric {
    pub fn falling_is_good(&self) -> bool {
        ["loss", "error", "perplexity", "mae", "mse", "rmse"]
            .iter()
            .any(|n| self.name.contains(n))
    }
}

/// The result of tests or of a check.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub total: usize,
    pub bad: usize,
    pub unit: String,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a fixed pattern")
}

static LAYER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^\s*(?:[⠀-⣿✔]\s*)?([0-9a-f]{12}):?\s+(Pulling fs layer|Waiting|Downloading|Verifying Checksum|Download complete|Extracting|Pull complete|Already exists)(.*)$",
    )
});
static SIZES: LazyLock<Regex> =
    LazyLock::new(|| re(r"([\d.]+)\s*([kKMGT]?i?B)\s*/\s*([\d.]+)\s*([kKMGT]?i?B)"));
static BAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\s*([\w][\w./@ -]{1,60}?)\s*[:|]?\s+(\d{1,3})(?:\.\d+)?%"));
static METRIC: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b((?:train|val|valid|validation|eval|test)?[_ /-]?(?:loss|error|accuracy|acc|perplexity|reward|score|f1|auc|bleu|mae|mse|rmse))\b['\x22]?\s*[:= ]\s*(-?\d+(?:\.\d+)?(?:e[+-]?\d+)?)(%?)",
    )
});
static PASSED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(\d+)\s+(?:tests?\s+)?(?:passed|passing|pass)\b"));
static FAILED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(\d+)\s+(?:tests?\s+)?(?:failed|failing|fail|failures?)\b"));
/// A line that only counts failures. It must look like a result and not like a sentence.
static ONLY_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^\s*(?:=+\s*|tests:?\s+|[✘✗×✖]\s*)?(\d+)\s+(?:failed|failing|fail)\b(?:\s*\(|\s*,|\s*=|\s+in\b|\s*$)",
    )
});
/// Tests that could not even start, as pytest counts them.
static BROKEN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^=*\s*(?:\d+ \w+, )*(\d+) errors?\b.*\bin [\d.]+s\b"));
static CHECKED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bin (\d+) files?\b.*\bchecked (\d+) (?:source )?files?\b"));
static CLEAN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bno issues found in (\d+) (?:source )?files?\b"));
static WAITING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(\d+)\s+(?:\w+\s+)?(?:waiting|queued|pending|in (?:the )?queue)\b|\b(?:waiting|queued|pending|queue(?: size| length| depth)?)\s*[:=]\s*(\d+)\b",
    )
});

static RETRY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:retry(?:ing)?|try(?:ing)? again|reconnect(?:ing)?)\b.{0,60}?\b(?:in|after)\s+(\d+)(?:\.\d+)?\s*(ms|milliseconds?|s|secs?|seconds?|m|mins?|minutes?)\b",
    )
});
static UNFINISHED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:retry|try again|reconnect)\b[^.]{0,40}$"));
static WARNINGS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(\d+)\s+warnings?\b"));
static WARNING: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\s*(?:npm |yarn )?\[?(?:warning|warn)\b"));
static TAKEN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:EADDRINUSE|address already in use|port is already (?:in use|allocated)|port \d+ is (?:already )?(?:in use|taken|allocated))\b",
    )
});
static PORT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:\bport[ :=]+|:)(\d{2,5})\b"));

fn bytes(n: &str, unit: &str) -> Option<f64> {
    let power = match unit.chars().next()?.to_ascii_lowercase() {
        'k' => 1,
        'm' => 2,
        'g' => 3,
        't' => 4,
        _ => 0,
    };
    Some(n.parse::<f64>().ok()? * 1000f64.powi(power))
}

impl Signs {
    /// Notes that it spoke after being silent.
    pub fn wake(&mut self, ms: u64, again: bool) {
        self.bursts += 1;
        self.woke.push_back(ms);
        if self.woke.len() > MOST_WAKES {
            self.woke.pop_front();
        }
        if again {
            self.start_over();
        }
    }

    /// Forgets the results of a run that is being done again.
    pub fn start_over(&mut self) {
        self.report = None;
        self.parts.clear();
        self.together = false;
        self.warnings = 0;
        self.counted = false;
    }

    /// Reads a line. `settled` is false for one that may still be drawn over.
    pub fn read(&mut self, line: &str, settled: bool) {
        if line.len() > 1000 {
            return;
        }
        if let Some((name, share)) = part(line) {
            // Fetching a layer and unpacking it each count from zero.
            if let Some(n) = self.parts.iter().position(|p| p.0 == name) {
                self.together |= n + 1 < self.parts.len();
                self.parts[n].1 = self.parts[n].1.max(share);
            } else if self.parts.len() < MOST_PARTS {
                self.parts.push((name, share));
            }
            return;
        }
        if let Some(c) = METRIC.captures(line) {
            let name = c[1].trim().to_lowercase();
            // "error 500" is a code and "error 0.21" is a measurement.
            let vague = ["error", "score", "reward"]
                .iter()
                .any(|n| name.ends_with(n));
            let measured = !vague || c[2].contains('.');
            if let Some(v) = c[2].parse::<f64>().ok().filter(|_| measured) {
                let m = self.metric.get_or_insert_with(|| Metric {
                    name: name.clone(),
                    ..Metric::default()
                });
                // The first number it names is the one to follow.
                if m.name == name && v.is_finite() {
                    m.values.push_back(v);
                    if m.values.len() > MOST_VALUES {
                        m.values.pop_front();
                    }
                }
            }
        }
        if !settled {
            return;
        }
        // curl breaks this message in the middle and repeats the first word.
        let begun = std::mem::take(&mut self.unfinished);
        let rest = line.trim_start().trim_start_matches("Warning:");
        let joined = format!("{begun}{rest}");
        if UNFINISHED.is_match(line) {
            self.unfinished = line.trim_end().to_string();
        }
        let text = if begun.is_empty() { line } else { &joined };
        let now = crate::job::now();
        let told = RETRY.captures(text).and_then(|c| {
            let n: u64 = c[1].parse().ok()?;
            let wait = match &c[2].to_lowercase()[..] {
                "ms" | "millisecond" | "milliseconds" => n / 1000,
                u if u.starts_with('m') => n * 60,
                _ => n,
            };
            (wait > 0 && wait <= 86_400).then_some(Retry { at: now, wait })
        });
        // The rest of the same message comes at once. Anything later means the wait is over.
        if told.is_some() || self.retry.as_ref().is_some_and(|r| now > r.at + 1) {
            self.retry = told;
        }
        let waits = self.retry.is_some();
        if let Some(n) = WARNINGS.captures(line).and_then(|c| c[1].parse().ok()) {
            self.warnings = if self.counted {
                self.warnings.max(n)
            } else {
                n
            };
            self.counted = true;
        } else if !self.counted && !waits && WARNING.is_match(line) {
            self.warnings += 1;
        }
        if TAKEN.is_match(line) {
            let port = PORT.captures(line).and_then(|c| c[1].parse().ok());
            self.taken = Some(port.unwrap_or(0));
        }
        if let Some(r) = report(line) {
            self.report = Some(match self.report.take() {
                // Several parts of one run each print their own result.
                Some(old) if old.unit == r.unit => Report {
                    total: old.total + r.total,
                    bad: old.bad + r.bad,
                    unit: r.unit,
                },
                _ => r,
            });
        }
        if let Some(c) = WAITING.captures(line) {
            let n = c.get(1).or_else(|| c.get(2));
            self.waiting = n
                .and_then(|n| n.as_str().parse().ok())
                .map(|count| Waiting {
                    count,
                    at: crate::job::now(),
                });
        }
    }

    /// Whether several pieces really move side by side.
    pub fn has_parts(&self) -> bool {
        self.together
    }
}

fn part(line: &str) -> Option<(String, f64)> {
    if let Some(c) = LAYER.captures(line) {
        let within = SIZES.captures(&c[3]).and_then(|s| {
            let (a, b) = (bytes(&s[1], &s[2])?, bytes(&s[3], &s[4])?);
            (b > 0.0).then(|| (a / b).clamp(0.0, 1.0))
        });
        // Fetching is most of the wait, and unpacking the rest.
        let share = match &c[2] {
            "Downloading" => within.unwrap_or(0.0) * 0.8,
            "Verifying Checksum" | "Download complete" => 0.8,
            "Extracting" => 0.8 + within.unwrap_or(0.0) * 0.2,
            "Pull complete" | "Already exists" => 1.0,
            _ => 0.0,
        };
        return Some((c[1].into(), share));
    }
    let c = BAR.captures(line)?;
    let p: f64 = c[2].parse().ok()?;
    let name = c[1].trim();
    let real = name.contains(['.', '/', '-', '_']) && name.chars().any(char::is_alphabetic);
    (p <= 100.0 && real).then(|| (name.into(), p / 100.0))
}

fn report(line: &str) -> Option<Report> {
    let n = |c: &regex::Captures, i: usize| c[i].parse::<usize>().ok();
    let files = |total, bad| Report {
        total,
        bad,
        unit: "file".into(),
    };
    if let Some(c) = CHECKED.captures(line) {
        return Some(files(n(&c, 2)?, n(&c, 1)?));
    }
    if let Some(c) = CLEAN.captures(line) {
        return Some(files(n(&c, 1)?, 0));
    }
    // Some tools count whole files first. Single tests say more.
    let start = line.trim_start().to_lowercase();
    if ["test files", "test suites", "suites"]
        .iter()
        .any(|s| start.starts_with(s))
    {
        return None;
    }
    let count = |r: &Regex| r.captures(line).and_then(|c| n(&c, 1));
    let passed = count(&PASSED);
    // Many tools give good and bad results a line each.
    let failed = match passed {
        Some(_) => count(&FAILED),
        None => count(&ONLY_FAILED),
    };
    let good = passed.unwrap_or(0);
    let bad = failed.unwrap_or(0) + count(&BROKEN).unwrap_or(0);
    (good + bad > 0).then(|| Report {
        total: good + bad,
        bad,
        unit: "test".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(lines: &[&str]) -> Signs {
        let mut s = Signs::default();
        lines.iter().for_each(|l| s.read(l, true));
        s
    }

    #[test]
    fn pieces_that_move_together_are_told_apart() {
        let s = after(&[
            "a3ed95caeb02: Pulling fs layer",
            "7c1f20a1b2c3: Downloading [==>      ]  5MB/10MB",
            "7c1f20a1b2c3: Downloading [=>       ]  4MB/10MB",
            "a3ed95caeb02: Pull complete",
        ]);
        assert!(s.has_parts());
        assert_eq!(s.parts[0], ("a3ed95caeb02".into(), 1.0));
        assert_eq!(s.parts[1].1, 0.4);
        let s = after(&[
            "model-00001-of-00002.safetensors:  45%|████      | 2.1G/4.7G",
            "model-00002-of-00002.safetensors:  12%|█         | 0.5G/4.7G",
            "model-00001-of-00002.safetensors:  46%|████      | 2.2G/4.7G",
        ]);
        assert!(s.has_parts());
        assert_eq!(s.parts.len(), 2);
        assert!(!after(&["Progress: 45%", " 12% done"]).has_parts());
    }

    #[test]
    fn things_that_come_one_after_another_are_not_parts() {
        // A coverage table, files copied in turn, and a label that holds a changing size.
        for lines in [
            [
                "src/a.py     20      2    90%",
                "src/b.py     31      0   100%",
                "src/c.py      8      4    50%",
            ],
            [
                "notes-1.txt   40%  1MB",
                "notes-1.txt  100%  2MB",
                "notes-2.txt   12%  1MB",
            ],
            [
                "model.bin 12 MB  45%",
                "model.bin 13 MB  48%",
                "model.bin 14 MB  52%",
            ],
        ] {
            assert!(!after(&lines).has_parts(), "{lines:?}");
        }
    }

    #[test]
    fn failures_are_never_lost() {
        let of = |lines: &[&str]| after(lines).report.map(|r| (r.total, r.bad));
        // mocha, bun and Playwright give each result a line of its own.
        assert_eq!(of(&["  12 passing (31ms)", "  1 failing"]), Some((13, 1)));
        assert_eq!(of(&[" 12 pass", " 1 fail"]), Some((13, 1)));
        assert_eq!(
            of(&[
                "  1 failed",
                "    a.spec.ts:3:1 › opens",
                "  11 passed (3.2s)"
            ]),
            Some((12, 1))
        );
        assert_eq!(
            of(&["===== 5 passed, 2 errors in 0.20s ====="]),
            Some((7, 2))
        );
        assert_eq!(of(&["===== 3 failed in 0.12s ====="]), Some((3, 3)));
        assert_eq!(
            of(&["===== 1 failed, 2 errors in 0.12s ====="]),
            Some((3, 3))
        );
        assert_eq!(of(&["Tests:       3 failed, 3 total"]), Some((3, 3)));
        assert_eq!(of(&["      Tests  4 failed (4)"]), Some((4, 4)));
        assert_eq!(of(&["2 failed attempts to reach the server"]), None);
    }

    #[test]
    fn a_wait_before_the_next_try_is_read() {
        let of = |l: &[&str]| after(l).retry.map(|r| r.wait);
        assert_eq!(of(&["Connection lost. Retrying in 8 seconds..."]), Some(8));
        assert_eq!(of(&["reconnecting (attempt 2) in 30s"]), Some(30));
        assert_eq!(of(&["retry 1/5 after 2 minutes"]), Some(120));
        let mut s = after(&["Retrying in 8s"]);
        s.retry.as_mut().unwrap().at -= 5;
        s.read("Connected", true);
        assert_eq!(s.retry, None);
        let s = after(&[
            "Warning: Will retry in 40 seconds. 5 retries",
            "Warning: left.",
        ]);
        assert_eq!((s.retry.map(|r| r.wait), s.warnings), (Some(40), 0));
        // As curl prints it in a window and in a file.
        for lines in [
            [
                "Warning: Problem: connection refused. Will retry in 40 ",
                "Warning: seconds. 5 retries left.",
            ],
            [
                "Warning: Problem: connection refused. Will retry in",
                "Warning: 40 seconds. 5 retries left.",
            ],
        ] {
            assert_eq!(of(&lines), Some(40));
        }
        assert_eq!(of(&["retry logic added in 3 files"]), None);
    }

    #[test]
    fn warnings_are_counted_once() {
        let of = |l: &[&str]| after(l).warnings;
        assert_eq!(
            of(&["warning: unused variable", "npm warn deprecated a@1"]),
            2
        );
        assert_eq!(
            of(&[
                "warning: unused variable",
                "warning: `a` (lib) generated 3 warnings"
            ]),
            3
        );
        assert_eq!(of(&["warning: maybe", "0 errors, 0 warnings"]), 0);
        assert_eq!(of(&["all fine"]), 0);
    }

    #[test]
    fn a_taken_port_is_named() {
        let of = |l: &str| after(&[l]).taken;
        assert_eq!(
            of("Error: listen EADDRINUSE: address already in use :::3000"),
            Some(3000)
        );
        assert_eq!(of("Error: Port 5173 is already in use"), Some(5173));
        assert_eq!(of("bind 0.0.0.0:8080: address already in use"), Some(8080));
        assert_eq!(of("OSError: [Errno 48] Address already in use"), Some(0));
        assert_eq!(of("listening on port 3000"), None);
    }

    #[test]
    fn a_moving_number_is_followed() {
        let s = after(&[
            "epoch 1  train_loss: 0.94  lr 0.001",
            "epoch 1  val_loss: 1.10",
            "epoch 2  train_loss: 0.71  lr 0.001",
        ]);
        let m = s.metric.unwrap();
        assert_eq!((m.name.as_str(), m.values.len()), ("train_loss", 2));
        assert!(m.falling_is_good());
        assert!(after(&["error: cannot find crate", "error: 500"])
            .metric
            .is_none());
    }

    #[test]
    fn results_of_tests_and_checks_are_read() {
        let of = |l: &str| after(&[l]).report.map(|r| (r.total, r.bad));
        assert_eq!(
            of("test result: FAILED. 144 passed; 4 failed; 0 ignored;"),
            Some((148, 4))
        );
        assert_eq!(
            of("      Tests  4 failed | 144 passed (148)"),
            Some((148, 4))
        );
        assert_eq!(of(" Test Files  1 failed | 11 passed (12)"), None);
        assert_eq!(of("===== 12 passed in 0.31s ====="), Some((12, 0)));
        assert_eq!(
            of("Found 9 errors in 4 files (checked 148 source files)"),
            Some((148, 4))
        );
        assert_eq!(of("Compiling 12 files"), None);
        let two = after(&["5 passed; 1 failed", "7 passed; 0 failed"])
            .report
            .unwrap();
        assert_eq!((two.total, two.bad), (13, 1));
    }

    #[test]
    fn a_line_of_waiting_work_is_counted() {
        assert_eq!(
            after(&["sent 12, 34 emails waiting"])
                .waiting
                .map(|w| w.count),
            Some(34)
        );
        assert_eq!(after(&["queue size: 7"]).waiting.map(|w| w.count), Some(7));
        assert_eq!(after(&["waiting for changes"]).waiting, None);
    }
}
