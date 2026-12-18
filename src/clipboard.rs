use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageData, ClientMessageEvent, ConfigureWindowAux,
    ConnectionExt as XprotoExt, EventMask, InputFocus, MapState, StackMode, Window as XWindow,
    KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as XtestExt;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

const XK_CONTROL_L: u32 = 0xffe3;
const XK_SHIFT_L: u32 = 0xffe1;
const XK_V: u32 = 0x0076;
const XK_INSERT: u32 = 0xff63;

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
    if let Some(text) = get_x11_clipboard() {
        if !text.is_empty() {
            return Some(text);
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

/// Long-lived arboard clipboard for *reading* in the watcher thread, so a
/// slow selection request there can never block the UI thread's clipboard
/// write path (which uses its own instance below).
fn get_x11_clipboard() -> Option<String> {
    static READER: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    let cell = READER.get_or_init(|| Mutex::new(arboard::Clipboard::new().ok()));
    let mut guard = cell.lock().ok()?;
    if guard.is_none() {
        *guard = arboard::Clipboard::new().ok();
    }
    guard.as_mut()?.get_text().ok()
}

/// Write `text` to the CLIPBOARD selection synchronously.
///
/// On X11 the arboard instance is kept alive for the lifetime of the
/// daemon so it keeps serving the selection after this function returns
/// (pasting happens immediately afterwards, so the data must be available
/// without any hand-over delay). PRIMARY is mirrored for middle-click and
/// xterm Shift+Insert: synchronously only for xterm (which pastes from
/// PRIMARY), otherwise in a background worker so it adds zero latency.
pub fn set_text(text: &str) -> bool {
    if on_wayland() {
        return run_set(&["wl-copy"], text);
    }
    let ok = set_x11_clipboard(text);
    if ok {
        let chord = FOCUS_TARGET
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|t| classify_paste_chord(&t.class)))
            .unwrap_or(PasteChord::CtrlV);
        if chord == PasteChord::ShiftInsert {
            let _ = mirror_primary(text);
        } else {
            queue_primary_mirror(text.to_string());
        }
    }
    ok
}

fn set_x11_clipboard(text: &str) -> bool {
    static WRITER: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    let cell = WRITER.get_or_init(|| Mutex::new(arboard::Clipboard::new().ok()));
    let Ok(mut guard) = cell.lock() else {
        return false;
    };
    if guard.is_none() {
        *guard = arboard::Clipboard::new().ok();
    }
    if let Some(cb) = guard.as_mut() {
        if cb.set_text(text.to_string()).is_ok() {
            return true;
        }
    }
    // Fallback if arboard could not connect: xclip/xsel own the selection.
    run_set(&["xclip", "-selection", "clipboard", "-i"], text)
        || run_set(&["xsel", "--clipboard", "--input"], text)
}

fn mirror_primary(text: &str) -> bool {
    run_set(&["xclip", "-selection", "primary", "-i"], text)
        || run_set(&["xsel", "--primary", "--input"], text)
}

fn queue_primary_mirror(text: String) {
    static TX: OnceLock<mpsc::Sender<String>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        let _ = std::thread::Builder::new()
            .name("primary-mirror".into())
            .spawn(move || {
                while let Ok(t) = rx.recv() {
                    let _ = mirror_primary(&t);
                }
            });
        tx
    });
    let _ = tx.send(text);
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

// ---------------------------------------------------------------------------
// Direct X11 focus + XTEST injection (zero subprocesses, sub-millisecond)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct FocusTarget {
    window: XWindow,
    class: String,
}

/// Focused window + WM_CLASS captured just before the panel shows (while
/// focus still belongs to the user's app), used to pick the paste chord
/// and to restore focus deterministically after the panel hides.
static FOCUS_TARGET: Mutex<Option<FocusTarget>> = Mutex::new(None);

struct X11Helper {
    conn: RustConnection,
    root: XWindow,
    key_ctrl: u8,
    key_shift: u8,
    key_v: u8,
    key_insert: u8,
}

impl X11Helper {
    fn connect() -> Option<Self> {
        let (conn, screen_num) = RustConnection::connect(None).ok()?;
        let root = conn.setup().roots.get(screen_num)?.root;
        let key_ctrl = find_keycode(&conn, XK_CONTROL_L)?;
        let key_shift = find_keycode(&conn, XK_SHIFT_L)?;
        let key_v = find_keycode(&conn, XK_V)?;
        let key_insert = find_keycode(&conn, XK_INSERT)?;
        Some(X11Helper {
            conn,
            root,
            key_ctrl,
            key_shift,
            key_v,
            key_insert,
        })
    }

