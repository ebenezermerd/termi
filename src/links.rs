//! Finds which programs use each other, from the connections that are open now.

use crate::{known::Kind, procs::Item};
use std::process::{Command, Stdio};

/// A process and the port on this computer that it is connected to.
pub type Link = (u32, u16);

/// Reads the open connections within this computer. `None` when they cannot be read.
pub fn read() -> Option<Vec<Link>> {
    // It ends with an error when there is nothing to list, so only a missing tool counts.
    let out = Command::new("lsof")
        .args(["-nP", "-iTCP", "-sTCP:ESTABLISHED", "-Fpn"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(parse(&String::from_utf8_lossy(&out.stdout)))
}

fn parse(text: &str) -> Vec<Link> {
    let mut pid = 0;
    let mut all = Vec::new();
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().unwrap_or(0);
        } else if let Some((_, to)) = line.strip_prefix('n').and_then(|n| n.split_once("->")) {
            let Some((host, port)) = to.rsplit_once(':') else {
                continue;
            };
            let here = host.starts_with("127.") || host == "[::1]";
            if let (true, Ok(port)) = (here, port.parse()) {
                all.push((pid, port));
            }
        }
    }
    all.sort_unstable();
    all.dedup();
    all
}

/// Pairs of positions in `items`: the first one uses the second.
pub fn between(items: &[Item], links: &[Link]) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    for (a, i) in items.iter().enumerate() {
        for (b, j) in items.iter().enumerate() {
            let connected = links.iter().any(|(pid, port)| {
                i.members.iter().any(|m| m.0 == *pid) && j.ports.iter().any(|p| p.number == *port)
            });
            let needed = match (&i.container, &j.container) {
                (Some(x), Some(y)) if x.project == y.project => {
                    y.service.as_ref().is_some_and(|s| x.needs.contains(s))
                }
                _ => false,
            };
            if a != b && (connected || needed) {
                all.push((a, b));
            }
        }
    }
    all
}

/// Whether this tool started that program. Several copies of one tool can be open.
pub fn started(tool: &Item, i: &Item) -> bool {
    tool.kind == Kind::Assistant
        && i.starter
            .is_some_and(|p| tool.members.iter().any(|m| m.0 == p))
}

/// What belongs together with `item`: its project, or all that this very AI tool started.
pub fn family<'a>(items: &'a [Item], item: &Item) -> Vec<&'a Item> {
    let same = |i: &Item| {
        if item.kind == Kind::Assistant {
            return started(item, i);
        }
        if i.kind == Kind::Assistant {
            return false;
        }
        match (&item.container, &i.container) {
            (Some(a), Some(b)) => a.project.is_some() && a.project == b.project,
            _ => item.root.is_some() && item.root == i.root,
        }
    };
    items
        .iter()
        .filter(|i| i.key == item.key || (i.running() && same(i)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{procs::Port, view::tests::item};

    #[test]
    fn only_connections_within_this_computer_count() {
        let text = "p10\nf3\nn127.0.0.1:50000->127.0.0.1:5432\nf4\nn10.0.0.2:50001->1.2.3.4:443\np11\nf9\nn[::1]:50002->[::1]:6379\n";
        assert_eq!(parse(text), [(10, 5432), (11, 6379)]);
    }

    #[test]
    fn a_connection_shows_who_uses_whom() {
        let mut web = item(None);
        web.members = vec![(10, 1)];
        let mut db = item(None);
        db.key = "db".into();
        db.members = vec![(20, 1)];
        db.ports.insert(Port {
            number: 5432,
            open: false,
        });
        // The database also holds its own end of the connection.
        let links = [(10, 5432), (20, 50000)];
        assert_eq!(between(&[web, db], &links), [(0, 1)]);
    }

    #[test]
    fn families_follow_the_project_or_the_tool() {
        let mut all: Vec<Item> = (0..5).map(|_| item(None)).collect();
        for (n, i) in all.iter_mut().enumerate() {
            i.key = n.to_string();
            i.members = vec![(10 + n as u32, 1)];
        }
        // Two repositories with one name are not one project.
        all[2].root = Some("/other/shop".into());
        all[2].starter = Some(13);
        for n in [3, 4] {
            all[n].kind = Kind::Assistant;
            all[n].name = "Claude Code".into();
        }
        all[1].starter = Some(14);
        let keys =
            |i: &Item| -> Vec<String> { family(&all, i).iter().map(|i| i.key.clone()).collect() };
        assert_eq!(keys(&all[0]), ["0", "1"]);
        assert_eq!(keys(&all[2]), ["2"]);
        assert_eq!(keys(&all[3]), ["2", "3"]);
        assert_eq!(keys(&all[4]), ["1", "4"]);
    }
}
