# termi

See everything running in your terminal as drawings, not text.

![The termi screen with eight running jobs, each shown as a drawing made of dots](docs/screen.png)

termi finds your servers, builds, downloads and scripts, groups them by project, and gives each one a drawing that fits. You do not type commands to find out what is going on. It works for anything you start, and for anything an AI tool starts for you.

> termi is at an early stage. It runs on macOS and is built for Linux too. The plan is in [docs/design.md](docs/design.md).

## Install

You need [Rust](https://rustup.rs) 1.88 or newer.

```bash
cargo install --git https://github.com/ebenezermerd/termi
```

## Use

Open the screen:

```bash
termi
```

Everything you have running is already there. What Claude Code runs often shows how far it is as well. To see that for a job of your own, start it with `termi run`:

```bash
termi run npm install
```

The command behaves as it always does. termi passes its output, your typing and its exit code through unchanged.

| Key | What it does |
|---|---|
| Arrows, Enter or a click | Choose and open |
| `/` | Find by name, port or project |
| `m` | Show the map of all programs |
| `b` | Show your board |
| `p` | Put it on your board, or take it off |
| `f` | Show what belongs together with it |
| `v` | Change the drawing. termi remembers it for that kind of process |
| `s` | Stop it. termi asks first, unless you turned that off |
| `1` to `9` | Answer a question it asks. `Enter` lets you type an answer, `d` leaves its default |
| `o` | Show the file it saved, or open its folder |
| `w` | Open its address in the browser |
| `a` | Back to everything |
| `q` | Quit |

## What termi can see

* **Started with `termi run`:** output, progress, questions, errors and how long it took.
* **Where files went:** a download or a script started with `termi run` says what it saved and where, even when the command itself does not. For downloads that were already running, termi shows the folder they write to.
* **Output that goes to a file:** progress, the latest lines and what they say, for programs that already run. Claude Code saves what its commands print, and so does `command > file 2>&1`. termi reads the file and changes nothing. Many programs print no progress when their output goes to a file, and then there is none to show.
* **Already running:** CPU, memory, folder, ports, who started it and for how long.
* **Docker containers:** CPU, memory, ports, health, output, and whether one keeps restarting. Tested with OrbStack. Docker Desktop, Colima and Podman offer the same socket and should work too.


When output goes only to another window or to another program, as in `npm test | tail`, nobody else can read it. Then progress needs `termi run`. The same is true for helpers that hold back what a command prints until it is done, such as rtk. When two programs write to one file, termi shows neither, because it cannot tell whose words they are. When a job gives no total, the drawing says so and does not guess.

### Drawings that follow what a job says

When termi can read the output, some jobs get a drawing of their own:

* **Columns** for parts that move side by side, such as the layers of a Docker image.
* **Ridges** for a number that should rise or fall, such as the loss of a model in training.
* **Stars** for the results of tests and checks. Coloured stars need fixing.
* **Queue** for a worker that says how many are waiting.
* **Ripple** for a watcher. Each ring is one time it had work.
* **Screen** for a program that fills its window, such as an editor. termi keeps a copy of that screen, readable only by you, until the program closes.

Connections such as `ssh` are drawn as a **Tunnel**.

### Many programs at once

Press `m` for the **map**. Each group of stars is a project and each star is one program. Four filters mark what is worth a look, busy, forgotten or open to other devices.

Open a card and press `f` for its **family**: the programs of the same project, or all that an AI tool started. Lines show who is connected to whom right now, and which ones would notice if one stopped. `s` stops the whole family, after it has named each one and you confirm. Editors stay open. Containers you stopped can be started again with `u`, each after what it needs.

Connections inside Docker cannot be seen, so there termi shows what the project file says is needed.

A terminal without dots or colour gets a plain list.

### Your own board

Open a program and press `p` to put it on your **board**. Up to four fit, and each keeps its place, also after a restart of the program. `v` changes the drawing in that place only. With `start = "board"`, termi opens there.

### Jobs that start by themselves

termi reads your `crontab`, the launchd agents in `~/Library/LaunchAgents` on a Mac and your systemd timers on Linux, and shows when each one runs next. It never changes a schedule.

Put `termi run` in front of the command in the schedule, and termi also shows how the last 14 runs went and which ones did not start. Misses are counted from the day termi first saw the schedule.

### What Claude Code downloads and installs

termi shows what an AI tool runs while it runs. To also see where a download or an install went after it ended, turn this on:

```bash
termi follow claude on
```

It adds two entries under `hooks` in the settings of Claude Code, which then tells termi how each command ended. termi only listens: it cannot change, slow down or allow a command. It keeps notes of downloads and installs only, and of nothing else: a `curl` that only looks at an answer is not one of them. `termi follow claude off` removes the two entries again.

A command that Claude Code puts in the background is shown while it runs, but not after. When an install was one of several commands in a line, such as `npm install | tail`, termi says that it ended and not how it went.

### The plugin for Claude Code

The plugin tells termi more than `termi follow` does, and needs no other setting:

```bash
claude plugin marketplace add ebenezermerd/termi
claude plugin install termi@termi
```

* **What a command is for:** the card says it in the words of Claude Code, such as "Run the tests". You can search for them too.
* **How it ended:** whatever ran for ten seconds or longer leaves a card, not only downloads and installs. When the line does not prove the result, the card says "Ended".
* **Commands in the background:** they leave a card as well. The card says that they ended, and not how it went or exactly when. One that runs on after its session has closed may leave no card.

It only listens, like `termi follow`. A command that you refuse never gets a card. termi keeps the description of each command until the command or its session ends, or for a week when Claude Code was cut short, and of the command itself only a number that stands for it. A command in the background is kept as it is, without what looks like a password, until it has ended. The cards hold recent output and go like all others.

Use either the plugin or `termi follow claude on`. When the plugin is on, `termi follow claude on` says so and changes nothing. `claude plugin uninstall termi@termi` removes the plugin.

### Watching while termi is closed

termi normally looks only while it is open. To let it keep watching, turn this on:

```bash
termi watch on
```

Then, when you open termi:

* Downloads and installs that ended while you were away are still there for a day, with the place of their files when termi can tell. This works for any program and any AI tool, up to the latest 20.
* The drawings already show the last four minutes of each program.

It adds a small background item that your system starts when you log in: a launchd agent on a Mac, a systemd user unit on Linux. A Mac tells you that it was added, and lists it in System Settings under Login Items. `termi watch off` stops it and removes it again.

It looks every five seconds, so something shorter can be missed. It only sees programs from outside, so it says how long a download ran and what it wrote, but not whether it worked. It does not look at containers, and it notes no other commands than downloads and installs. Passwords in a command are left out where termi recognises them.

### Programs that termi does not know

termi says so and does not guess. Pick a drawing in its card, and termi uses that one for this program from now on. The choice is kept under `[taught]` in the settings file.

### What the words on a card mean

* **Starting:** a server that has no port yet, during its first minute.
* **Trying again:** it said when its next try is, and termi counts down.
* **Blocked:** it could not start because its port was taken. termi names the program that has it.
* **Has warnings:** it worked, and it printed warnings.
* **Forced to stop:** something killed it. The computer does this when memory runs out.
* **Ended:** nothing says how it went, because it ran together with other commands or was only seen from outside.
* **Scheduled:** it is not running now and starts by itself later.
* **Forgotten?:** it has run for three days or more and has hardly used the processor.

When a command started with `termi run` asks something, you can answer it from termi. Answers are typed into the command for you. termi never takes passwords or codes: those stay in the command's own window.

Nothing leaves your computer. Records of jobs hold their recent output, stay in `~/.local/state/termi`, can be read only by you, and are removed after a day, the next time you open termi or use `termi run`.

## Settings

`~/.config/termi/config.toml`, read again whenever it changes:

```toml
accent = "violet"      # violet, ember, amber, rose, ice or lime
background = "black"   # black or paper
dots = "braille"       # braille, bold to read it from far away, or plain for older terminals
questions = "colour"    # colour fills the window when something asks you, calm does not
movement = true        # false holds every drawing still
celebrate = true       # the dots burst when a job is done
confirm = true         # false stops a program at once. Forcing one always asks
notify = false         # true sends a system message when a job from `termi run` fails or asks
start = "everything"   # everything or board

[show]
docker = true          # Docker containers
ended = true           # jobs that finished or failed
system = false         # parts of the system that use a port

[board]
layout = "four"        # one, side, stacked or four
```

`termi set` changes one of them from a script or the command line:

```bash
termi set show docker false
```

termi also respects `NO_COLOR`.

### The Mac app

A window for the same settings, with a live picture of what each one does. It needs macOS 14 or later, and changes show in an open terminal at once.

```bash
git clone https://github.com/ebenezermerd/termi && cd termi
mac/build.sh
open "mac/build/termi settings.app"
```

It is built with Rust and Apple's command line tools (`xcode-select --install`). Xcode is not needed. Move it to your Applications folder to keep it.

## Contributing

Ideas, bug reports and code are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
