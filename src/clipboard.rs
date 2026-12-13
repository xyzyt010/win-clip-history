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

/// Type `text` into the currently focused application at the lowest
/// level available, as if the user typed it:
///
/// - Wayland: `wtype` (virtual-keyboard protocol) first, then `ydotool`.
/// - X11: `ydotool` (kernel uinput — the lowest level, works on both
///   display servers) first, then `xdotool type` (XTEST) as fallback.
///
/// The panel is hidden before this runs (see `main.rs`), so the
/// keystrokes land in the app the user was working in.
pub fn inject_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let delay = typing_delay_ms(text).to_string();
    // WIN_CLIP_INJECT_TOOL forces one tool (wtype|ydotool|xdotool) — used
    // by tests in virtual displays where only the display-targeted tool
    // is safe, and available to users who prefer a specific backend.
    let forced = std::env::var("WIN_CLIP_INJECT_TOOL")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let tools: Vec<&'static str> =
        match forced.as_str() {
            "wtype" => vec!["wtype"],
            "ydotool" => vec!["ydotool"],
            "xdotool" => vec!["xdotool"],
            _ => inject_tool_order(on_wayland()),
        };
    for tool in tools {
        let ok = match tool {
            "wtype" => run_set(&["wtype", "-"], text),
            "ydotool" => run_set(
                &["ydotool", "type", "--key-delay", &delay, "--file", "-"],
                text,
            ),
            _ => run_set(
                &[
                    "xdotool",
                    "type",
                    "--clearmodifiers",
                    "--delay",
                    &delay,
                    "--file",
                    "-",
                ],
                text,
            ),
        };
        if ok {
            return true;
        }
    }
    false
}

/// Injection tool preference order for the current display server.
fn inject_tool_order(wayland: bool) -> Vec<&'static str> {
    if wayland {
        vec!["wtype", "ydotool", "xdotool"]
    } else {
        vec!["ydotool", "xdotool"]
    }
}

/// Milliseconds between keystrokes when injecting: short entries type
/// at a human-paced rate, long ones faster so they don't take minutes.
fn typing_delay_ms(text: &str) -> u32 {
    let n = text.chars().count();
    if n <= 300 {
        5
    } else if n <= 2000 {
        2
    } else {
        0
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injection_order_prefers_native_wayland_then_lowest_level() {
        assert_eq!(
            inject_tool_order(true),
            vec!["wtype", "ydotool", "xdotool"]
        );
        assert_eq!(inject_tool_order(false), vec!["ydotool", "xdotool"]);
    }

    #[test]
    fn typing_delay_scales_with_length() {
        assert_eq!(typing_delay_ms("hello"), 5);
        assert_eq!(typing_delay_ms(&"x".repeat(1000)), 2);
        assert_eq!(typing_delay_ms(&"x".repeat(5000)), 0);
    }

    #[test]
    fn empty_text_is_never_injected() {
        assert!(!inject_text(""));
    }
}
