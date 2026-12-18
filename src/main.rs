mod clipboard;
mod history;
mod hotkey;

use history::{data_dir, format_time, HistoryStore};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

slint::include_modules!();

type SharedStore = Arc<Mutex<HistoryStore>>;
// Hash of (filter, entries) currently pushed into the Slint model. Lets a
// repeated show skip rebuilding all cards/layout when nothing changed.
type SigCache = Arc<Mutex<Option<u64>>>;
// Last on-screen position of the widget, restored on the next show (some
// X11 window managers reset an unmapped/remapped window to 0,0).
static LAST_POS: Mutex<Option<slint::PhysicalPosition>> = Mutex::new(None);
// Pointer + window position captured when a header drag starts, so each
// move can place the window at start + (pointer - press).
static MOVE_DRAG: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

fn save_position(ui: &MainWindow) {
    if ui.window().is_visible() {
        let pos = ui.window().position();
        if std::env::var_os("WIN_CLIP_TIMING").is_some() {
            eprintln!("win-clip-history: saved position {pos:?}");
        }
        if let Ok(mut g) = LAST_POS.lock() {
            *g = Some(pos);
        }
    }
}

fn restore_position(ui: &MainWindow) {
    if let Ok(g) = LAST_POS.lock() {
        if let Some(pos) = *g {
            if std::env::var_os("WIN_CLIP_TIMING").is_some() {
                eprintln!("win-clip-history: restoring position {pos:?}");
            }
            ui.window().set_position(pos);
        }
    }
}

// ---------------------------------------------------------------------------
// Persistent app settings + login autostart
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
struct AppSettings {
    #[serde(default = "default_true")]
    auto_paste: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { auto_paste: true }
    }
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

fn load_settings() -> AppSettings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings(s: &AppSettings) {
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(settings_path(), json);
    }
}

fn config_home() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.trim().is_empty() {
            return PathBuf::from(x);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config")
}

fn user_autostart_path() -> PathBuf {
    config_home().join("autostart/win-clip-history.desktop")
}

const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart/win-clip-history.desktop";

fn desktop_entry_hidden(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .map(|s| {
            s.lines()
                .any(|l| l.trim().eq_ignore_ascii_case("Hidden=true"))
        })
        .unwrap_or(false)
}

/// Whether the widget launches at login. A user override in
/// ~/.config/autostart wins over the system-wide .deb autostart entry.
fn autostart_enabled() -> bool {
    let user = user_autostart_path();
    if user.exists() {
        !desktop_entry_hidden(&user)
    } else {
        Path::new(SYSTEM_AUTOSTART).exists()
    }
}

/// Path used in the autostart Exec= line: the AppImage file when running
/// from an AppImage, otherwise the running executable.
fn autostart_exec_path() -> String {
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if !appimage.trim().is_empty() {
            return appimage;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(s) = exe.to_str() {
            return s.to_string();
        }
    }
    "win-clip-history".to_string()
}

fn desktop_exec_quote(path: &str) -> String {
    if path
        .chars()
        .any(|c| c.is_whitespace() || "\"'\\><~|&;$*?#()`".contains(c))
    {
        format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        path.to_string()
    }
}

fn set_autostart(enabled: bool) {
    let path = user_autostart_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let system = Path::new(SYSTEM_AUTOSTART).exists();
    if enabled {
        let exec = desktop_exec_quote(&autostart_exec_path());
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Version=1.0\n\
             Name=Clipboard History (Win+V)\n\
             GenericName=Clipboard History\n\
             Comment=Windows Win+V-style clipboard history widget for Linux (X11 & Wayland)\n\
             Exec={exec}\n\
             Icon=win-clip-history\n\
             Terminal=false\n\
             Categories=Utility;\n\
             Keywords=clipboard;history;paste;win+v;\n\
             StartupNotify=false\n\
             X-GNOME-Autostart-enabled=true\n"
        );
        let _ = std::fs::write(&path, content);
    } else if system {
        // A system-wide autostart entry exists; mask it for this user.
        let exec = desktop_exec_quote(&autostart_exec_path());
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Clipboard History (Win+V)\n\
             Exec={exec}\n\
             Hidden=true\n\
             X-GNOME-Autostart-enabled=false\n"
        );
        let _ = std::fs::write(&path, content);
    } else {
        let _ = std::fs::remove_file(&path);
    }
}

