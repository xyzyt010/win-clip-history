# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-19

### Added

- **Settings sheet (three-dot menu)** next to the header close button:
  opens an in-widget settings page with the app logo and version, a
  **Launch on startup** toggle (writes/removes `~/.config/autostart/win-clip-history.desktop`,
  respecting any system-wide `.deb` autostart entry), a **Paste on select**
  toggle (persisted in `settings.json`; off = copy to clipboard only), and
  a **Quit Clipboard History** button.
- **New app logo / icon**: a minimal clipboard + clock fusion in the grey
  palette, used as the window icon (`_NET_WM_ICON`), desktop-menu icon,
  and settings header.
- **Release packaging**: native Debian/Ubuntu/Mint `.deb`
  (`packaging/build-deb.sh`, includes `/etc/xdg/autostart` and desktop/icon
  files) and portable `.AppImage` (`packaging/build-appimage.sh`), built by
  `packaging/build-release.sh` and the updated GitHub release workflow.

### Fixed

- **Hotkey key-repeat no longer pollutes the filter**: when Super+Shift+V
  was pressed for real (keys still held while the panel maps), X11
  key-repeat leaked key events whose Slint text is a control character
  (U+0010) into the widget; the filter became invisible characters and the
  list showed `No matches`. Control characters are now rejected as filter
  input (regression test added).
- **Esc clears a non-empty filter first** and only hides on the second
  press, so a stray typed character can no longer leave the list looking
  empty while the widget stays open.
- **Hotkey toggle no longer gets stuck**: the toggle now checks the real X11
  map state instead of Slint's cached visibility, and re-syncs before
  showing, so a show swallowed by the WM/lock screen can't turn every later
  Super+V press into a no-op hide.
- **Widget stays on top**: `_NET_WM_STATE_ABOVE` is set on X11 (Slint's
  `always-on-top` was not applied by the backend), so the popup is actually
  visible instead of opening buried under the browser/editor.

### Added

- **Rust + Slint widget rebuilt with the Skia renderer** to match the LVGL
  edition on the machine exactly: 456x584 rounded `#0A0B0D` panel, 36px
  header with `Clear all` two-step confirm and Material close icon, 406x136
  cards (`#131416` / hover `#1A1C1F` / selected `#1E2024`, 2px `#C9CDD2`
  selected border), 17px Noto Sans white previews, 14px meta / 13px position
  without bullet separators, 26px Material trash icon, per-card side-gutter
  scrollbar (4px track, 30px/12px clamped thumb, exact wrapped height via
  Flickable), outer 6px scrollbar gutter, centered empty state, no footer.
- **Direct X11 XTEST paste + focus restore**: selecting an entry now sets the
  X11 clipboard in-process (persistent arboard instance), restores input
  focus to the previously focused window, and sends one synthetic paste
  chord (`Ctrl+V` / `Ctrl+Shift+V` for terminals / `Shift+Insert` for xterm)
  over the existing X11 connection — no subprocess, no fixed 180ms sleep.
  Typical timing: clipboard write <0.2ms, paste sent ~1ms. Wayland keeps the
  helper-tool path with a 35ms compositor focus-return delay.
- **Focus capture without subprocesses**: the focused window id + WM_CLASS
  are read directly with x11rb (no xdotool/xprop per show); the widget
  explicitly takes keyboard focus after showing (retrying until mapped) so
  clicks and keyboard navigation work on the first press.
- **Self-driven header drag on X11**: the widget moves its own window
  following the absolute pointer position instead of relying on the window
  manager's `_NET_WM_MOVERESIZE` handshake (which some window managers
  ignore, leaving the widget unmovable). Wayland keeps the compositor's
  native move. The drag area no longer overlaps the header buttons.
- **Window dragging**: `WindowMoveArea` over the header moves the borderless
  widget under X11/Wayland window managers.
- `--toggle` / `--show` on a fresh start now show the widget immediately on
  the very first press (previously a fresh `--toggle` started hidden, so the
  first `Super+Shift+V` did nothing). The control socket is bound before the
  UI is created, removing the startup race; plain no-arg startup/autostart
  still starts hidden, and the menu entry uses `--toggle`.
