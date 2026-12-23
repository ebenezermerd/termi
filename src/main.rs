use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
};
use termi::{app, config::Config, heard, job, procs::gather, run, settings, view, watch};

const HELP: &str = "\
termi shows everything running in your terminal as drawings.

  termi                  open the screen
  termi run <command>    run a command and show its progress in termi
  termi list             print what is running as plain text
  termi set <name> <value>  change a setting, such as: termi set accent ember
  termi follow claude on|off  remember what Claude Code downloads and installs
  termi watch on|off     keep watching while termi is closed
  termi --version        print the version

Settings are in ~/.config/termi/config.toml";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] if io::stdout().is_terminal() => match app::show() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("termi: {e}");
                ExitCode::FAILURE
            }
        },
        [] | ["list"] => {
            list();
            ExitCode::SUCCESS
        }
        ["run", "--", _, ..] => start(args[2..].to_vec()),
        ["run", first, ..] if first != "--" => start(args[1..].to_vec()),
        ["heard"] => {
            heard::listen(false);
            ExitCode::SUCCESS
        }
        // The plugin for Claude Code says this.
        ["heard", "all"] => {
            heard::listen(true);
            ExitCode::SUCCESS
        }
        ["follow", "claude", how @ ("on" | "off")] => match heard::follow(how == "on") {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        },
        ["watch", "now"] => {
            watch::watch();
            ExitCode::SUCCESS
        }
        ["watch", how @ ("on" | "off")] => match watch::keep(how == "on") {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        },
        ["settings"] => settings(false),
        ["settings", "programs"] => settings(true),
        ["set", ref path @ .., value] if !path.is_empty() => set(path, value),
        ["preview", page, cols, rows] => {
            if let (Ok(c), Ok(r)) = (cols.parse(), rows.parse()) {
                // It ends when nobody reads it any more.
                let _ = app::preview(page, c, r);
            }
            ExitCode::SUCCESS
        }
        ["-h" | "--help" | "help"] => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        ["-V" | "--version"] => {
            println!("termi {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{HELP}");
            ExitCode::from(2)
        }
    }
}

fn fail(e: impl std::fmt::Display) -> ExitCode {
    eprintln!("termi: {e}");
    ExitCode::FAILURE
}

fn set(path: &[&str], value: &str) -> ExitCode {
    let new = Config::load().and_then(|c| settings::set(&c, path, value));
    match new.and_then(|c| c.save().map_err(|e| e.to_string())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// Prints the settings and what can be chosen, for programs that change them.
fn settings(programs: bool) -> ExitCode {
    match Config::load() {
        Ok(c) => {
            let all = if programs {
                settings::programs(&gather())
            } else {
                settings::describe(&c)
            };
            // A reader that closes early is not a mistake.
            let _ = writeln!(io::stdout(), "{all}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

fn start(command: Vec<String>) -> ExitCode {
    match run::run(command) {
        // The exit code of the command is passed on as it is.
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("termi: {e}");
            ExitCode::from(127)
        }
    }
}

fn list() {
    let now = job::now();
    for i in gather() {
        let ports: Vec<String> = i.ports.iter().map(|p| format!(":{}", p.number)).collect();
        let line = format!(
            "{:<24} {:<14} {:<13} {:<22} {:<14} {:>6} {:>8}  {}",
            i.name,
            view::state(&i, now).word(),
            i.kind.words(),
            i.project.as_deref().unwrap_or("No project"),
            i.by,
            format!("{:.1}%", i.cpu),
            view::size(i.memory as f64),
            ports.join(" ")
        );
        // Stop quietly when the reader closes, as `head` does.
        if writeln!(io::stdout(), "{line}").is_err() {
            return;
        }
    }
}
