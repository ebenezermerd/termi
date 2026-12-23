//! Reads progress and questions from what a program prints.

use crate::forms::Progress;
use regex::Regex;
use std::sync::LazyLock;

fn re(s: &str) -> Regex {
    Regex::new(s).expect("built in pattern")
}

static STEP: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(?:^|\s)step\s+(\d{1,3})\s*(?:/|of)\s*(\d{1,3})\b"));
static BRACKET: LazyLock<Regex> =
    LazyLock::new(|| re(r"[\[(]\s*(\d{1,7})\s*/\s*(\d{1,7})\s*[\])]"));
static BYTES: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(\d+(?:\.\d+)?)\s*([kmgt]?i?b)?\s*(?:/|of)\s*(\d+(?:\.\d+)?)\s*([kmgt]i?b)\b")
});
static COUNT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:^|[\s:(\[|])(\d[\d,]{0,11})\s?(?:/|\sof\s)\s?(\d[\d,]{0,11})(?:\s+([A-Za-z]{3,14}))?(?:$|[\s:;,.)\]|])",
    )
});
/// Percent and size of all, of what came and of what was sent, two speeds, three times, a speed.
static CURL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^\s*(\d{1,3})\s+([\d.]+[kMGTP]?)\s+\d{1,3}\s+([\d.]+[kMGTP]?)\s+\d{1,3}\s+[\d.]+[kMGTP]?\s+[\d.]+[kMGTP]?\s+[\d.]+[kMGTP]?(?:\s+[-\d]\S*[:d]\S*){3}\s+[\d.]+[kMGTP]?\s*$",
    )
});
static PERCENT: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|[^\d.])(\d{1,3}(?:\.\d+)?)\s?%"));
static ASKS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(\?\s*$|\[y/n\]|\(y/n\)|\(yes/no.*\)|\[yes/no\]|^\s*[?◆]\s+\S|(password|passphrase|username|token|code|continue|press \S+)[^:]{0,40}:\s*$)|\b(which|what|enter|type|choose|select|pick|provide|name|username|email|number|choice|answer|path|port|url|version|title|description|command|repository|keywords|author|license)\b[^:]*:\s*$|[?:]\s*(\([^()]*\)|\[[^\[\]]*\])\s*$",
    )
});

fn num(s: &str) -> Option<f64> {
    s.replace(',', "").parse().ok()
}

fn bytes(n: &str, unit: &str) -> Option<f64> {
    let unit = unit.to_ascii_lowercase();
    let step: f64 = if unit.contains('i') { 1024.0 } else { 1000.0 };
    let power = match unit.chars().next()? {
        'k' => 1,
        'm' => 2,
        'g' => 3,
        't' => 4,
        _ => 0,
    };
    Some(num(n)? * step.powi(power))
}

/// A row of the table that curl prints. Without a known total it says nothing about progress.
fn curl(row: &regex::Captures) -> Option<Progress> {
    let size = |s: &str| {
        let (n, power) = match s.char_indices().last()? {
            (at, c) if c.is_ascii_alphabetic() => (&s[..at], " kMGTP".find(c)? as i32),
            _ => (s, 0),
        };
        Some(n.parse::<f64>().ok()? * 1024f64.powi(power))
    };
    let total = size(&row[2]).filter(|t| *t > 0.0)?;
    Some(match size(&row[3])? {
        // What is sent has a column of its own.
        0.0 => Progress::Percent(num(&row[1])?),
        done => Progress::Bytes {
            done: done.min(total),
            total,
        },
    })
}