// ---------------------------------------------------------------------------
// UI helpers (all run on the Slint main/UI thread unless noted)
// ---------------------------------------------------------------------------

/// Whether typed text is valid input for the history filter. Control
/// characters are never real filter input: when the Super+Shift+V hotkey
/// is released after the panel maps, X11 key-repeat can leak events whose
/// text is a control character (observed: U+0010). Appending those to the
/// filter turned the list into a bogus "No matches".
fn filterable_text(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_control())
}

fn history_signature(store: &HistoryStore, filter: &str) -> u64 {
    let mut h = DefaultHasher::new();
    filter.hash(&mut h);
    store.entries.len().hash(&mut h);
    for e in &store.entries {
        e.timestamp.hash(&mut h);
        e.text.hash(&mut h);
    }
    h.finish()
}

fn refresh_ui(ui: &MainWindow, store: &SharedStore, sig_cache: &SigCache) {
    let filter = ui.get_filter_text().to_string();
    let (items, total, sig) = {
        let guard = store.lock().unwrap();
        let sig = history_signature(&guard, &filter);
        let filtered = guard.filtered(&filter);
        let items: Vec<ClipItem> = filtered
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let chars = e.text.chars().count();
                // Full text goes into the card's own scrollable viewport.
                // Cap at 100k chars so a pathological multi-MB copy cannot
                // freeze the UI; normal entries are far below this.
                let full: String = e.text.chars().take(100_000).collect();
                ClipItem {
                    text: full.into(),
                    meta: format!("{}  {} chars", format_time(e.timestamp), chars).into(),
                    position: format!("#{}", i + 1).into(),
                }
            })
            .collect();
        (items, guard.entries.len(), sig)
    };
    let visible = items.len() as i32;
    ui.set_entries(ModelRc::new(VecModel::from(items)));
    ui.set_visible_count(visible);
    ui.set_total_count(total as i32);
    let sel = ui.get_selected_index();
    if visible == 0 {
        ui.set_selected_index(0);
    } else if sel < 0 {
        ui.set_selected_index(0);
    } else if sel >= visible {
        ui.set_selected_index(visible - 1);
    }
    if let Ok(mut cache) = sig_cache.lock() {
        *cache = Some(sig);
    }
}

fn show_ui(ui: &MainWindow, store: &SharedStore, sig_cache: &SigCache) {
    // Capture the target app's window id + class while it still has
    // focus, before the panel takes focus. Direct X11 query, so instant.
    clipboard::remember_focused_class();
    let had_filter = !ui.get_filter_text().is_empty();
    let wanted_sig = {
        let guard = store.lock().unwrap();
        history_signature(&guard, "")
    };
    let cached_sig = sig_cache.lock().ok().and_then(|c| *c);
    // The model was already built at startup (or at the last refresh).
    // Only rebuild all cards when the history or filter actually changed;
    // repeated shows then only remap/re-render the cached layout.
    let need_refresh = had_filter || cached_sig != Some(wanted_sig);
    ui.set_filter_text("".into());
    ui.set_clear_armed(false);
    ui.set_selected_index(0);
    ui.set_settings_open(false);
    if need_refresh {
        refresh_ui(ui, store, sig_cache);
    }
    ui.set_reset_token(ui.get_reset_token().wrapping_add(1));
    // If Slint still believes the window is visible while the server has it
    // unmapped (a show swallowed by the WM or a lock screen), show() would
    // be a no-op: hide once to resync, then really map it.
    if ui.window().is_visible() && clipboard::window_mapped(&ui.window()) == Some(false) {
        ui.hide().ok();
    }
    ui.show().ok();
    // Re-mapped windows can be buried under the browser/editor that had
    // focus: keep the popup above normal windows.
    clipboard::raise_above(&ui.window());
    // Re-map at the position the user last dragged the widget to.
    restore_position(ui);
    ui.invoke_request_focus();
    ui.invoke_scroll_to_selected();
    // Explicitly focus the widget window on X11 (retry once it is mapped)
    // so keyboard navigation works immediately on the first press and
    // clicks always reach the widget even without a WM focus handoff.
    ensure_panel_focus(ui, 4);
}

