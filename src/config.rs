//! The settings file. The Mac app edits this same file.

use crate::forms::Form;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Violet,
    Ember,
    Amber,
    Rose,
    Ice,
    Lime,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    #[default]
    Black,
    Paper,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dots {
    #[default]
    Braille,
    /// For terminals and fonts without braille characters.
    Plain,
}

/// How a question that waits for the user looks when it is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Questions {
    /// The whole window takes the accent colour.
    #[default]
    Colour,
    /// The window keeps its usual background.
    Calm,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub accent: Accent,
    pub background: Background,
    pub dots: Dots,
    pub questions: Questions,
    /// Off holds every drawing still.
    pub movement: bool,
    /// Drawings chosen by the user, by kind of process.
    pub views: BTreeMap<String, Form>,
    /// Drawings for programs that termi does not know, by the name of the program.
    pub taught: BTreeMap<String, Form>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            accent: Accent::default(),
            background: Background::default(),
            dots: Dots::default(),
            questions: Questions::default(),
            movement: true,
            views: BTreeMap::new(),
            taught: BTreeMap::new(),
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn base(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
        .join("termi")
}

pub fn state_dir() -> PathBuf {
    base("XDG_STATE_HOME", ".local/state")
}

impl Config {
    pub fn path() -> PathBuf {
        base("XDG_CONFIG_HOME", ".config").join("config.toml")
    }

    /// Reads the settings. A missing file means the defaults.
    pub fn load() -> Result<Config, String> {
        let path = Config::path();
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Config::path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let next = path.with_extension("toml.new");
        fs::write(&next, text)?;
        fs::rename(next, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let mut c = Config {
            accent: Accent::Ember,
            movement: false,
            ..Config::default()
        };
        c.views.insert("server".into(), Form::Ring);
        c.taught.insert("my tool.sh".into(), Form::Tape);
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let c: Config = toml::from_str("background = \"paper\"").unwrap();
        assert_eq!(c.accent, Accent::Violet);
        assert!(c.movement);
    }
}
