mod clipboard;
mod history;
mod hotkey;

use history::{data_dir, format_time, HistoryStore};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

slint::include_modules!();

type SharedStore = Arc<Mutex<HistoryStore>>;

// ---------------------------------------------------------------------------
// UI helpers (all run on the Slint main/UI thread unless noted)
// ---------------------------------------------------------------------------

fn refresh_ui(ui: &MainWindow, store: &SharedStore) {
    let filter = ui.get_filter_text().to_string();
    let (items, total) = {
        let guard = store.lock().unwrap();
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
                    content_h: est_content_h(&e.text),
                }
            })
            .collect();
        (items, guard.entries.len())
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
}

/// Estimated pixel height of an entry's wrapped text in a card viewport
/// (346px wide, 16px font ≈ 44 chars/line, ≈25px per line). Used to clamp
/// per-card text scrolling; Slint's Text height does not reliably report
/// wrapped-content height in this layout.
fn est_content_h(text: &str) -> i32 {
    let mut lines: i32 = 0;
    for para in text.split('\n') {
        let n = para.chars().count() as i32;
        lines += if n == 0 { 1 } else { (n + 43) / 44 };
    }
    lines * 25
}

fn show_ui(ui: &MainWindow, store: &SharedStore) {
    // Capture the target app's window class while it still has focus,
    // so paste-chord selection doesn't depend on post-hide focus.
    clipboard::remember_focused_class();
    ui.set_filter_text("".into());
    ui.set_clear_armed(false);
    ui.set_selected_index(0);
    refresh_ui(ui, store);
    ui.show().ok();
    ui.invoke_request_focus();
}

fn hide_ui(ui: &MainWindow) {
    ui.hide().ok();
}

