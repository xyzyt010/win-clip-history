# win-clip-history

[![CI](https://github.com/xyzyt010/win-clip-history/actions/workflows/ci.yml/badge.svg)](https://github.com/xyzyt010/win-clip-history/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/xyzyt010/win-clip-history)](https://github.com/xyzyt010/win-clip-history/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A Windows **Win+V**-style clipboard history widget for Linux, written in
**Rust + Slint** and rendered with **Skia** for the highest-quality
anti-aliased 2D and text output. Press `Super+V` (or `Super+Shift+V` if you
bind it) anywhere, see your last **50** copied texts in a minimal floating
widget, and pick one with a single left click or with `↑`/`↓` + `Enter`.
Selecting an entry **both** makes it your latest clipboard text **and** pastes
it instantly into the app you were using — on X11 via a direct in-process
XTEST paste chord (sub-millisecond, no helper process or typed characters),
with `ydotool`/`wtype` fallbacks on Wayland.

The widget geometry, palette, fonts, per-card scrollbars, outer scrollbar and
behaviour match the LVGL edition of the widget on this machine: 456x584
rounded panel, `#0A0B0D` background, `#131416` cards, 17px white previews,
26px Material trash icon, header drag to move, no footer.

![win-clip-history widget](docs/screenshot.png)

## Features

- **Last 50 copies, de-duplicated** — re-copying an old entry moves it to the
  top instead of creating a duplicate. History persists on disk and survives
  restarts (`~/.local/share/win-clip-history/history.json`).
- **Minimal floating widget** — borderless, always-on-top, layered dark greys
  with large, bright, easy-to-read text (17px previews) and crisp Skia
  rendering. Drag the header to move it freely; no app-window chrome.
- **Every entry is fully readable** — scroll inside any card with the mouse
  wheel (leftover scroll carries on to the list), or drag that card's own
  scrollbar thumb in the side gutter so the bar never covers text. The list
  has a matching draggable outer scrollbar.
- **Instant paste on select** — a single left click or `Enter` copies the
  entry and immediately pastes it with one chord (`Ctrl+V`,
  `Ctrl+Shift+V` in terminals, `Shift+Insert` in xterm; chosen from the
  focused window captured before the panel opened). On X11 this is a direct
  in-process XTEST key chord (typically ~1ms from click to send), plus focus
  restoration to the previous window. Prefer copy-only? Run the daemon with
  `WIN_CLIP_NO_INJECT=1`; force behaviour with `WIN_CLIP_PASTE_METHOD=chord|type`
  or a backend with `WIN_CLIP_INJECT_TOOL=wtype|ydotool|xdotool`.
- **First press always works** — a fresh `--toggle` / `--show` invocation
  shows the widget immediately (it never starts hidden waiting for a second
  press), and the daemon binds its control socket before creating the UI.
  The widget also explicitly takes keyboard focus on X11, so arrows, `Enter`
  and type-to-filter work right away.
- **Settings sheet** — click the three-dot menu next to the close icon to
  toggle **Launch on startup** (autostart at login), toggle **Paste on
  select** (off = copy to clipboard only), view the version, or quit the
  background daemon.
- **Clear all** (two-step confirm button) and **per-item delete** (Material
  trash icon), plus a Material close icon.
- **Clipboard + clock logo** — a minimal grey clipboard-and-time fusion icon
  used as the window icon, desktop-menu icon and settings header.
- **Keyboard-first** — `↑`/`↓` move, `Enter` pastes the selection, `Esc`
  closes (returning focus), `PgUp`/`PgDn` jump by five. Start typing to
  filter the list.
- **Native text rendering** — Noto Sans via fontconfig/Skia with system font
  fallback; dynamic-size icons are vector SVGs rasterized at exact display
  size.
- **X11 & Wayland** — clipboard via `arboard`/`xclip`/`xsel` on X11 and
  `wl-clipboard` (`wl-paste`/`wl-copy`) on Wayland (Hyprland, sway, …).
- **All major distros, both architectures** — Debian/Ubuntu/Mint, Fedora,
  Arch, and openSUSE are handled by `install.sh --install-deps`; release
  builds are published for `x86_64` and `aarch64`.

## Install

### Prebuilt release (x86_64 / arm64)

Download the package for your architecture from
[Releases](https://github.com/xyzyt010/win-clip-history/releases), verify it
against `SHA256SUMS`, then pick one:

**Debian / Ubuntu / Linux Mint (native `.deb`)** — installs the binary,
desktop entry, icon and login autostart:

```bash
sudo apt install ./win-clip-history_0.2.0_amd64.deb
```

**Any Linux distro (portable `.AppImage`)** — no installation or root needed:

```bash
chmod +x win-clip-history-0.2.0-x86_64.AppImage
./win-clip-history-0.2.0-x86_64.AppImage --toggle
```

**Tarball (manual install):**

```bash
uname -m                                   # x86_64 or aarch64
tar -xzf win-clip-history-0.2.0-linux-$(uname -m).tar.gz
cd win-clip-history-0.2.0-linux-$(uname -m)
install -m 0755 win-clip-history ~/.local/bin/
install -m 0644 win-clip-history.desktop ~/.local/share/applications/
install -Dm644 win-clip-history.svg \
  ~/.local/share/icons/hicolor/scalable/apps/win-clip-history.svg
mkdir -p ~/.config/autostart
# Autostart runs the daemon hidden (no args); the menu entry uses --toggle.
sed 's|^Exec=.*|Exec=win-clip-history|' win-clip-history.desktop \
  > ~/.config/autostart/win-clip-history.desktop
win-clip-history &
```

Then bind `Super+V` (and optionally `Super+Shift+V`) to
`win-clip-history --toggle` in your desktop's keyboard shortcut settings (or
use `install.sh` from source, which does it for you on Xfce and GNOME — see
below). The three-dot settings menu also lets you enable/disable
launch-on-startup at any time.

### From source (recommended — sets up the shortcut for you)

```bash
git clone https://github.com/xyzyt010/win-clip-history.git
cd win-clip-history
./install.sh --install-deps   # installs distro build deps, builds, installs,
                              # binds Super+V on Xfce/GNOME, enables autostart
```

`--install-deps` supports Debian/Ubuntu/Mint (`apt`), Fedora/RHEL (`dnf`),
Arch/Manjaro (`pacman`), and openSUSE (`zypper`). Without it, install the
[dependencies](#dependencies) manually and run `./install.sh`.

You need a Rust toolchain first if you don't have one:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

## Dependencies

Build (per distro family — `install.sh --install-deps` does this):

| Family | Packages |
|---|---|
| Debian/Ubuntu/Mint | `build-essential pkg-config libssl-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-randr0-dev libxkbcommon-dev libfontconfig1-dev libwayland-dev libegl1-mesa-dev libgl1-mesa-dev libxi-dev` |
| Fedora/RHEL | `gcc gcc-c++ make pkgconf-pkg-config openssl-devel libX11-devel libxcb-devel libxkbcommon-devel wayland-devel mesa-libEGL-devel mesa-libGL-devel fontconfig-devel libXi-devel` |
| Arch/Manjaro | `base-devel pkgconf openssl libx11 libxcb libxkbcommon wayland mesa fontconfig libxi` |
| openSUSE | `gcc gcc-c++ make pkg-config libopenssl-devel xorg-x11-libX11-devel libxcb-devel libxkbcommon-devel wayland-devel Mesa-libEGL1 Mesa-libGL1 fontconfig-devel` |

Runtime: one clipboard tool is enough — `xclip` or `xsel` (X11) and/or
`wl-clipboard` (Wayland). All are pulled in by `--install-deps`.

## Usage

| Action | How |
|---|---|
| Open/close the widget | `Super+V` (bound automatically on Xfce/GNOME; on other desktops bind `win-clip-history --toggle` manually — you can bind `Super+Shift+V` to the same command) |
| Choose an entry | Single left click it, or `↑`/`↓` + `Enter` — the text is copied **and** pasted into your app immediately |
| Read a long entry fully | Mouse-wheel over its card, or drag its side-gutter scrollbar thumb |
| Move the widget | Drag the header (title/count area) |
| Delete one entry | Click the Material trash icon on its card |
| Delete everything | **Clear all** → **Confirm clear?** (your current clipboard is kept) |
| Filter | Just start typing while open; `Backspace` edits, `Esc` closes |
| Close | `Esc` or the header close icon (focus returns to your app) |

Command line:

```bash
win-clip-history           # start the watcher daemon hidden in the background
                           # (or toggle if an instance is already running)
win-clip-history --show    # show the panel (starts & shows if not running)
win-clip-history --toggle  # toggle; if not running, starts & shows on the FIRST press
win-clip-history --hide    # hide the panel
win-clip-history --no-hotkey --no-watcher --version --help
```

It autostarts at login via `~/.config/autostart/` (or the system-wide
`/etc/xdg/autostart/win-clip-history.desktop` installed by the `.deb`) using
the hidden daemon form. You can enable/disable it any time from the
three-dot **Settings** sheet; to opt out during a source install use
`NO_AUTOSTART=1 ./install.sh`.
The application-menu entry uses `win-clip-history --toggle`, so it also works
before the daemon has started. `install.sh` updates both entries accordingly.

## Wayland notes

- On wlroots compositors (Hyprland, sway, …) clipboard reading/writing works
  through `wl-clipboard`. Bind `Super+V` to `win-clip-history --toggle` in
  your compositor config, e.g. Hyprland: `bind = SUPER, V, exec, win-clip-history --toggle`.
- GNOME's Wayland session restricts wlr-data-control, so clipboard watching
  there is best-effort; the widget and shortcut still work, and X11/XWayland
  sessions are fully supported.
- There is no portable global key grab on Wayland, which is why the desktop
  shortcut binding is the supported trigger there.

## Uninstall

```bash
pkill -x win-clip-history || true   # stop the daemon (name may be truncated)
rm -f ~/.local/bin/win-clip-history
rm -f ~/.local/share/applications/win-clip-history.desktop
rm -f ~/.config/autostart/win-clip-history.desktop
rm -rf ~/.local/share/win-clip-history   # history + logs
```

Also remove the `Super+V` custom shortcut in your desktop settings if you
added one.

## Privacy

History is stored as plain JSON under your home directory and is readable by
any process running as your user. The app makes **no network connections**.
Don't copy secrets you wouldn't leave in a text file.

## Troubleshooting

- **Panel doesn't open with Super+V** — check the daemon is running
  (`pgrep -af win-clip-history`) and that the shortcut is bound to
  `win-clip-history --toggle`. A fresh `--toggle` starts the daemon and shows
  the widget immediately. On Xfce, a `BadAccess` grab warning in
  `~/.local/share/win-clip-history/daemon.log` is expected and harmless:
  `xfsettingsd` owns Super grabs, so the xfconf binding is what opens it.
- **New copies don't appear** — make sure a clipboard tool is installed
  (`xclip -version`, `wl-paste --version`) and the daemon log shows no errors.
- **Old binary still running** — `install.sh` stops the old daemon before
  replacing the binary; if in doubt, restart it with `win-clip-history &`.
- **Binary size** — the release build strips symbols and uses
  `opt-level = "z"` + fat LTO. It is ~14 MB because Slint's Skia renderer
  statically links Skia itself; a sub-5 MB binary is not possible with full
  Skia. For comparison the previous femtovg build was ~23 MB.

## Development

```bash
cargo test                 # history + clipboard classification tests
cargo build --release      # binary: target/release/win-clip-history
./install.sh --no-build    # install an existing release build
```

Project layout: `src/main.rs` (daemon, single-instance socket, hotkey wiring),
`src/history.rs` (store), `src/clipboard.rs` (X11/Wayland clipboard, direct
XTEST paste + focus snapshot/restore, Wayland helper fallbacks),
`src/hotkey.rs` (X11 Super+V grab), `src/ui/app.slint` (the Skia widget).
See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT — see [LICENSE](LICENSE). First project of the
[simplex-ss](https://github.com/simplex-ss) organisation.
