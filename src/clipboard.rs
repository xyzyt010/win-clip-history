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
    if on_wayland() {
        return run_set(&["wl-copy"], text);
    }
    let mut ok = false;
    if let Ok(mut cb) = arboard::Clipboard::new() {
        ok = cb.set_text(text.to_string()).is_ok();
    }
    if !ok {
        ok = run_set(&["xclip", "-selection", "clipboard", "-i"], text)
            || run_set(&["xsel", "--clipboard", "--input"], text);
    }
    if ok {
        // Mirror into the PRIMARY selection too (best effort): xterm's
        // Shift+Insert paste reads PRIMARY, not CLIPBOARD, and
        // middle-click paste uses PRIMARY everywhere on X11.
        let _ = run_set(&["xclip", "-selection", "primary", "-i"], text)
            || run_set(&["xsel", "--primary", "--input"], text);
    }
    ok
}

/// How `inject_text` delivers the selected entry to the focused app.
#[derive(Debug, PartialEq, Eq)]
enum PasteMethod {
    /// Instant paste chord first (clipboard is already set by the caller),
    /// character typing only if the chord path fails.
    Auto,
    /// Paste chord only.
    Chord,
    /// Character-by-character typing only (original behaviour).
    Type,
}

fn parse_paste_method(v: Option<String>) -> PasteMethod {
    match v.unwrap_or_default().to_ascii_lowercase().as_str() {
        "chord" => PasteMethod::Chord,
        "type" => PasteMethod::Type,
        _ => PasteMethod::Auto,
    }
}

/// Which paste chord the focused application expects.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum PasteChord {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
}

impl PasteChord {
    fn key(self) -> &'static str {
        match self {
            PasteChord::CtrlV => "ctrl+v",
            PasteChord::CtrlShiftV => "ctrl+shift+v",
            PasteChord::ShiftInsert => "shift+Insert",
        }
    }
}

/// Map a focused window's WM_CLASS (lowercased inside) to its paste chord:
/// terminals reserve Ctrl+V (quoted-insert in shells), so they use
/// Ctrl+Shift+V; xterm's documented paste is Shift+Insert; everything
/// else uses the universal Ctrl+V. Unknown/empty classes get Ctrl+V.
fn classify_paste_chord(class: &str) -> PasteChord {
    let c = class.trim().to_ascii_lowercase();
    if c == "xterm" || c == "uxterm" {
        return PasteChord::ShiftInsert;
    }
    const TERMINALS: &[&str] = &[
        "kitty",
        "gnome-terminal",
        "xfce4-terminal",
        "alacritty",
        "konsole",
        "wezterm",
        "ghostty",
        "tilix",
        "terminator",
        "ptyxis",
        "gnome-console",
        "kgx",
        "cool-retro-term",
    ];
    if c == "foot" || TERMINALS.iter().any(|t| c.contains(t)) {
        return PasteChord::CtrlShiftV;
    }
    PasteChord::CtrlV
}

