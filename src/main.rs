use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    process::ExitCode,
    thread,
    time::Duration,
};
use termi::{
    app,
    containers::Reader,
    job, plans,
    procs::{self, Scanner},
    run, view,
};

const HELP: &str = "\
termi shows everything running in your terminal as drawings.

  termi                  open the screen
  termi run <command>    run a command and show its progress in termi
  termi list             print what is running as plain text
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
    let mut scanner = Scanner::default();
    let mut docker = Reader::default();
    let nobody = HashSet::new();
    scanner.scan();
    docker.read(&nobody);
    // CPU use is measured between two readings.
    thread::sleep(Duration::from_millis(300));
    let now = job::now();
    let mut items = scanner.scan();
    procs::add_containers(&mut items, docker.read(&nobody).unwrap_or_default(), now);
    procs::add_plans(&mut items, plans::Reader::default().read(), now);
    for i in items {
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