fn ensure_panel_focus(ui: &MainWindow, attempts_left: u32) {
    if clipboard::focus_panel(&ui.window()) {
        // Once the WM has mapped/placed the window, re-apply the saved
        // position so a moved widget reopens exactly where it was.
        restore_position(ui);
        ui.invoke_request_focus();
        return;
    }
    if attempts_left == 0 {
        return;
    }
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(8), move || {
        if let Some(ui) = weak.upgrade() {
            if ui.window().is_visible() {
                ensure_panel_focus(&ui, attempts_left - 1);
            }
        }
    });
}

fn hide_ui(ui: &MainWindow) {
    save_position(ui);
    ui.set_settings_open(false);
    ui.hide().ok();
    clipboard::restore_focus_to_target();
}

fn toggle_ui(ui: &MainWindow, store: &SharedStore, sig_cache: &SigCache) {
    // Trust the server's real map state over Slint's cached visibility: a
    // show swallowed by the WM or a lock screen can leave is_visible()
    // true while the window is unmapped, which made every toggle a no-op
    // hide (hotkey appeared to do nothing).
    let visible =
        clipboard::window_mapped(&ui.window()).unwrap_or_else(|| ui.window().is_visible());
    if visible {
        hide_ui(ui);
    } else {
        show_ui(ui, store, sig_cache);
    }
}

