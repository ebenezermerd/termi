//! What the Mac app and scripts use to read and change the settings file.

use crate::{config::Config, forms::Form, heard, known::Kind, procs::Item, view, watch};
use serde_json::{json, Value};

/// Changes one setting. An empty `value` removes an entry from a list such as `views`.
pub fn set(config: &Config, path: &[&str], value: &str) -> Result<Config, String> {
    let mut all = serde_json::to_value(config).map_err(|e| e.to_string())?;
    let name = path.join(" ");
    let (last, folders) = path.split_last().ok_or("no setting was named")?;
    let mut at = &mut all;
    for f in folders {
        at = at
            .get_mut(f)
            .ok_or_else(|| format!("there is no setting called {name}"))?;
    }
    let at = at
        .as_object_mut()
        .ok_or_else(|| format!("there is no setting called {name}"))?;
    let open = matches!(folders, ["views" | "taught"]);
    if !open && !at.contains_key(*last) {
        return Err(format!("there is no setting called {name}"));
    }
    if open && value.is_empty() {
        at.remove(*last);
    } else {
        // Words need no quotes, so `accent ember` works as it is.
        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::from(value));
        at.insert(last.to_string(), value);
    }
    serde_json::from_value(all).map_err(|e| format!("{name} cannot be \"{value}\": {e}"))
}

fn form(f: &Form) -> Value {
    json!({"key": f, "name": f.name(), "about": f.about()})
}

/// The settings and what can be chosen, as JSON.
pub fn describe(config: &Config) -> Value {
    let planned: Vec<Value> = [Form::Blocks, Form::Number, Form::Log]
        .iter()
        .map(form)
        .collect();
    let kinds: Vec<Value> = Kind::ALL
        .iter()
        .map(|k| {
            let forms: Vec<Value> = view::offers(*k).iter().map(form).collect();
            json!({"key": k.key(), "name": k.many(), "forms": forms})
        })
        .chain([json!({
            "key": "scheduled",
            "name": "Scheduled jobs",
            "forms": planned,
        })])
        .collect();
    json!({
        "file": Config::path(),
        "values": config,
        "kinds": kinds,
        "follows": heard::on(),
        "watches": watch::on(),
    })
}

/// The programs that can have a place on the board, and the drawings that fit each.
pub fn programs(items: &[Item]) -> Value {
    let mut programs: Vec<Value> = Vec::new();
    for i in items {
        let forms: Vec<Value> = view::views(i).iter().map(form).collect();
        let p = json!({"name": i.name, "project": i.project, "forms": forms});
        if !programs
            .iter()
            .any(|q| q["name"] == p["name"] && q["project"] == p["project"])
        {
            programs.push(p);
        }
    }
    programs.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Accent, Layout};

    #[test]
    fn settings_change_one_at_a_time() {
        let c = Config::default();
        assert_eq!(set(&c, &["accent"], "ember").unwrap().accent, Accent::Ember);
        assert!(!set(&c, &["show", "docker"], "false").unwrap().show.docker);
        assert_eq!(
            set(&c, &["board", "layout"], "stacked")
                .unwrap()
                .board
                .layout,
            Layout::Stacked
        );
        let c = set(&c, &["taught", "my tool.sh"], "wave").unwrap();
        assert_eq!(c.taught["my tool.sh"], Form::Wave);
        assert!(set(&c, &["taught", "my tool.sh"], "")
            .unwrap()
            .taught
            .is_empty());
        let tiles = r#"[{"program":"Vite","project":"shop"}]"#;
        let c = set(&c, &["board", "tiles"], tiles).unwrap();
        assert_eq!(c.board.tiles[0].program, "Vite");
        for (path, value) in [
            (&["accent"][..], "plaid"),
            (&["nothing"], "1"),
            (&["show", "x"], "true"),
            (&["movement"], "perhaps"),
            (&["views", "server"], "nonsense"),
        ] {
            assert!(set(&c, path, value).is_err(), "{path:?} {value}");
        }
    }

    #[test]
    fn each_kind_offers_its_drawings() {
        let all = describe(&Config::default());
        assert_eq!(all["kinds"].as_array().unwrap().len(), Kind::ALL.len() + 1);
        assert_eq!(
            programs(&[crate::view::tests::item(None)])[0]["project"],
            "shop"
        );
        let install = view::offers(Kind::Install);
        assert!(install.contains(&Form::Fill) && install.contains(&Form::Layers));
    }
}
