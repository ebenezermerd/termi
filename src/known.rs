//! Turns a command line into a name a person would use.

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Server,
    Database,
    Build,
    Install,
    Download,
    Test,
    Watcher,
    Tunnel,
    Assistant,
    Editor,
    Script,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Install,
        Kind::Download,
        Kind::Build,
        Kind::Test,
        Kind::Server,
        Kind::Database,
        Kind::Watcher,
        Kind::Tunnel,
        Kind::Script,
        Kind::Assistant,
        Kind::Editor,
        Kind::Other,
    ];

    /// What a list of them is called.
    pub fn many(self) -> &'static str {
        match self {
            Kind::Server => "Servers",
            Kind::Database => "Databases",
            Kind::Build => "Builds",
            Kind::Install => "Installs",
            Kind::Download => "Downloads",
            Kind::Test => "Tests",
            Kind::Watcher => "File watchers",
            Kind::Tunnel => "Connections",
            Kind::Assistant => "AI tools",
            Kind::Editor => "Full screen programs",
            Kind::Script => "Scripts",
            Kind::Other => "Not recognised yet",
        }
    }

    /// The name used in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Server => "server",
            Kind::Database => "database",
            Kind::Build => "build",
            Kind::Install => "install",
            Kind::Download => "download",
            Kind::Test => "test",
            Kind::Watcher => "watcher",
            Kind::Tunnel => "tunnel",
            Kind::Assistant => "assistant",
            Kind::Editor => "editor",
            Kind::Script => "script",
            Kind::Other => "other",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Kind::Server => "Server",
            Kind::Database => "Database",
            Kind::Build => "Build",
            Kind::Install => "Install",
            Kind::Download => "Download",
            Kind::Test => "Tests",
            Kind::Watcher => "Watcher",
            Kind::Tunnel => "Connection",
            Kind::Assistant => "AI tool",
            Kind::Editor => "Open program",
            Kind::Script => "Script",
            Kind::Other => "Program",
        }
    }
}

