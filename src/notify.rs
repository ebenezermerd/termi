//! Messages from the system about jobs that need the user.

use crate::config::Config;
use std::{
    process::{Command, Stdio},
    thread,
};

/// Shows a message, if the user wants them. Texts are handed over as they are, never as code.
pub fn tell(title: String, text: String) {
    if !Config::load().is_ok_and(|c| c.notify) {
        return;
    }
    let mut c = if cfg!(target_os = "macos") {
        let mut c = Command::new("osascript");
        c.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            "--",
        ]);
        c
    } else {
        let mut c = Command::new("notify-send");
        c.arg("--");
        c
    };
    c.args([title, text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = c.spawn() {
        thread::spawn(move || child.wait());
    }
}