- **Fast, efficient rendering**: the list is virtualized to 6 reusable
  `ClipCard` instances (only the visible rows are shaped/rendered) and a
  repeated show skips rebuilding the model when the history hash is
  unchanged. On a real XFCE session a fresh `--toggle` maps the 50-entry
  widget in ~125-140 ms (including process startup); subsequent shows are
  near-instant.
- **Position persistence**: the widget remembers the position it was dragged
  to and restores it on the next show (some X11 window managers reset
  unmapped/remapped windows). X11 scale is pinned to 1.0 by default so the
  physical layout stays exactly 456x584 even at `Xft.dpi=106`; export
  `WINIT_X11_SCALE_FACTOR` to opt into HiDPI scaling.
- `WIN_CLIP_TIMING=1` logs clipboard/paste timings; `WIN_CLIP_NO_INJECT=1`
  copy-only mode retained.
- Size-optimized release profile (`opt-level = "z"`, fat LTO, stripped,
  panic abort): ~14.4 MB vs ~23 MB before, limited by statically linked Skia.
- Selecting an entry now also pastes it directly into the focused app
  (ydotool/uinput → xdotool on X11 fallback, wtype → ydotool on Wayland), in
  addition to making it the latest clipboard text. Opt out with
  `WIN_CLIP_NO_INJECT=1`; force a backend with `WIN_CLIP_INJECT_TOOL`.
- Proper custom scrollbar for the outer list (visible track + draggable
  thumb), plus a per-card scroll-position thumb inside every entry card.

### Changed

- Header drag moves the widget; clear button right edge sits just left of the
  close button and grows leftwards to 134px when armed for "Confirm clear?".
- Filtering and list scrolling follow LVGL behaviour: `Up`/`Down`, `PgUp`/
  `PgDn`, wheel scrolls a card first then passes residual delta to the list,
  wheel over a card gutter scrolls the list, outer/card scrollbar thumbs
  highlight on hover/drag, `Esc`/close restore focus to the previous app.
- Selecting an entry moves it to the top after the paste has been dispatched
  so history disk I/O never delays the paste.
- Per-item delete uses the Material Symbols outlined trash icon (26px) and
  the header close button uses the Material Symbols close icon (24px);
  previews are larger 17px Noto Sans text with meta 14px / position 13px and
  no bullet separators.
- README/CHANGELOG updated for the Skia widget; menu entry uses `--toggle`,
  autostart entry uses the hidden no-arg form.

### Fixed

- First `Super+Shift+V` press when the widget was not already running now
  opens the widget instead of silently starting a hidden daemon.
- Mouse clicks no longer depend on the window manager having focused the
  bindingless panel first; focus is restored deterministically after hiding.
- Meta line positions, header vertical alignment, line height and clear-button
  placement match the LVGL widget to within 1px.

## [0.1.0] - 2026-12-13

First public release of **win-clip-history**, the first project of the
simplex-ss organisation.

### Added

- Windows Win+V-style clipboard history widget for Linux (X11 & Wayland),
  written in Rust + Slint.
- Stores the last 50 copied text entries, de-duplicated (re-copying moves an
  entry to the top), persisted to
  `~/.local/share/win-clip-history/history.json`.
- Floating minimal widget: dark-grey theme, large readable previews, per-item
  scrolling to read the full text of any entry.
- Clear All with two-step confirm, per-item delete, close button.
- Keyboard support (arrows, Enter, Esc, PgUp/PgDn) and type-to-filter.
- Super+V toggle: direct X11 grab where free, automatic binding on Xfce
  (xfconf) and GNOME (gsettings) via `install.sh`.
- Wayland clipboard support via `wl-clipboard` (`wl-paste`/`wl-copy`), with
  `xclip`/`xsel` fallbacks on X11.
- Native text rendering through the desktop's fontconfig (`sans-serif`), so
  the widget uses each distro's native UI font.
- `install.sh --install-deps` for Debian/Ubuntu/Mint, Fedora/RHEL, Arch, and
  openSUSE.
- Release binaries for Linux `x86_64` and `aarch64` built by GitHub Actions.