    /// XGetInputFocus + WM_CLASS, walking up the tree if the focus window
    /// is a child. Needs no window manager / EWMH support.
    fn focus_snapshot(&self) -> Option<(XWindow, String)> {
        let reply = self.conn.get_input_focus().ok()?.reply().ok()?;
        let focus = reply.focus;
        if focus <= 1 {
            return None; // None / PointerRoot
        }
        let mut cur = focus;
        let mut class = String::new();
        for _ in 0..16 {
            if let Ok(cookie) =
                self.conn
                    .get_property(false, cur, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 1024)
            {
                if let Ok(prop) = cookie.reply() {
                    if prop.format == 8 && !prop.value.is_empty() {
                        let mut parts = prop
                            .value
                            .split(|&b| b == 0)
                            .filter(|s| !s.is_empty())
                            .map(|s| String::from_utf8_lossy(s).into_owned());
                        let first = parts.next();
                        if let Some(cls) = parts.next().or(first) {
                            class = cls;
                            break;
                        }
                    }
                }
            }
            if cur == self.root {
                break;
            }
            let Some(parent) = self
                .conn
                .query_tree(cur)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|t| t.parent)
            else {
                break;
            };
            if parent == 0 || parent == cur {
                break;
            }
            cur = parent;
        }
        Some((focus, class))
    }

    /// Absolute pointer position on the root window (for dragging the
    /// panel: the window position follows the pointer 1:1).
    fn pointer_position(&self) -> Option<(i32, i32)> {
        let reply = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((reply.root_x as i32, reply.root_y as i32))
    }

    fn fake_key(&self, press: bool, keycode: u8) -> Result<(), ()> {
        let ty = if press {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.conn
            .xtest_fake_input(ty, keycode, 0, self.root, 0, 0, 0)
            .map(|_| ())
            .map_err(|_| ())
    }

    fn send_chord(&self, chord: PasteChord) -> bool {
        let seq: &[(bool, u8)] = match chord {
            PasteChord::CtrlV => &[
                (true, self.key_ctrl),
                (true, self.key_v),
                (false, self.key_v),
                (false, self.key_ctrl),
            ],
            PasteChord::CtrlShiftV => &[
                (true, self.key_ctrl),
                (true, self.key_shift),
                (true, self.key_v),
                (false, self.key_v),
                (false, self.key_shift),
                (false, self.key_ctrl),
            ],
            PasteChord::ShiftInsert => &[
                (true, self.key_shift),
                (true, self.key_insert),
                (false, self.key_insert),
                (false, self.key_shift),
            ],
        };
        for &(press, key) in seq {
            if self.fake_key(press, key).is_err() {
                return false;
            }
        }
        true
    }
}

fn find_keycode(conn: &RustConnection, keysym: u32) -> Option<u8> {
    let setup = conn.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode.checked_sub(first)?.checked_add(1)?;
    let reply = conn.get_keyboard_mapping(first, count).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return None;
    }
    let mut fallback = None;
    for (idx, chunk) in reply.keysyms.chunks(per).enumerate() {
        if chunk.first() == Some(&keysym) || chunk.get(1) == Some(&keysym) {
            return Some(first + idx as u8);
        }
        if fallback.is_none() && chunk.contains(&keysym) {
            fallback = Some(first + idx as u8);
        }
    }
    fallback
}

static X11_HELPER: OnceLock<Mutex<Option<X11Helper>>> = OnceLock::new();

fn with_x11<R>(f: impl FnOnce(&mut X11Helper) -> R) -> Option<R> {
    let cell = X11_HELPER.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().ok()?;
    if guard.is_none() {
        *guard = X11Helper::connect();
    }
    guard.as_mut().map(f)
}

/// Absolute pointer position on the X11 root window. Used while the user
/// drags the panel by its header so the window follows the pointer exactly.
pub fn pointer_position() -> Option<(i32, i32)> {
    with_x11(|h| h.pointer_position()).flatten()
}

/// Remember the currently focused window's id + WM_CLASS. Called from
/// `show_ui` before the panel takes focus. Direct X11 query (no xdotool /
/// xprop subprocesses), so showing the widget is instant.
pub fn remember_focused_class() {
    if on_wayland() {
        return;
    }
    let snap = with_x11(|h| h.focus_snapshot()).flatten();
    if let Some((window, class)) = snap {
        let lower = class.to_ascii_lowercase();
        if !lower.contains("win-clip") {
            if let Ok(mut g) = FOCUS_TARGET.lock() {
                *g = Some(FocusTarget { window, class });
            }
        }
    }
}