/// Program, a word its arguments must hold (or nothing), the name, the kind.
const KNOWN: &[(&str, &str, &str, Kind)] = &[
    ("next-server", "", "Next.js", Kind::Server),
    ("next", "dev", "Next.js", Kind::Server),
    ("next", "start", "Next.js", Kind::Server),
    ("next", "build", "Next.js build", Kind::Build),
    ("vite", "build", "Vite build", Kind::Build),
    ("vite", "", "Vite", Kind::Server),
    ("astro", "dev", "Astro", Kind::Server),
    ("nuxt", "dev", "Nuxt", Kind::Server),
    ("nest", "start", "NestJS", Kind::Server),
    ("expo", "start", "Expo", Kind::Server),
    ("react-scripts", "start", "React app", Kind::Server),
    ("storybook", "", "Storybook", Kind::Server),
    ("webpack", "serve", "webpack", Kind::Server),
    ("wrangler", "dev", "Cloudflare Worker", Kind::Server),
    ("uvicorn", "", "Uvicorn", Kind::Server),
    ("gunicorn", "", "Gunicorn", Kind::Server),
    ("flask", "run", "Flask", Kind::Server),
    ("fastapi", "", "FastAPI", Kind::Server),
    ("manage.py", "runserver", "Django", Kind::Server),
    ("rails", "s", "Rails", Kind::Server),
    ("puma", "", "Puma", Kind::Server),
    ("artisan", "serve", "Laravel", Kind::Server),
    ("http.server", "", "File server", Kind::Server),
    ("caddy", "", "Caddy", Kind::Server),
    ("nginx", "", "nginx", Kind::Server),
    ("ollama", "serve", "Ollama", Kind::Server),
    ("ollama", "pull", "Ollama download", Kind::Download),
    ("ollama", "", "Ollama", Kind::Server),
    ("jupyter-lab", "", "Jupyter", Kind::Server),
    ("jupyter", "", "Jupyter", Kind::Server),
    ("postgres", "", "Postgres", Kind::Database),
    ("redis-server", "", "Redis", Kind::Database),
    ("mysqld", "", "MySQL", Kind::Database),
    ("mariadbd", "", "MariaDB", Kind::Database),
    ("mongod", "", "MongoDB", Kind::Database),
    ("cargo", "build", "Cargo build", Kind::Build),
    ("cargo", "test", "Cargo tests", Kind::Test),
    ("cargo", "install", "Cargo install", Kind::Install),
    ("cargo", "clippy", "Clippy", Kind::Build),
    ("make", "", "Make", Kind::Build),
    ("ninja", "", "Ninja", Kind::Build),
    ("cmake", "", "CMake", Kind::Build),
    ("xcodebuild", "test", "Xcode tests", Kind::Test),
    ("xcodebuild", "", "Xcode build", Kind::Build),
    ("go", "build", "Go build", Kind::Build),
    ("go", "test", "Go tests", Kind::Test),
    ("docker", "build", "Docker build", Kind::Build),
    ("docker", "pull", "Docker download", Kind::Download),
    ("docker", "compose", "Docker Compose", Kind::Watcher),
    ("tsc", "-w", "TypeScript", Kind::Watcher),
    ("tsc", "--watch", "TypeScript", Kind::Watcher),
    ("tsc", "", "TypeScript check", Kind::Build),
    ("nodemon", "", "nodemon", Kind::Watcher),
    ("vitest", "", "Vitest", Kind::Test),
    ("jest", "", "Jest", Kind::Test),
    ("pytest", "", "pytest", Kind::Test),
    ("playwright", "test", "Playwright tests", Kind::Test),
    ("npm", "install", "npm install", Kind::Install),
    ("npm", "ci", "npm install", Kind::Install),
    ("pnpm", "install", "pnpm install", Kind::Install),
    ("pnpm", "add", "pnpm install", Kind::Install),
    ("yarn", "install", "yarn install", Kind::Install),
    ("bun", "install", "bun install", Kind::Install),
    ("pip", "install", "pip install", Kind::Install),
    ("pip3", "install", "pip install", Kind::Install),
    ("uv", "sync", "uv install", Kind::Install),
    ("uv", "pip", "uv install", Kind::Install),
    ("brew", "install", "Homebrew install", Kind::Install),
    ("brew", "upgrade", "Homebrew upgrade", Kind::Install),
    ("brew.rb", "install", "Homebrew install", Kind::Install),
    ("brew.rb", "upgrade", "Homebrew upgrade", Kind::Install),
    ("git", "clone", "Git clone", Kind::Download),
    ("git", "pull", "Git pull", Kind::Download),
    ("git", "fetch", "Git fetch", Kind::Download),
    ("git", "push", "Git push", Kind::Script),
    ("curl", "", "curl", Kind::Download),
    ("wget", "", "wget", Kind::Download),
    ("aria2c", "", "aria2", Kind::Download),
    ("yt-dlp", "", "yt-dlp", Kind::Download),
    ("rsync", "", "rsync", Kind::Download),
    (
        "huggingface-cli",
        "download",
        "Model download",
        Kind::Download,
    ),
    ("ssh", "", "SSH", Kind::Tunnel),
    ("ngrok", "", "ngrok", Kind::Tunnel),
    ("cloudflared", "", "Cloudflare tunnel", Kind::Tunnel),
    ("claude", "", "Claude Code", Kind::Assistant),
    ("codex", "", "Codex", Kind::Assistant),
    ("opencode", "", "OpenCode", Kind::Assistant),
    ("opencode-cli", "", "OpenCode", Kind::Assistant),
    ("gemini", "", "Gemini", Kind::Assistant),
    ("aider", "", "Aider", Kind::Assistant),
    ("vim", "", "Vim", Kind::Editor),
    ("nvim", "", "Neovim", Kind::Editor),
    ("nano", "", "nano", Kind::Editor),
    ("emacs", "", "Emacs", Kind::Editor),
    ("less", "", "less", Kind::Editor),
    ("htop", "", "htop", Kind::Editor),
    ("btop", "", "btop", Kind::Editor),
    ("top", "", "top", Kind::Editor),
];

pub const SHELLS: &[&str] = &["zsh", "bash", "sh", "fish", "dash", "nu", "ksh", "tcsh"];

