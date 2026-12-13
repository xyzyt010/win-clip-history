use std::io::Write;
use std::process::{Command, Stdio};

/// Read current clipboard text.
///
/// Path selection keeps the app working across major distros and both
/// display servers:
/// - Wayland (`WAYLAND_DISPLAY` set): `wl-paste` from wl-clipboard first
///   (works on wlroots compositors such as Hyprland/sway).
/// - `arboard` (pure-Rust X11 via x11rb, works on X11 sessions).
/// - External fallbacks `xclip`, then `xsel`, whichever is installed.
pub fn get_text() -> Option<String> {
    if on_wayland() {
        if let Some(text) = run_get(&["wl-paste", "--no-newline"]) {
            return Some(text);
        }
    }
    if let Ok(mut cb) = arboard::Clipboard::new() {
        if let Ok(text) = cb.get_text() {
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    if let Some(text) = run_get(&["xclip", "-selection", "clipboard", "-o"]) {
        return Some(text);
    }
    if let Some(text) = run_get(&["xsel", "--clipboard", "--output"]) {
        return Some(text);
    }
    None
}

/// Write `text` to the clipboard so it is pasteable with Ctrl+V.
///
/// Wayland: `wl-copy` (forks and holds the selection). X11: `arboard`,
/// falling back to `xclip`/`xsel` subprocesses (which fork and own the
/// selection), whichever is installed.
pub fn set_text(text: &str) -> bool {
    if on_wayland() && run_set(&["wl-copy"], text) {
        return true;
    }
    if let Ok(mut cb) = arboard::Clipboard::new() {
        if cb.set_text(text.to_string()).is_ok() {
            return true;
        }
    }
    if run_set(&["xclip", "-selection", "clipboard", "-i"], text) {
        return true;
    }
    run_set(&["xsel", "--clipboard", "--input"], text)
}

fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

fn run_get(cmd: &[&str]) -> Option<String> {
    let out = Command::new(cmd[0]).args(&cmd[1..]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn run_set(cmd: &[&str], text: &str) -> bool {
    let mut child = match Command::new(cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    if let Some(stdin) = child.stdin.as_mut() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}