fn toggle_ui(ui: &MainWindow, store: &SharedStore) {
    if ui.window().is_visible() {
        hide_ui(ui);
    } else {
        show_ui(ui, store);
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

    // Remember this text ourselves so the watcher does not treat our own
    // write-back as a fresh copy (it will dedup to the top anyway, but
    // this also avoids timestamp churn).
    *last_seen.lock().unwrap() = text.clone();
    {
        let mut guard = store.lock().unwrap();
        guard.push(&text); // move-to-top + persist
    }
    let ok = clipboard::set_text(&text);
    if !ok {
        eprintln!("win-clip-history: WARNING could not write selected entry to clipboard");
    }
    hide_ui(ui);
    // Selecting an entry does both: it is now the latest clipboard text
    // (above), AND it is typed directly into the app that had focus.
    spawn_inject(text);
}

/// Hide-then-type: after the panel closes, focus returns to the app the
/// user was in; wait briefly for that focus switch to settle, then
/// inject the selected text as keystrokes at the lowest level available.
fn spawn_inject(text: String) {
    // Opt out with WIN_CLIP_NO_INJECT=1 for copy-only behaviour.
    if std::env::var_os("WIN_CLIP_NO_INJECT").is_some() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        let ok = clipboard::inject_text(&text);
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

/// Delete one entry (per-item ×). Never touches the system clipboard and
/// never copies the entry — the panel stays open. Selection is clamped
/// by `refresh_ui`.
fn delete_visible(ui: &MainWindow, store: &SharedStore, visible_index: i32) {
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
    refresh_ui(ui, store);
}

/// Two-step-confirmed Clear all (armed state lives in the UI; this runs
/// only on the confirming second click). Clears stored history and
/// persists the empty list; the system clipboard itself is NOT wiped.
/// The panel stays open showing the empty state.
fn clear_all(ui: &MainWindow, store: &SharedStore) {
    {
        let mut guard = store.lock().unwrap();
        guard.clear();
    }
    ui.set_filter_text("".into());
    ui.set_clear_armed(false);
    ui.set_selected_index(0);
    refresh_ui(ui, store);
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

fn spawn_socket_listener<F>(path: PathBuf, on_command: F)
where
    F: Fn(String) + Send + 'static,
{
    std::thread::spawn(move || {
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("win-clip-history: cannot bind control socket {path:?}: {e}");
                return;
            }
        };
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
  win-clip-history            Run in background: watch clipboard + Super+V hotkey\n  \
  win-clip-history --show     Show the panel (or, if not running, start & show)\n  \
  win-clip-history --toggle   Toggle the panel via the running instance\n  \
  win-clip-history --hide     Hide the panel via the running instance\n  \
  win-clip-history --no-hotkey  Skip the X11 Super+V grab (for Wayland/tests)\n  \
  win-clip-history --no-watcher Skip clipboard polling\n  \
  win-clip-history --version\n  \
  win-clip-history --help\n\
\n\
Single instance: the first process both watches the clipboard and listens\n\
for Super+V / the control socket. Later invocations just send a command to\n\
that process and exit."
    );
}

fn main() {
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
    let no_hotkey = args.iter().any(|a| a == "--no-hotkey")
        || std::env::var("WIN_CLIP_NO_HOTKEY").is_ok();
    let no_watcher = args.iter().any(|a| a == "--no-watcher")
        || std::env::var("WIN_CLIP_NO_WATCHER").is_ok();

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
    // Stale socket from a crashed instance: remove and rebind below.
    if sock.exists() {
        let _ = std::fs::remove_file(&sock);
    }
    if let Some(parent) = sock.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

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

    // Seed last_seen with whatever is already on the clipboard so we do
    // not immediately record it as a brand-new copy on startup.
    if !no_watcher {
        if let Some(current) = clipboard::get_text() {
            *last_seen.lock().unwrap() = current;
        }
    }

    // --- UI ----------------------------------------------------------------
    let ui = MainWindow::new().expect("failed to create clipboard history window");
    refresh_ui(&ui, &store);

    // Weak handle for callbacks / threads.
    let ui_weak = ui.as_weak();

    // Mouse click on a card.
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
    // Per-item delete (× on a card). Does not copy.
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        ui.on_item_deleted(move |idx| {
            if let Some(ui) = weak.upgrade() {
                delete_visible(&ui, &store_c, idx);
            }
        });
    }
    // Clear all (second, confirming click from the UI).
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        ui.on_clear_requested(move || {
            if let Some(ui) = weak.upgrade() {
                clear_all(&ui, &store_c);
            }
        });
    }
    // Enter key.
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
    // Type-to-filter: printable characters.
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        ui.on_key_char(move |ch| {
            if let Some(ui) = weak.upgrade() {
                let mut f = ui.get_filter_text().to_string();
                f.push_str(&ch);
                ui.set_filter_text(f.into());
                ui.set_clear_armed(false);
                ui.set_selected_index(0);
                refresh_ui(&ui, &store_c);
            }
        });
    }
    // Backspace in filter. If filter already empty, Backspace closes
    // (harmless, matches "type to filter" mental model less — so just no-op).
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        ui.on_key_backspace(move || {
            if let Some(ui) = weak.upgrade() {
                let mut f = ui.get_filter_text().to_string();
                f.pop();
                ui.set_filter_text(f.into());
                ui.set_clear_armed(false);
                ui.set_selected_index(0);
                refresh_ui(&ui, &store_c);
            }
        });
    }

    // --- Control socket listener (--show / --toggle / --hide) -------------
    {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        spawn_socket_listener(sock.clone(), move |cmd| {
            let weak2 = weak.clone();
            let store2 = store_c.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak2.upgrade() {
                    match cmd.as_str() {
                        "show" => show_ui(&ui, &store2),
                        "hide" => hide_ui(&ui),
                        _ => toggle_ui(&ui, &store2),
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
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak2.upgrade() {
                        refresh_ui(&ui, &store2);
                    }
                });
            }
        });
    }

    // --- Super+V hotkey -----------------------------------------------------
    if !no_hotkey {
        let weak = ui_weak.clone();
        let store_c = store.clone();
        hotkey::spawn_super_v(move || {
            let weak2 = weak.clone();
            let store2 = store_c.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak2.upgrade() {
                    toggle_ui(&ui, &store2);
                }
            });
        });
    } else {
        eprintln!("win-clip-history: hotkey disabled (--no-hotkey)");
    }

    // --- Event loop ---------------------------------------------------------
    if want_show {
        show_ui(&ui, &store);
    }
    eprintln!("win-clip-history: running. Press Super+V to toggle clipboard history.");
    // Daemon mode: plain run_event_loop() exits when the (only) window is
    // hidden, which would kill the watcher/hotkey/clipboard ownership.
    // run_event_loop_until_quit() keeps running with no visible window.
    slint::run_event_loop_until_quit().expect("slint event loop failed");
}