const RUNNERS: &[&str] = &[
    "node",
    "python",
    "python3",
    "ruby",
    "perl",
    "bun",
    "deno",
    "java",
    "uv",
    "uvx",
    "npx",
    "npm",
    "pnpm",
    "yarn",
    "tsx",
    "ts-node",
    "php",
    "env",
    "sudo",
    "time",
    "caffeinate",
];

const DULL: &[&str] = &[
    "index", "main", "server", "app", "cli", "start", "run", "bin",
];

/// The program name without its folder, version or leading dash.
pub fn program(command: &[String]) -> String {
    let first = command.first().map_or("", String::as_str);
    let base = base(first.trim_start_matches('-'));
    let is_python = base
        .strip_prefix("python")
        .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'));
    if is_python || base == "Python" {
        "python".into()
    } else {
        base
    }
}

fn base(s: &str) -> String {
    Path::new(s)
        .file_name()
        .map_or_else(|| s.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Some programs replace their arguments with one title, such as `npm run dev`. A Mac then lists
/// their environment as further arguments, which can hold secrets and is no part of the command.
pub fn split(command: &[String]) -> Vec<String> {
    let setting = |a: &String| {
        a.split_once('=')
            .is_some_and(|(n, _)| !n.is_empty() && !n.starts_with('-') && !n.contains([' ', '/']))
    };
    match command {
        [one, rest @ ..]
            if one.contains(' ')
                && !one.starts_with('/')
                && rest.iter().all(|r| r.trim().is_empty() || setting(r)) =>
        {
            one.split_whitespace().map(String::from).collect()
        }
        _ => command.iter().filter(|a| !a.is_empty()).cloned().collect(),
    }
}

/// Looks the command up in the list of programs termi knows.
pub fn lookup(command: &[String]) -> Option<(&'static str, Kind)> {
    let mut at = 0;
    // Step over `node`, `python -m` and the like to reach the real program.
    while at < command.len() && at < 5 {
        if at > 0 && command[at].starts_with('-') {
            at += 1;
            continue;
        }
        let name = program(&command[at..=at]);
        let stem = name
            .strip_suffix(".js")
            .or_else(|| name.strip_suffix(".mjs"))
            .unwrap_or(&name);
        let rest = &command[at + 1..];
        let hit = KNOWN
            .iter()
            .find(|k| k.0 == stem && (k.1.is_empty() || rest.iter().take(4).any(|a| a == k.1)));
        if let Some(k) = hit {
            return Some((k.2, k.3));
        }
        let runner = RUNNERS.contains(&stem);
        let word = matches!(stem, "run" | "exec" | "x") && at > 0;
        if !runner && !word {
            return None;
        }
        at += 1;
    }
    None
}

/// A name for a program that is not in the list.
/// The name and kind of a command, known or guessed.
pub fn describe(command: &[String], folder: Option<&Path>) -> (String, Kind) {
    lookup(command)
        .map(|k| (k.0.to_string(), k.1))
        .unwrap_or_else(|| guess(command, folder))
}

pub fn guess(command: &[String], folder: Option<&Path>) -> (String, Kind) {
    let name = program(command);
    // `node /opt/bin/pnpm dev` is really `pnpm dev`.
    if name == "node"
        && command
            .get(1)
            .is_some_and(|a| matches!(base(a).as_str(), "npm" | "pnpm" | "yarn"))
    {
        return guess(&command[1..], folder);
    }
    if !RUNNERS.contains(&name.as_str()) && !SHELLS.contains(&name.as_str()) {
        let kind = if name.is_empty() {
            Kind::Other
        } else {
            named_kind(&name)
        };
        return (name, kind);
    }
    if matches!(name.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
        let words: Vec<&str> = command[1..]
            .iter()
            .map(String::as_str)
            .filter(|a| !a.starts_with('-') && !a.contains(['=', '/', '@']))
            .take(2)
            .collect();
        if !words.is_empty() {
            return (format!("{name} {}", words.join(" ")), Kind::Script);
        }
    }
    let script = command[1..].iter().find(|a| {
        !a.starts_with('-') && !a.contains('=') && !matches!(a.as_str(), "run" | "exec" | "tool")
    });
    let Some(script) = script.filter(|s| !s.contains(char::is_whitespace)) else {
        return (name, Kind::Script);
    };
    let path = Path::new(script);
    let stem = path
        .file_stem()
        .map_or_else(|| script.clone(), |s| s.to_string_lossy().into_owned());
    if DULL.contains(&stem.as_str()) {
        let near = path
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .chain(folder)
            .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .find(|n| {
                !matches!(
                    n.as_str(),
                    "src" | "dist" | "bin" | "build" | "lib" | "." | ".."
                )
            });
        if let Some(near) = near {
            return (format!("{near} {stem}"), Kind::Script);
        }
    }
    (stem, Kind::Script)
}

fn named_kind(name: &str) -> Kind {
    let n = name.to_ascii_lowercase();
    if n.contains("server") || n.ends_with("httpd") {
        Kind::Server
    } else {
        Kind::Other
    }
}

/// A helper that an AI tool starts for itself.
pub fn is_tool_helper(command: &[String]) -> bool {
    command.iter().take(5).any(|a| {
        let a = base(a).to_ascii_lowercase();
        a == "mcp"
            || a.starts_with("mcp.")
            || a.contains("mcp-")
            || a.contains("-mcp")
            || a.contains("mcp_")
    })
}

/// Small helpers that shells and Git keep around. Nobody needs a card for them.
pub fn is_shell_helper(name: &str) -> bool {
    name.starts_with("gitstatusd") || matches!(name, "ssh-agent" | "gpg-agent" | "fsmonitor")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn knows_common_commands() {
        for (command, name, kind) in [
            (
                "node /x/node_modules/.bin/next dev",
                "Next.js",
                Kind::Server,
            ),
            ("npm run dev", "", Kind::Script),
            ("npm exec vite", "Vite", Kind::Server),
            (
                "/usr/bin/python3.12 -m http.server 8000",
                "File server",
                Kind::Server,
            ),
            ("python manage.py runserver", "Django", Kind::Server),
            ("npm install left-pad", "npm install", Kind::Install),
            ("cargo build --release", "Cargo build", Kind::Build),
            ("docker compose build", "Docker build", Kind::Build),
            ("docker compose pull", "Docker download", Kind::Download),
            ("docker compose up", "Docker Compose", Kind::Watcher),
            ("/opt/homebrew/bin/ollama serve", "Ollama", Kind::Server),
        ] {
            let got = lookup(&words(command));
            if name.is_empty() {
                assert_eq!(got, None, "{command}");
            } else {
                assert_eq!(got, Some((name, kind)), "{command}");
            }
        }
    }

    #[test]
    fn guesses_useful_names() {
        let guess = |s: &str| guess(&words(s), Some(Path::new("/code/shop"))).0;
        assert_eq!(guess("node /code/shop/worker.js"), "worker");
        assert_eq!(guess("node dist/main.js"), "shop main");
        assert_eq!(guess("node /code/api/dist/main.js"), "api main");
        assert_eq!(guess("npm run dev"), "npm run dev");
        assert_eq!(
            guess("node /opt/bin/pnpm --filter @a/b start"),
            "pnpm start"
        );
        assert_eq!(guess("/opt/x/thing --flag"), "thing");
        assert_eq!(guess("python -c print(1)"), "print(1)".to_string());
    }

    #[test]
    fn a_title_in_one_argument_is_split() {
        let one = vec!["npm run dev".to_string(), String::new()];
        assert_eq!(split(&one), words("npm run dev"));
    }

    #[test]
    fn a_title_is_read_without_the_environment() {
        let of = |all: &[&str]| split(&all.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        let npm = ["npm install left  ", "", "SECRET=a b", "npm_config_x=1"];
        assert_eq!(of(&npm), ["npm", "install", "left"]);
        assert_eq!(of(&["make", "CC=gcc"]), ["make", "CC=gcc"]);
        assert_eq!(of(&["my tool", "file"]), ["my tool", "file"]);
    }
}