fn focused_paste_chord() -> PasteChord {
    if on_wayland() {
        return PasteChord::CtrlV;
    }
    FOCUS_TARGET
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|t| classify_paste_chord(&t.class)))
        .unwrap_or(PasteChord::CtrlV)
}

/// Give keyboard focus to our own Slint window after showing it. On X11
/// a freshly mapped borderless window is not guaranteed to receive input
/// focus (and focus-stealing prevention can refuse it), which would leave
/// Up/Down/Enter/typing dead until the user clicks the widget. Direct
/// XSetInputFocus makes the widget usable on the very first hotkey press.
/// Returns false if the window is not mapped yet (caller retries shortly).
/// Whether our X11 window is actually mapped/viewable on the server.
/// Slint's own `is_visible()` can get out of sync (e.g. a show swallowed
/// while the screen was locked), which would turn every later toggle into
/// a no-op hide.
/// Keep the panel above normal windows on X11. Slint's `always-on-top`
/// is not applied by every backend, so we send the EWMH
/// `_NET_WM_STATE_ABOVE` client message (persistent) and raise the window
/// (immediate) ourselves.
pub fn raise_above(window: &slint::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if on_wayland() {
        return;
    }
    let handle = window.window_handle();
    let Ok(handle) = handle.window_handle() else {
        return;
    };
    let xid = match handle.as_raw() {
        RawWindowHandle::Xlib(x) => x.window as u32,
        RawWindowHandle::Xcb(x) => x.window.get(),
        _ => return,
    };
    with_x11(|h| {
        let atom = |name: &[u8]| {
            h.conn
                .intern_atom(false, name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
        };
        let (Some(net_wm_state), Some(above)) =
            (atom(b"_NET_WM_STATE"), atom(b"_NET_WM_STATE_ABOVE"))
        else {
            return;
        };
        // action 1 = add, source 1 = application.
        let ev = ClientMessageEvent::new(
            32,
            xid,
            net_wm_state,
            ClientMessageData::from([1u32, above, 0, 1, 0]),
        );
        let _ = h.conn.send_event(
            false,
            h.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = h
            .conn
            .configure_window(xid, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = h.conn.flush();
    });
}

pub fn window_mapped(window: &slint::Window) -> Option<bool> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if on_wayland() {
        return None;
    }
    let handle = window.window_handle();
    let handle = handle.window_handle().ok()?;
    let xid = match handle.as_raw() {
        RawWindowHandle::Xlib(x) => x.window as u32,
        RawWindowHandle::Xcb(x) => x.window.get(),
        _ => return None,
    };
    with_x11(|h| {
        h.conn
            .get_window_attributes(xid)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|a| a.map_state == MapState::VIEWABLE)
    })
    .flatten()
}

pub fn focus_panel(window: &slint::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if on_wayland() {
        return false;
    }
    let handle = window.window_handle();
    let Ok(handle) = handle.window_handle() else {
        return false;
    };
    let xid = match handle.as_raw() {
        RawWindowHandle::Xlib(x) => x.window as u32,
        RawWindowHandle::Xcb(x) => x.window.get(),
        _ => return false,
    };
    with_x11(|h| {
        let Some(attrs) = h
            .conn
            .get_window_attributes(xid)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return false;
        };
        if attrs.map_state != MapState::VIEWABLE {
            return false;
        }
        let ok = h
            .conn
            .set_input_focus(InputFocus::PARENT, xid, 0u32)
            .is_ok();
        let _ = h.conn.flush();
        ok
    })
    .unwrap_or(false)
}

/// Return X input focus to the app that was focused before the panel
/// opened (used when the panel hides without pasting: Esc, close button,
/// hotkey toggle). No-op on Wayland.
pub fn restore_focus_to_target() {
    if on_wayland() {
        return;
    }
    let Some(target) = FOCUS_TARGET.lock().ok().and_then(|g| g.clone()) else {
        return;
    };
    if target.window <= 1 {
        return;
    }
    with_x11(|h| {
        let _ = h
            .conn
            .set_input_focus(InputFocus::PARENT, target.window, 0u32);
        let _ = h.conn.flush();
    });
}

/// Restore X input focus to the app that was focused before the panel
/// opened, then send one synthetic paste chord via the XTEST extension on
/// our already-open connection. Runs while the daemon is hidden; no
/// external process, no input-device daemon, no fixed delay.
fn paste_via_xtest() -> Option<PasteChord> {
    let chord = focused_paste_chord();
    let target = FOCUS_TARGET.lock().ok().and_then(|g| g.clone());
    with_x11(|h| {
        let mut focused_target = false;
        if let Some(t) = target.as_ref() {
            if t.window > 1 {
                let alive = h
                    .conn
                    .get_window_attributes(t.window)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .is_some();
                if alive
                    && h.conn
                        .set_input_focus(InputFocus::PARENT, t.window, 0u32)
                        .is_ok()
                {
                    focused_target = true;
                }
            }
        }
        let sent = h.send_chord(chord);
        // Flush and round-trip once so the events are queued at the server
        // before we return (and before any following history save).
        let _ = h.conn.sync();
        if sent {
            Some((chord, focused_target))
        } else {
            None
        }
    })
    .flatten()
    .map(|(chord, _)| chord)
}

