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
    /// Heavier dots, and the quiet ones stand out more. Reads better from far away.
    Bold,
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

/// What is shown when termi opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Start {
    #[default]
    Everything,
    Board,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    One,
    Side,
    Stacked,
    #[default]
    Four,
}

impl Layout {
    pub const MOST: usize = 4;

    pub fn count(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::Side | Layout::Stacked => 2,
            Layout::Four => Layout::MOST,
        }
    }

    pub fn for_count(n: usize) -> Layout {
        match n {
            0 | 1 => Layout::One,
            2 => Layout::Side,
            _ => Layout::Four,
        }
    }
}

/// One place on the board. It belongs to a program by name, so it survives a restart of it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Tile {
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<Form>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Board {
    pub layout: Layout,
    pub tiles: Vec<Tile>,
}

/// What is on the main screen.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub docker: bool,
    /// Jobs that finished or failed a short while ago.
    pub ended: bool,
    /// Parts of the system that use a port.
    pub system: bool,
}

impl Default for Show {
    fn default() -> Self {
        Show {
            docker: true,
            ended: true,
            system: false,
        }
    }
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
    /// The dots burst when a job is done.
    pub celebrate: bool,
    /// Off stops a program at once. Forcing one, or stopping a whole family, always asks.
    pub confirm: bool,
    /// A message from the system when a job started with `termi run` fails or asks something.
    pub notify: bool,
    pub start: Start,
    pub show: Show,
    pub board: Board,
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
            celebrate: true,
            confirm: true,
            notify: false,
            start: Start::default(),
            show: Show::default(),
            board: Board::default(),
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

    /// Settings that this version does not know, from a newer one, stay in the file.
    pub fn save(&self) -> io::Result<()> {
        let path = Config::path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let old = fs::read_to_string(&path).unwrap_or_default();
        let text = self.over(&old)?;
        let next = path.with_extension("toml.new");
        fs::write(&next, text)?;
        fs::rename(next, path)
    }

    /// The text of the file with these settings in it.
    fn over(&self, old: &str) -> io::Result<String> {
        let mut all: toml::Table = toml::from_str(old).unwrap_or_default();
        let new = toml::Table::try_from(self).map_err(io::Error::other)?;
        for (k, v) in new {
            match (all.get_mut(&k), v) {
                // In these, what is gone was taken out on purpose.
                (Some(toml::Value::Table(t)), toml::Value::Table(v))
                    if k != "views" && k != "taught" =>
                {
                    t.extend(v);
                }
                (_, v) => {
                    all.insert(k, v);
                }
            }
        }
        toml::to_string_pretty(&all).map_err(io::Error::other)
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
    fn settings_of_a_newer_version_stay() {
        let mut c = Config::default();
        c.taught.insert("x".into(), Form::Tape);
        let text = c.over("later = 3\n[show]\nsounds = true\n[taught]\ny = \"wave\"\n");
        let text = text.unwrap();
        assert!(
            text.contains("later = 3") && text.contains("sounds = true"),
            "{text}"
        );
        assert!(!text.contains("wave"));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let c: Config = toml::from_str("background = \"paper\"").unwrap();
        assert_eq!(c.accent, Accent::Violet);
        assert!(c.movement);
    }
}