/// Paste chord for the currently focused window. On X11 the class is
/// queried after the panel hides (focus has settled back on the target
/// app by then — see `spawn_inject` in main.rs). Wayland has no generic
/// active-window query, so it defaults to Ctrl+V.
/// WM_CLASS of the currently focused window, via XGetInputFocus
/// (`xdotool getwindowfocus`) + `xprop -id <id> WM_CLASS`. This needs
/// no window manager / EWMH support, unlike `getactivewindow`.
/// Returns the last quoted string (`"instance", "Class"` -> `Class`).
fn focused_window_class() -> Option<String> {
    let id = run_get(&["xdotool", "getwindowfocus"])?;
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let out = run_get(&["xprop", "-id", id, "WM_CLASS"])?;
    out.rsplit('"')
        .nth(1)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// Focused-window class captured just before the panel shows (when
/// focus still belongs to the user's app). Post-hide detection alone
/// is racy: WM-less sessions may not restore focus at all.
static FOCUS_CLASS_CACHE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Remember the currently focused window's class. Called from
/// `show_ui` before the panel takes focus.
pub fn remember_focused_class() {
    if on_wayland() {
        return;
    }
    if let Some(class) = focused_window_class() {
        if !class.to_ascii_lowercase().contains("win-clip") {
            *FOCUS_CLASS_CACHE.lock().unwrap() = Some(class);
        }
    }
}

fn focused_paste_chord() -> PasteChord {
    if on_wayland() {
        return PasteChord::CtrlV;
    }
    if let Some(class) = FOCUS_CLASS_CACHE.lock().unwrap().clone() {
        return classify_paste_chord(&class);
    }
    // The panel may still be the focused window for a moment after it
    // hides; wait until focus has settled on a non-panel window
    // before classifying it.
    for _ in 0..6 {
        if let Some(class) = focused_window_class() {
            if !class.to_ascii_lowercase().contains("win-clip") {
                return classify_paste_chord(&class);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    PasteChord::CtrlV
}

/// Send ONE paste chord (instant, whole clipboard in a single paste
/// operation by the receiving app) via the first tool that succeeds.
/// ydotool sends real kernel keycodes via /dev/uinput and works on both
/// X11 and Wayland (including GNOME, where wtype's virtual-keyboard
/// protocol is unavailable), so it goes first everywhere; wtype and
/// xdotool are fallbacks. Chord syntax is the symbolic form
/// (`ctrl+shift+v`) accepted by the ydotool 0.1.x shipped on Ubuntu 24.04.
fn send_paste_chord(tools: &[&str]) -> bool {
    let chord = focused_paste_chord();
    for tool in tools {
        let ok = match *tool {
            "ydotool" => run_cmd(&["ydotool", "key", "--delay", "0", chord.key()]),
            "wtype" => match chord {
                PasteChord::CtrlV => run_cmd(&["wtype", "-M", "ctrl", "-k", "v", "-m", "ctrl"]),
                PasteChord::CtrlShiftV => run_cmd(&[
                    "wtype", "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl",
                ]),
                PasteChord::ShiftInsert => {
                    run_cmd(&["wtype", "-M", "shift", "-k", "Insert", "-m", "shift"])
                }
            },
            _ => run_cmd(&["xdotool", "key", "--clearmodifiers", chord.key()]),
        };
        if ok {
            eprintln!(
                "win-clip-history: pasted instantly via {tool} ({})",
                chord.key()
            );
            return true;
        }
    }
    false
}

/// Deliver `text` (already on the clipboard) into the currently focused
/// application. Default (`auto`): one instant paste chord, falling back
/// to character-by-character typing (`ydotool type`/`xdotool type`/
/// `wtype -`) only if every chord attempt fails — typing works in the
/// rare places a paste chord does nothing, just slower for large text.
/// Force with `WIN_CLIP_PASTE_METHOD=chord|type|auto`.
/// `WIN_CLIP_INJECT_TOOL` forces a single backend tool for both paths.
/// The panel is hidden before this runs (see `main.rs`), so input lands
/// in the app the user was working in.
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
    let method = parse_paste_method(std::env::var("WIN_CLIP_PASTE_METHOD").ok());
    if method != PasteMethod::Type && send_paste_chord(&tools) {
        return true;
    }
    if method == PasteMethod::Chord {
        return false;
    }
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
/// ydotool (kernel /dev/uinput) first everywhere: it works on X11 and
/// on Wayland compositors that lack the virtual-keyboard protocol
/// wtype needs (GNOME/Mutter). wtype is wlroots-only; xdotool last.
fn inject_tool_order(wayland: bool) -> Vec<&'static str> {
    if wayland {
        vec!["ydotool", "wtype", "xdotool"]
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

/// Run a command with no stdin, returning whether it exited successfully.
fn run_cmd(cmd: &[&str]) -> bool {
    Command::new(cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injection_order_prefers_native_wayland_then_lowest_level() {
        assert_eq!(
            inject_tool_order(true),
            vec!["ydotool", "wtype", "xdotool"]
        );
        assert_eq!(inject_tool_order(false), vec!["ydotool", "xdotool"]);
    }

    #[test]
    fn paste_chord_classification() {
        assert_eq!(classify_paste_chord("kitty"), PasteChord::CtrlShiftV);
        assert_eq!(classify_paste_chord("Gnome-terminal"), PasteChord::CtrlShiftV);
        assert_eq!(classify_paste_chord("Xfce4-terminal"), PasteChord::CtrlShiftV);
        assert_eq!(classify_paste_chord("Alacritty"), PasteChord::CtrlShiftV);
        assert_eq!(classify_paste_chord("foot"), PasteChord::CtrlShiftV);
        assert_eq!(classify_paste_chord("XTerm"), PasteChord::ShiftInsert);
        assert_eq!(classify_paste_chord("UXTerm"), PasteChord::ShiftInsert);
        assert_eq!(classify_paste_chord("firefox"), PasteChord::CtrlV);
        assert_eq!(classify_paste_chord(""), PasteChord::CtrlV);
        assert_eq!(classify_paste_chord("code"), PasteChord::CtrlV);
    }

    #[test]
    fn paste_method_parsing() {
        assert_eq!(parse_paste_method(None), PasteMethod::Auto);
        assert_eq!(parse_paste_method(Some("chord".into())), PasteMethod::Chord);
        assert_eq!(parse_paste_method(Some("TYPE".into())), PasteMethod::Type);
        assert_eq!(parse_paste_method(Some("bogus".into())), PasteMethod::Auto);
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
