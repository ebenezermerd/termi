//! Reads what else a command says about itself: its parts, a number it is moving, its result.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::LazyLock};

const MOST_PARTS: usize = 24;
const MOST_VALUES: usize = 240;
const MOST_WAKES: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signs {
    /// Pieces that move at the same time, and how far each one is from 0 to 1.
    pub parts: Vec<(String, f64)>,
    pub metric: Option<Metric>,
    pub report: Option<Report>,
    /// Things waiting in line, when it says so.
    pub waiting: Option<Waiting>,
    /// Times it spoke again after a silence. For a watcher, each one is a rebuild.
    pub bursts: usize,
    /// When the latest ones were, in milliseconds.
    pub woke: VecDeque<u64>,
    /// The screen of a program that fills its window.
    pub screen: Vec<String>,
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
static CHECKED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bin (\d+) files?\b.*\bchecked (\d+) (?:source )?files?\b"));
static CLEAN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bno issues found in (\d+) (?:source )?files?\b"));
static WAITING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(\d+)\s+(?:\w+\s+)?(?:waiting|queued|pending|in (?:the )?queue)\b|\b(?:waiting|queued|pending|queue(?: size| length| depth)?)\s*[:=]\s*(\d+)\b",
    )
});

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
            // A watcher starts over, so its last result no longer counts.
            self.report = None;
        }
    }

    /// Reads a line. `settled` is false for one that may still be drawn over.
    pub fn read(&mut self, line: &str, settled: bool) {
        if line.len() > 1000 {
            return;
        }
        if let Some((name, share)) = part(line) {
            // Fetching a layer and unpacking it each count from zero.
            if let Some(p) = self.parts.iter_mut().find(|p| p.0 == name) {
                p.1 = p.1.max(share);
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
        self.parts.len() > 1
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
    let passed = PASSED.captures(line).and_then(|c| n(&c, 1));
    let failed = FAILED.captures(line).and_then(|c| n(&c, 1));
    let good = passed?;
    let bad = failed.unwrap_or(0);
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
        ]);
        assert_eq!(s.parts.len(), 2);
        assert!(!after(&["Progress: 45%", " 12% done"]).has_parts());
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