/// Finds progress in one line of output.
pub fn read(line: &str) -> Option<Progress> {
    if let Some(c) = CURL.captures(line) {
        return curl(&c);
    }
    if let Some(c) = STEP.captures(line) {
        let (now, total) = (c[1].parse().ok()?, c[2].parse().ok()?);
        if (1..=total).contains(&now) && total <= 12 {
            return Some(Progress::Steps { now, total });
        }
    }
    if let Some(c) = BYTES.captures(line) {
        let small = c.get(2).map_or(&c[4], |m| m.as_str());
        let (done, total) = (bytes(&c[1], small)?, bytes(&c[3], &c[4])?);
        if total > 0.0 && done <= total * 1.01 {
            return Some(Progress::Bytes {
                done: done.min(total),
                total,
            });
        }
    }
    let count = |a: &str, b: &str, unit: &str| {
        let (done, total) = (num(a)?, num(b)?);
        (total >= 2.0 && done <= total).then(|| Progress::Count {
            done,
            total,
            unit: unit.to_lowercase(),
        })
    };
    if let Some(p) = BRACKET.captures(line).and_then(|c| count(&c[1], &c[2], "")) {
        return Some(p);
    }
    if let Some(p) = COUNT.captures(line).and_then(|c| {
        let unit = c.get(3).map_or("", |m| m.as_str());
        count(&c[1], &c[2], unit)
    }) {
        return Some(p);
    }
    let p = num(&PERCENT.captures(line)?[1])?;
    (p <= 100.0).then_some(Progress::Percent(p))
}

/// Whether this line looks like it waits for an answer.
pub fn asks(line: &str) -> bool {
    line.len() < 400 && ASKS.is_match(line)
}

/// Keeps the best reading so far. A count says more than a percentage.
pub fn merge(old: Option<Progress>, new: Progress) -> Progress {
    match (&old, &new) {
        (Some(o), Progress::Percent(p))
            if !matches!(o, Progress::Percent(_)) && (o.share() * 100.0 - p).abs() < 12.0 =>
        {
            old.unwrap_or(new)
        }
        _ => new,
    }
}

/// Turns raw terminal output into plain lines.
#[derive(Default)]
pub struct Lines {
    line: Vec<u8>,
    escape: Escape,
    returned: bool,
}

#[derive(Default, PartialEq)]
enum Escape {
    #[default]
    None,
    Start,
    Csi,
    Text,
    TextEnd,
}

pub enum Output {
    /// A finished line.
    Line(String),
    /// A line that was drawn over in place, as progress bars do.
    Redraw(String),
}

impl Lines {
    pub fn feed(&mut self, data: &[u8]) -> Vec<Output> {
        let mut out = Vec::new();
        for &b in data {
            match self.escape {
                Escape::Start => {
                    self.escape = match b {
                        b'[' => Escape::Csi,
                        b']' | b'P' | b'_' | b'^' => Escape::Text,
                        b'(' | b')' => Escape::TextEnd,
                        _ => Escape::None,
                    };
                    continue;
                }
                Escape::Csi => {
                    if (0x40..=0x7e).contains(&b) {
                        self.escape = Escape::None;
                        // Moving or clearing the line starts it over.
                        if matches!(b, b'A' | b'F' | b'G' | b'H' | b'K') && !self.line.is_empty() {
                            out.push(Output::Redraw(self.take()));
                        }
                    }
                    continue;
                }
                Escape::Text => {
                    if b == 0x07 {
                        self.escape = Escape::None;
                    } else if b == 0x1b {
                        self.escape = Escape::TextEnd;
                    }
                    continue;
                }
                Escape::TextEnd => {
                    self.escape = Escape::None;
                    continue;
                }
                Escape::None => {}
            }
            if self.returned && b != b'\n' && !self.line.is_empty() {
                out.push(Output::Redraw(self.take()));
            }
            self.returned = b == b'\r';
            match b {
                0x1b => self.escape = Escape::Start,
                b'\n' => out.push(Output::Line(self.take())),
                b'\r' => {}
                0x08 => {
                    self.line.pop();
                }
                b'\t' => self.line.push(b' '),
                0..=0x1f | 0x7f => {}
                _ if self.line.len() < 4000 => self.line.push(b),
                _ => {}
            }
        }
        out
    }