fn activate_visible(
    ui: &MainWindow,
    store: &SharedStore,
    last_seen: &Arc<Mutex<String>>,
    visible_index: i32,
) {
    let filter = ui.get_filter_text().to_string();
    let text: Option<String> = {
        let guard = store.lock().unwrap();
        let filtered = guard.filtered(&filter);
        filtered
            .get(visible_index.max(0) as usize)
            .map(|e| e.text.clone())
    };
    let Some(text) = text else { return };

    let timing = std::env::var_os("WIN_CLIP_TIMING").is_some();
    let t0 = std::time::Instant::now();

    // Remember this text ourselves so the watcher does not treat our own
    // write-back as a fresh copy.
    *last_seen.lock().unwrap() = text.clone();

    // 1) Put the selected entry on the clipboard (in-process X11 selection,
    //    kept alive by the daemon; PRIMARY mirroring is off the hot path).
    let clip_ok = clipboard::set_text(&text);
    if !clip_ok {
        eprintln!("win-clip-history: WARNING could not write selected entry to clipboard");
    }
    let clip_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // 2) Hide the panel, then paste immediately into the app that had
    //    focus: direct XTEST key chord on our X11 connection (no
    //    subprocess, no fixed sleep), or short compositor delay on Wayland.
    //    (Hide directly rather than hide_ui() so no extra focus request
    //    is queued before paste_now()'s focus restore + chord.)
    //    If "Paste on select" is off in Settings, just leave the entry on
    //    the clipboard and return focus to the previous window.
    let auto_paste = ui.get_auto_paste();
    ui.set_settings_open(false);
    save_position(ui);
    ui.hide().ok();
    let pasted = if auto_paste {
        clipboard::paste_now(&text)
    } else {
        clipboard::restore_focus_to_target();
        false
    };
    let paste_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // 3) Move-to-top + persist history after the paste has been dispatched,
    //    so disk I/O never delays the paste.
    {
        let mut guard = store.lock().unwrap();
        guard.push(&text);
    }

    if timing {
        eprintln!(
            "win-clip-history: timing clipboard={clip_ms:.2}ms paste_sent={paste_ms:.2}ms total={:.2}ms pasted={pasted}",
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// Delete one entry (per-item trash icon). Never touches the system
/// clipboard and never copies the entry — the panel stays open.
fn delete_visible(ui: &MainWindow, store: &SharedStore, sig_cache: &SigCache, visible_index: i32) {
    eprintln!("win-clip-history: delete_visible idx={visible_index}");
    let filter = ui.get_filter_text().to_string();
    let text: Option<String> = {
        let guard = store.lock().unwrap();
        guard
            .filtered(&filter)
            .get(visible_index.max(0) as usize)
            .map(|e| e.text.clone())
    };
    if let Some(text) = text {
        let mut guard = store.lock().unwrap();
        if let Some(pos) = guard.entries.iter().position(|e| e.text == text) {
            guard.remove_at(pos); // persists immediately
        }
    }
    ui.set_clear_armed(false);
    refresh_ui(ui, store, sig_cache);
    ui.invoke_scroll_to_selected();
}

/// Two-step-confirmed Clear all (armed state lives in the UI; this runs
/// only on the confirming second click). Clears stored history and
/// persists the empty list; the system clipboard itself is NOT wiped.
fn clear_all(ui: &MainWindow, store: &SharedStore, sig_cache: &SigCache) {
    {
        let mut guard = store.lock().unwrap();
        guard.clear();
    }
    ui.set_filter_text("".into());
    ui.set_clear_armed(false);
    ui.set_selected_index(0);
    refresh_ui(ui, store, sig_cache);
    ui.invoke_scroll_to_selected();
}

// ---------------------------------------------------------------------------
// Single-instance socket
// ~/.local/share/win-clip-history/app.sock (or $XDG_RUNTIME_DIR/...sock)
// A second invocation sends "toggle\n" / "show\n" / "hide\n" and exits.
// ---------------------------------------------------------------------------

fn socket_path() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_RUNTIME_DIR") {
        if !x.trim().is_empty() {
            return PathBuf::from(x).join("win-clip-history.sock");
        }
    }
    data_dir().join("app.sock")
}

fn try_send_to_existing(path: &PathBuf, command: &str) -> bool {
    if !path.exists() {
        return false;
    }
    match UnixStream::connect(path) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = writeln!(stream, "{command}");
            let _ = stream.flush();
            true
        }
        Err(_) => false,
    }
}

fn spawn_socket_listener<F>(listener: UnixListener, on_command: F)
where
    F: Fn(String) + Send + 'static,
{
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(mut s) => {
                    let mut buf = String::new();
                    let _ = s.read_to_string(&mut buf);
                    for line in buf.lines() {
                        let cmd = line.trim().to_string();
                        if !cmd.is_empty() {
                            on_command(cmd);
                        }
                    }
                }
                Err(_) => continue,
            }
        }
    });
}

// ---------------------------------------------------------------------------

fn print_help() {
    println!(
        "win-clip-history — Windows Win+V clipboard history for Linux Mint X11\n\
\n\
USAGE:\n  \
  win-clip-history            Run in background (or toggle if already running)\n  \
  win-clip-history --show     Show the panel (or, if not running, start & show)\n  \
  win-clip-history --toggle   Toggle the panel (if not running, start & show)\n  \
  win-clip-history --hide     Hide the panel via the running instance\n  \
  win-clip-history --no-hotkey  Skip the X11 Super+V grab (for Wayland/tests)\n  \
  win-clip-history --no-watcher Skip clipboard polling\n  \
  win-clip-history --version\n  \
  win-clip-history --help\n\
\n\
Single instance: the first process both watches the clipboard and listens\n\
for Super+V / the control socket. Later invocations just send a command to\n\
that process and exit. A fresh --toggle/--show invocation shows the widget\n\
on the very first press."
    );
}

