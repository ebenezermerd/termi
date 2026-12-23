# termi design

## Why

A terminal can run a dozen things at once and show them only as text. Servers get forgotten, downloads started by an AI tool land in unknown folders, and finding out what is going on means remembering commands. termi shows every running job as a drawing a person can read at a glance.

## Goals

1. Show what is running, which project it belongs to, who started it and where its files are, without typing a command.
2. Pick a fitting drawing for each kind of process, and let the user swap it with one key.
3. Stay light enough to leave open all day.
4. Never guess. If a total is unknown, the drawing says so.

## Not goals

* Replacing a process monitor for the whole system.
* Sending anything over the network. termi has no telemetry.
* Managing services in production.

## What termi can and cannot see

| Started with `termi run` | Already running |
|---|---|
| Output, progress, steps, questions, exit code, how long it took | CPU, memory, folder, ports, parent process, how long it has run |

Containers are the exception. Docker keeps their output and health, so termi reads both from Docker's local socket. It does not use the `docker` command.

An operating system does not let one program read the past output of another. That is why progress needs `termi run`, or output that goes to a file.

## Output that goes to a file

The system says which files a program has open, and under which number. When its messages (number 2) go to a file, termi reads what is added to that file. Claude Code does this for each command it runs, so its progress is known without starting it in another way and without changing what the user allows.

* A file that is older than the program holds words of others, so reading begins at its end.
* What a new file held at the first look may be the end of the command before. It is shown under Log, and its numbers are not used.
* A file with two writers is left alone, also after one of them has ended.
* A file with only the normal output (number 1) is never read. It may be a picture or a copy of a database.
* When only the messages are there, they are used once they say how far it is.
* Nothing that is read this way is stored.
* Only the screen reads these files. The Mac app and the watching in the background do not, because a Mac would ask the user first.

## Approaches considered

| | Gives | Costs |
|---|---|---|
| **Rust for the terminal, Swift for the Mac app (chosen)** | One small binary, no garbage collector, native Mac settings | Slower to write |
| Go for the terminal, Swift for the Mac app | One binary, quicker to write | More memory, harder access to Mac process details |
| TypeScript for both | Most contributors, one language | Needs a runtime, heaviest to leave running |

Rust and Swift was chosen because termi redraws constantly and stays open all day.

## Parts

* **`termi`** is the screen. It reads the process table, the jobs folder and the settings file.
* **`termi run <command>`** starts a command, passes everything through unchanged and records its progress.
* **The jobs folder** (`~/.local/state/termi/jobs`) holds one file for each job. Only the user can read it, because output can contain secrets.
* **The settings file** (`~/.config/termi/config.toml`) is plain text. The Mac app edits this same file. `termi set` changes one setting and keeps those it does not know. The app never writes the file itself: it asks the `termi` inside it. The picture next to the settings is also drawn by `termi preview`, so the window cannot show something that the terminal does not do.

## Drawing

Drawings are made of braille dots, two wide and four high in each character cell. Each dot has one of four levels: background, quiet, normal and accent. A cell has one colour, so the highest level in it wins.

The accent means one of three things: it is happening now, it failed, or it needs you. It is violet unless changed. States are also shown by shape and word, never by colour alone.

A job can earn a special drawing through what it prints: parts that move together, a measurement that repeats, a count of results, or a number that is waiting. The words must match a known shape, and a waiting count is dropped when it gets old. When a drawing has to squeeze many results into one star, a single bad one is still marked.

## The board

Up to four programs keep their own place, with their own drawing. A place belongs to a program by its name and project and not by its process number, so it survives a restart. When the program is not running, the place says so.

## Messages

Messages are off unless the user turns them on. `termi run` then tells the system when its job fails or asks something, once for each question. Stopping a job is not a failure.

## Answering a question

`termi run` keeps a copy of the command's screen in memory, and reads the question and its choices from it. An answer reaches it through a socket in the jobs folder, which only the user can open.

An answer names the question it belongs to, so a late one is refused. For a menu, termi presses the arrow keys, checks that the menu points at the right choice, and only then presses Return. Passwords and codes are never taken: they are recognised by their words and by typing being hidden.

## Finding where files landed

Many commands never say where they saved something. termi combines three hints: the command's arguments, its output, and the files that the command and its helpers are seen writing. The system identifies a file by a number that stays the same when it is renamed, so a download that gets its real name at the end is still found. A place is only shown when it exists and changed after the command started.

## Stopping a process

termi asks first and names what will stop. The user can turn that question off for a single program that stops politely. Forcing one, or stopping a whole family, always asks. It sends a polite stop signal, only to processes owned by the user, and only after checking that the process number still belongs to the same process.

## What AI tools run

termi listens to the hooks of Claude Code that run after a command, and asks for them to run in the background. It does not wrap the commands of an AI tool in `termi run`: that would change what the user is asked to allow. The line is taken apart to find the download or install in it, and a line that needs a real shell to be understood is left alone. A result is only shown when the result of the whole line proves it.

The plugin in `plugins/claude-code` also listens before a command runs. That is not proof that it will run, because the user may refuse. So a note never makes a card. It only adds words to a program that termi sees, when the shell above that program runs exactly the command of the note, below the same Claude Code.

Claude Code has no hook for the end of a command in the background. It lists the ones that still run each time it stops to answer, so one that is no longer listed has ended. When a session closes, termi looks for itself which of them are gone.

The hooks run in the background, print nothing and always succeed, also when termi is missing or too old to know them.

## Watching in the background

A loop that the system starts at login looks at the running programs every five seconds. It keeps how busy each one was, without names or commands, and a record of each download and install that ended. It takes about one percent of one core.

It is not started by a terminal, so a Mac would ask the user before it may open their folders. It therefore opens none. It notes which files a program was writing, as the system describes them, and the screen finds out later where they are now. How a program ended is only told to the one that started it, so these records say "Ended" and never "Done". When Claude Code or `termi run` noted the same command, theirs is shown.

The loop ends when termi is removed, and starts again as the new one when termi is replaced. Containers are left out, because asking Docker all day would keep it from resting.

## Order of work

1. The terminal screen with real processes, `termi run`, and the core drawings (done).
2. Answering a question from inside termi (done), showing where finished files landed (done), and a first run screen (done).
3. The remaining drawings and states, families of processes, and the star map for hundreds of processes (done).
4. A board of your own, and the Mac app for settings (done).
5. Remembering what Claude Code downloads and installs, as a choice that is off at first (done). Other AI tools.
6. Watching in the background, so that there is history from before termi was opened, also as a choice that is off at first (done).
