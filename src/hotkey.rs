use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ConnectionExt, GrabMode, Keycode, ModMask, Window as XWindow,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

/// Spawn a thread that passively grabs Super+V on the X11 root window and
/// invokes `on_toggle` (on that thread) whenever it is pressed.
///
/// Returns immediately. All failures (no X connection, grab already taken,
/// Wayland session) are logged to stderr and the thread exits quietly —
/// the app still works via `--show`/`--toggle` (single-instance socket)
/// or a desktop shortcut bound to `win-clip-history --toggle`.
pub fn spawn_super_v<F>(on_toggle: F)
where
    F: Fn() + Send + 'static,
{
    std::thread::spawn(move || {
        let (conn, screen_num) = match RustConnection::connect(None) {
            Ok(v) => v,
            Err(e) => {
                eprintln!(
                    "win-clip-history: cannot connect to X11 for Super+V hotkey ({e:?}). \
                     Use `win-clip-history --toggle` from a desktop shortcut. Continuing without hotkey."
                );
                return;
            }
        };
        let setup = conn.setup();
        let root: XWindow = setup.roots[screen_num].root;
        let keycode = find_v_keycode(&conn).unwrap_or(55); // evdev 'v' fallback
        eprintln!("win-clip-history: Super+V keycode={keycode}, grabbing on root window");

        let combos = [
            ModMask::M4,
            ModMask::M4 | ModMask::LOCK,
            ModMask::M4 | ModMask::M2,
            ModMask::M4 | ModMask::M2 | ModMask::LOCK,
        ];
        let mut grabbed_any = false;
        for mods in combos {
            match conn.grab_key(
                false,
                root,
                mods,
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            ) {
                // x11rb treats GrabKey as a void request; check() surfaces
                // a protocol error reply if the grab was refused.
                Ok(cookie) => match cookie.check() {
                    Ok(_) => grabbed_any = true,
                    Err(e) => {
                        eprintln!(
                            "win-clip-history: Super+V grab modifier {mods:?} failed: {e:?} \
                             (another app may own it; --toggle shortcut still works)"
                        );
                    }
                },
                Err(e) => eprintln!("win-clip-history: Super+V grab_key error: {e:?}"),
            }
        }
        let _ = conn.flush();
        if !grabbed_any {
            eprintln!(
                "win-clip-history: WARNING Super+V could not be grabbed on X11 root. \
                 Bind `win-clip-history --toggle` in Mint Settings > Keyboard > Shortcuts."
            );
            // Keep listening anyway: if a grab later becomes available the
            // event loop below is harmless; in practice it will just block.
        }
        loop {
            match conn.wait_for_event() {
                Ok(Event::KeyPress(ev)) => {
                    if ev.detail == keycode {
                        eprintln!(
                            "win-clip-history: hotkey KeyPress v state={:?} super={}",
                            ev.state,
                            ev.state.contains(ModMask::M4)
                        );
                    }
                    if ev.detail == keycode && ev.state.contains(ModMask::M4) {
                        on_toggle();
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    eprintln!("win-clip-history: X11 event error ({e:?}); hotkey thread exiting");
                    break;
                }
            }
        }
    });
}

fn find_v_keycode(conn: &RustConnection) -> Option<Keycode> {
    let setup = conn.setup();
    let first = setup.min_keycode;
    // get_keyboard_mapping reply: keysyms in row-major order.
    let count = setup.max_keycode.saturating_sub(first).saturating_add(1);
    let reply = conn.get_keyboard_mapping(first, count).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return None;
    }
    for i in 0..reply.keysyms.len() {
        let ks = reply.keysyms[i];
        // XK_v = 0x76, XK_V = 0x56
        if ks == 0x0076 || ks == 0x0056 {
            let kc = first + (i / per) as Keycode;
            return Some(kc);
        }
    }
    None
}