fn main() {
    // Match the LVGL edition's exact 456x584 physical-pixel layout on X11:
    // winit otherwise scales the whole UI by Xft.dpi/96 (e.g. 1.104 at
    // Xft.dpi=106), making the widget 505x645 instead of 456x584. Users who
    // explicitly want HiDPI scaling can still set WINIT_X11_SCALE_FACTOR.
    if std::env::var_os("WINIT_X11_SCALE_FACTOR").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
        && std::env::var_os("DISPLAY").is_some()
    {
        std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("win-clip-history {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let want_show = args.iter().any(|a| a == "--show");
    let want_toggle = args.iter().any(|a| a == "--toggle");
    let want_hide = args.iter().any(|a| a == "--hide");
    let no_hotkey =
        args.iter().any(|a| a == "--no-hotkey") || std::env::var("WIN_CLIP_NO_HOTKEY").is_ok();
    let no_watcher =
        args.iter().any(|a| a == "--no-watcher") || std::env::var("WIN_CLIP_NO_WATCHER").is_ok();

    // --- Single-instance check -------------------------------------------
    let sock = socket_path();
    let command = if want_hide {
        "hide"
    } else if want_toggle {
        "toggle"
    } else if want_show {
        "show"
    } else {
        "toggle" // re-running with no args toggles the running instance
    };
    if try_send_to_existing(&sock, command) {
        eprintln!("win-clip-history: sent '{command}' to running instance ({sock:?})");
        return;
    }
    // Stale socket from a crashed instance: remove and bind below.
    if sock.exists() {
        let _ = std::fs::remove_file(&sock);
    }
    if let Some(parent) = sock.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Bind the control socket BEFORE creating/showing the UI so the very
    // first hotkey press can never race startup and spawn a second process.
    let listener = match UnixListener::bind(&sock) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("win-clip-history: cannot bind control socket {sock:?}: {e}");
            None
        }
    };

    // --- Shared state ------------------------------------------------------
    let store: SharedStore = Arc::new(Mutex::new(HistoryStore::load()));
    {
        let g = store.lock().unwrap();
        eprintln!(
            "win-clip-history: {} entr{} loaded from {:?}",
            g.entries.len(),
            if g.entries.len() == 1 { "y" } else { "ies" },
            history::history_path()
        );
    }
    let last_seen: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let sig_cache: SigCache = Arc::new(Mutex::new(None));

    // Seed last_seen with whatever is already on the clipboard so we do
    // not immediately record it as a brand-new copy on startup.
    if !no_watcher {
        if let Some(current) = clipboard::get_text() {
            *last_seen.lock().unwrap() = current;
        }
    }

    // --- UI ----------------------------------------------------------------
    let ui = MainWindow::new().expect("failed to create clipboard history window");
    ui.set_auto_paste(load_settings().auto_paste);
    ui.set_autostart_enabled(autostart_enabled());
    ui.set_version_label(env!("CARGO_PKG_VERSION").into());
    refresh_ui(&ui, &store, &sig_cache);

    // Weak handle for callbacks / threads.
    let ui_weak = ui.as_weak();

    // X11: move the window ourselves (see manual-move in app.slint); the
    // WM's _NET_WM_MOVERESIZE move is ignored by some window managers.
    // The window is anchored to the absolute pointer position captured at
    // press time, so it follows the pointer exactly 1:1.
    ui.set_manual_move(
        std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none(),
    );
    {
        let weak = ui_weak.clone();
        ui.on_drag_started(move || {
            if let Some(ui) = weak.upgrade() {
                if let Some((px, py)) = clipboard::pointer_position() {
                    let pos = ui.window().position();
                    if let Ok(mut g) = MOVE_DRAG.lock() {
                        *g = Some((px, py, pos.x, pos.y));
                    }
                }
            }
        });
    }
    {
        let weak = ui_weak.clone();
        ui.on_drag_moved(move || {
            if let Some(ui) = weak.upgrade() {
                let start = MOVE_DRAG.lock().ok().and_then(|g| *g);
                if let Some((px0, py0, wx0, wy0)) = start {
                    if let Some((px, py)) = clipboard::pointer_position() {
                        let next = slint::PhysicalPosition::new(wx0 + px - px0, wy0 + py - py0);
                        ui.window().set_position(next);
                        // Keep the remembered position in sync while
                        // dragging so a later show reopens at the same spot.
                        if let Ok(mut g) = LAST_POS.lock() {
                            *g = Some(next);
                        }
                    }
                }
            }
        });
    }

    // Mouse click on a card (left click: select + copy + paste instantly).
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let seen_c = last_seen.clone();
        ui.on_item_clicked(move |idx| {
            if let Some(ui) = weak.upgrade() {
                activate_visible(&ui, &store_c, &seen_c, idx);
            }
        });
    }
    // Per-item delete (trash icon). Does not copy.
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        ui.on_item_deleted(move |idx| {
            if let Some(ui) = weak.upgrade() {
                delete_visible(&ui, &store_c, &sig_c, idx);
            }
        });
    }
    // Clear all (second, confirming click from the UI).
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        ui.on_clear_requested(move || {
            if let Some(ui) = weak.upgrade() {
                clear_all(&ui, &store_c, &sig_c);
            }
        });
    }
    // Enter key (keyboard selection).
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let seen_c = last_seen.clone();
        ui.on_activate_selected(move || {
            if let Some(ui) = weak.upgrade() {
                let sel = ui.get_selected_index();
                activate_visible(&ui, &store_c, &seen_c, sel);
            }
        });
    }
    // Esc.
    {
        let weak = ui_weak.clone();
        ui.on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                hide_ui(&ui);
            }
        });
    }
    // Esc: clear a non-empty filter first (a stray typed character would
    // otherwise leave the list looking empty); hide when there is none.
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        ui.on_key_escape(move || {
            if let Some(ui) = weak.upgrade() {
                if ui.get_filter_text().is_empty() {
                    hide_ui(&ui);
                } else {
                    ui.set_filter_text("".into());
                    ui.set_clear_armed(false);
                    ui.set_selected_index(0);
                    refresh_ui(&ui, &store_c, &sig_c);
                    ui.invoke_scroll_to_selected();
                }
            }
        });
    }

    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        ui.on_key_char(move |ch| {
            if std::env::var_os("WIN_CLIP_DEBUG_KEYS").is_some() {
                eprintln!(
                    "win-clip-history: key-char {ch:?} bytes={:?}",
                    ch.as_bytes()
                );
            }
            if !filterable_text(&ch) {
                return;
            }
            if let Some(ui) = weak.upgrade() {
                let mut f = ui.get_filter_text().to_string();
                f.push_str(&ch);
                ui.set_filter_text(f.into());
                ui.set_clear_armed(false);
                ui.set_selected_index(0);
                refresh_ui(&ui, &store_c, &sig_c);
                ui.invoke_scroll_to_selected();
            }
        });
    }
    // Backspace in filter.
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        ui.on_key_backspace(move || {
            if let Some(ui) = weak.upgrade() {
                let mut f = ui.get_filter_text().to_string();
                f.pop();
                ui.set_filter_text(f.into());
                ui.set_clear_armed(false);
                ui.set_selected_index(0);
                refresh_ui(&ui, &store_c, &sig_c);
                ui.invoke_scroll_to_selected();
            }
        });
    }

    // Settings: refresh the autostart state whenever the sheet opens.
    {
        let weak = ui_weak.clone();
        ui.on_settings_opened(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_autostart_enabled(autostart_enabled());
            }
        });
    }
    // Settings: Launch on startup toggle.
    {
        let weak = ui_weak.clone();
        ui.on_autostart_toggled(move |enabled| {
            if let Some(ui) = weak.upgrade() {
                set_autostart(enabled);
                ui.set_autostart_enabled(autostart_enabled());
                eprintln!(
                    "win-clip-history: launch on startup {}",
                    if enabled { "enabled" } else { "disabled" }
                );
            }
        });
    }
    // Settings: Paste on select toggle (persisted in settings.json).
    {
        let weak = ui_weak.clone();
        ui.on_auto_paste_toggled(move |enabled| {
            if let Some(ui) = weak.upgrade() {
                ui.set_auto_paste(enabled);
                let mut s = load_settings();
                s.auto_paste = enabled;
                save_settings(&s);
                eprintln!(
                    "win-clip-history: paste on select {}",
                    if enabled { "enabled" } else { "disabled" }
                );
            }
        });
    }
    // Settings: Quit button.
    {
        let weak = ui_weak.clone();
        ui.on_quit_requested(move || {
            if let Some(ui) = weak.upgrade() {
                save_position(&ui);
                ui.hide().ok();
            }
            let _ = std::fs::remove_file(socket_path());
            let _ = slint::quit_event_loop();
        });
    }

    // --- Control socket listener (--show / --toggle / --hide) -------------
    if let Some(listener) = listener {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        spawn_socket_listener(listener, move |cmd| {
            let weak2 = weak.clone();
            let store2 = store_c.clone();
            let sig2 = sig_c.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak2.upgrade() {
                    match cmd.as_str() {
                        "show" => show_ui(&ui, &store2, &sig2),
                        "hide" => hide_ui(&ui),
                        _ => toggle_ui(&ui, &store2, &sig2),
                    }
                }
            });
        });
    }

    // --- Clipboard watcher --------------------------------------------------
    if !no_watcher {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let seen_c = last_seen.clone();
        let sig_c = sig_cache.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let Some(text) = clipboard::get_text() else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            {
                let mut seen = seen_c.lock().unwrap();
                if *seen == text {
                    continue;
                }
                *seen = text.clone();
            }
            let changed = {
                let mut guard = store_c.lock().unwrap();
                guard.push(&text)
            };
            if changed {
                let weak2 = weak.clone();
                let store2 = store_c.clone();
                let sig2 = sig_c.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak2.upgrade() {
                        // Refresh only while visible; hidden copies cost zero
                        // UI work and show() rebuilds if the hash changed.
                        if ui.window().is_visible() {
                            refresh_ui(&ui, &store2, &sig2);
                        }
                    }
                });
            }
        });
    }

    // --- Super+V hotkey -----------------------------------------------------
    if !no_hotkey {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        let sig_c = sig_cache.clone();
        hotkey::spawn_super_v(move || {
            let weak2 = weak.clone();
            let store2 = store_c.clone();
            let sig2 = sig_c.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak2.upgrade() {
                    toggle_ui(&ui, &store2, &sig2);
                }
            });
        });
    } else {
        eprintln!("win-clip-history: hotkey disabled (--no-hotkey)");
    }

    // A fresh --toggle / --show invocation must show the widget on the
    // very FIRST press (previously a fresh --toggle started hidden, so the
    // first Super+Shift+V did nothing). Plain no-arg startup (autostart)
    // stays hidden in the background; --hide also starts hidden.
    let start_shown = want_show || want_toggle;
    if start_shown {
        show_ui(&ui, &store, &sig_cache);
    }
    eprintln!("win-clip-history: running. Press Super+V to toggle clipboard history.");
    // Daemon mode: plain run_event_loop() exits when the (only) window is
    // hidden, which would kill the watcher/hotkey/clipboard ownership.
    // run_event_loop_until_quit() keeps running with no visible window.
    slint::run_event_loop_until_quit().expect("slint event loop failed");
}

#[cfg(test)]
mod tests {
    use super::filterable_text;

    #[test]
    fn control_chars_are_not_filter_input() {
        assert!(!filterable_text(""));
        assert!(!filterable_text("\u{10}"));
        assert!(!filterable_text("\n"));
        assert!(!filterable_text("\u{7f}"));
        assert!(!filterable_text("a\u{10}b"));
        assert!(filterable_text("v"));
        assert!(filterable_text("foo bar"));
        assert!(filterable_text("ü✓"));
    }
}