    /// What is on the line now, before it ends.
    pub fn partial(&self) -> String {
        String::from_utf8_lossy(&self.line).trim_end().to_string()
    }

    fn take(&mut self) -> String {
        let s = String::from_utf8_lossy(&self.line).trim_end().to_string();
        self.line.clear();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(done: f64, total: f64, unit: &str) -> Option<Progress> {
        Some(Progress::Count {
            done,
            total,
            unit: unit.into(),
        })
    }

    #[test]
    fn reads_common_progress_lines() {
        assert_eq!(
            read("412 of 676 packages in place"),
            count(412.0, 676.0, "packages")
        );
        assert_eq!(
            read("   Building [=====>      ] 120/340: serde, regex"),
            count(120.0, 340.0, "")
        );
        assert_eq!(read("[3/12] Linking"), count(3.0, 12.0, ""));
        assert_eq!(read("1,200/52,000 notes"), count(1200.0, 52000.0, "notes"));
        assert_eq!(read(" 37% 1.2MB/s"), Some(Progress::Percent(37.0)));
        assert_eq!(
            read("Step 3/5 : RUN make"),
            Some(Progress::Steps { now: 3, total: 5 })
        );
        assert_eq!(
            read("model.gguf 1.5/4.2 GB 48 MB/s"),
            Some(Progress::Bytes {
                done: 1.5e9,
                total: 4.2e9
            })
        );
    }

    #[test]
    fn reads_the_table_of_curl() {
        let row = " 62 11.4M   62 7347k    0     0  2046k      0  0:00:05  0:00:03  0:00:02 2046k";
        let total = 11.4 * 1024.0 * 1024.0;
        let done = 7347.0 * 1024.0;
        assert_eq!(read(row), Some(Progress::Bytes { done, total }));
        let row = "100 12000    0     0  100 12000      0  9000  0:00:01 --:--:--  0:00:01  9000";
        assert_eq!(read(row), Some(Progress::Percent(100.0)));
        let unknown =
            "  0     0    0 7347k    0     0  2046k      0 --:--:--  0:00:03 --:--:-- 2046k";
        assert_eq!(read(unknown), None);
    }

    #[test]
    fn ignores_things_that_only_look_like_progress() {
        for line in [
            "Listening on http://localhost:3000",
            "2026/12/22 18:30:05 started",
            "Compiling serde v1.0.230",
            "GET /a/1/2 200",
            "340 of 12 files",
            "250% faster",
            "",
        ] {
            assert_eq!(read(line), None, "{line}");
        }
    }

    #[test]
    fn a_count_is_kept_over_the_matching_percentage() {
        let old = count(50.0, 100.0, "files");
        assert_eq!(merge(old.clone(), Progress::Percent(51.0)), old.unwrap());
        assert_eq!(merge(None, Progress::Percent(5.0)), Progress::Percent(5.0));
    }

    #[test]
    fn spots_questions() {
        for q in [
            "Overwrite existing files? [y/N]",
            "? Which template should it use?",
            "Password:",
            "Which name:",
            "Enter a number:",
            "Port (3000):",
            "package name: (harbor-shop)",
            "Is this OK? (yes)",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])?",
        ] {
            assert!(asks(q), "{q}");
        }
        for s in [
            "Listening on port 3000",
            "Compiling foo",
            "Downloading model:",
            "Tests:",
            "error: not found",
        ] {
            assert!(!asks(s), "{s}");
        }
    }

    #[test]
    fn colours_and_redraws_become_plain_lines() {
        let mut l = Lines::default();
        let mut got = Vec::new();
        for o in l.feed(b"\x1b[32mok\x1b[0m done\r\n10%\r20%\r\x1b]0;title\x07next") {
            got.push(match o {
                Output::Line(s) => format!("L:{s}"),
                Output::Redraw(s) => format!("R:{s}"),
            });
        }
        assert_eq!(got, ["L:ok done", "R:10%", "R:20%"]);
        assert_eq!(l.partial(), "next");
    }
}