/// Deliver the selected entry to the app that was focused before the
/// panel opened. On X11 this is a direct XTEST paste chord (sub-ms after
/// the clipboard write, no subprocesses). Wayland uses external helpers
/// (ydotool/wtype) after the compositor returns focus. External chord and
/// typing fallbacks are retained for XTEST-less servers and
/// `WIN_CLIP_PASTE_METHOD=type|chord`.
pub fn paste_now(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if std::env::var_os("WIN_CLIP_NO_INJECT").is_some() {
        return false;
    }
    let method = parse_paste_method(std::env::var("WIN_CLIP_PASTE_METHOD").ok());
    if on_wayland() {
        spawn_inject_thread(text, 35);
        return true;
    }
    if method != PasteMethod::Type {
        if let Some(chord) = paste_via_xtest() {
            eprintln!(
                "win-clip-history: pasted instantly via xtest ({})",
                chord.key()
            );
            return true;
        }
        // XTEST unavailable / no X connection: external chord immediately.
        let tools = tools_from_env(false);
        if send_paste_chord(&tools) {
            return true;
        }
        if method == PasteMethod::Chord {
            return false;
        }
    }
    spawn_inject_thread(text, 0);
    true
}

fn spawn_inject_thread(text: &str, delay_ms: u64) {
    let text = text.to_string();
    let _ = std::thread::Builder::new()
        .name("paste-inject".into())
        .spawn(move || {
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            let ok = inject_text(&text);
            eprintln!(
                "win-clip-history: inject into focused app: {} ({} chars)",
                if ok {
                    "ok"
                } else {
                    "FAILED (text is still on the clipboard — paste with Ctrl+V)"
                },
                text.chars().count()
            );
        });
}

/// Send ONE paste chord (instant, whole clipboard in a single paste
/// operation by the receiving app) via the first tool that succeeds.
/// Used on Wayland and as a fallback if XTEST is unavailable.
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

/// Type `text` character-by-character through the first tool that works.
fn type_externally(text: &str, tools: &[&str]) -> bool {
    let delay = typing_delay_ms(text).to_string();
    for tool in tools {
        let ok = match *tool {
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

/// Deliver `text` (already on the clipboard) using external tools.
/// Default (`auto`): one instant paste chord, falling back to
/// character-by-character typing only if every chord attempt fails.
/// Force with `WIN_CLIP_PASTE_METHOD=chord|type|auto`.
/// `WIN_CLIP_INJECT_TOOL` forces a single backend tool for both paths.
pub fn inject_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let tools = tools_from_env(on_wayland());
    let method = parse_paste_method(std::env::var("WIN_CLIP_PASTE_METHOD").ok());
    if method != PasteMethod::Type && send_paste_chord(&tools) {
        return true;
    }
    if method == PasteMethod::Chord {
        return false;
    }
    type_externally(text, &tools)
}

fn tools_from_env(wayland: bool) -> Vec<&'static str> {
    // WIN_CLIP_INJECT_TOOL forces one tool (wtype|ydotool|xdotool) — used
    // by tests in virtual displays where only the display-targeted tool
    // is safe, and available to users who prefer a specific backend.
    let forced = std::env::var("WIN_CLIP_INJECT_TOOL")
        .unwrap_or_default()
        .to_ascii_lowercase();
    match forced.as_str() {
        "wtype" => vec!["wtype"],
        "ydotool" => vec!["ydotool"],
        "xdotool" => vec!["xdotool"],
        _ => inject_tool_order(wayland),
    }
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
        assert_eq!(inject_tool_order(true), vec!["ydotool", "wtype", "xdotool"]);
        assert_eq!(inject_tool_order(false), vec!["ydotool", "xdotool"]);
    }

    #[test]
    fn paste_chord_classification() {
        assert_eq!(classify_paste_chord("kitty"), PasteChord::CtrlShiftV);
        assert_eq!(
            classify_paste_chord("Gnome-terminal"),
            PasteChord::CtrlShiftV
        );
        assert_eq!(
            classify_paste_chord("Xfce4-terminal"),
            PasteChord::CtrlShiftV
        );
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
