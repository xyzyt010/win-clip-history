# win-clip-history

[![CI](https://github.com/simplex-ss/win-clip-history/actions/workflows/ci.yml/badge.svg)](https://github.com/simplex-ss/win-clip-history/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/simplex-ss/win-clip-history)](https://github.com/simplex-ss/win-clip-history/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A Windows **Win+V**-style clipboard history widget for Linux, written in
**Rust + Slint**. Press `Super+V` anywhere, see your last **50** copied texts
in a minimal floating widget, and pick one with the mouse or keyboard —
selecting an entry **both** makes it your latest clipboard text **and** types
it directly into the app you were using, at the lowest level available
(`ydotool`/kernel-uinput or `xdotool` on X11, `wtype` on Wayland).

![win-clip-history widget](docs/screenshot.png)

## Features

- **Last 50 copies, de-duplicated** — re-copying an old entry moves it to the
  top instead of creating a duplicate. History persists on disk and survives
  restarts (`~/.local/share/win-clip-history/history.json`).
- **Minimal floating widget** — borderless, always-on-top, dark-grey
  (`#111214`) panel with large, bright, easy-to-read text. No app-window
  chrome.
- **Every entry is fully readable** — scroll inside any card with the mouse
  wheel to read its entire text, however long. The list has a proper
  draggable scrollbar, and each card shows its own scroll-position thumb.
- **Instant paste on select** — choosing an entry copies it, then sends a
  single paste chord (`Ctrl+V`, `Ctrl+Shift+V` in terminals, `Shift+Insert`
  in xterm; chosen from the focused window captured before the panel
  showed) via `ydotool`/`wtype`/`xdotool`, falling back to character typing
  only if the chord fails. Prefer copy-only? Run the daemon with
  `WIN_CLIP_NO_INJECT=1`; force behaviour with `WIN_CLIP_PASTE_METHOD=chord|type`
  or a backend with `WIN_CLIP_INJECT_TOOL=wtype|ydotool|xdotool`.
- **Clear all** (with a two-step confirm) and **per-item delete (×)**, plus a
  close button.
- **Keyboard-first** — `↑`/`↓` move, `Enter` pastes the selection, `Esc`
  closes, `PgUp`/`PgDn` jump by five. Start typing to filter the list.
- **Native text rendering** — uses your distro's system font via fontconfig
  (`sans-serif`): Inter/Noto on Ubuntu & Mint, Cantarell on Fedora, Noto on
  Arch/openSUSE, and so on.
- **X11 & Wayland** — clipboard via `arboard`/`xclip`/`xsel` on X11 and
  `wl-clipboard` (`wl-paste`/`wl-copy`) on Wayland (Hyprland, sway, …).
- **All major distros, both architectures** — Debian/Ubuntu/Mint, Fedora,
  Arch, and openSUSE are handled by `install.sh --install-deps`; release
  builds are published for `x86_64` and `aarch64`.

## Install

### Prebuilt release (x86_64 / arm64)

Download the tarball for your architecture from
[Releases](https://github.com/simplex-ss/win-clip-history/releases), verify it
against `SHA256SUMS`, then:

```bash
uname -m                                   # x86_64 or aarch64
tar -xzf win-clip-history-vX.Y.Z-linux-$(uname -m).tar.gz
cd win-clip-history-vX.Y.Z-linux-$(uname -m)
install -m 0755 win-clip-history ~/.local/bin/
install -m 0644 win-clip-history.desktop ~/.local/share/applications/
mkdir -p ~/.config/autostart
install -m 0644 win-clip-history.desktop ~/.config/autostart/
win-clip-history &
```

Then bind `Super+V` to `win-clip-history --toggle` in your desktop's keyboard
shortcut settings (or use `install.sh` from source, which does it for you on
Xfce and GNOME — see below).

### From source (recommended — sets up the shortcut for you)

```bash
git clone https://github.com/simplex-ss/win-clip-history.git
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
| Open/close the widget | `Super+V` (bound automatically on Xfce/GNOME; on other desktops bind `win-clip-history --toggle` manually) |
| Choose an entry | Click it, or `↑`/`↓` + `Enter` — the text is copied **and** typed into your app |
| Read a long entry fully | Mouse-wheel while hovering its card |
| Delete one entry | Click the `×` on its card |
| Delete everything | **Clear all** → **Confirm clear?** (your current clipboard is kept) |
| Filter | Just start typing while open; `Backspace` edits, `Esc` closes |
| Paste the chosen entry | `Ctrl+V` anywhere |

Command line:

```bash
win-clip-history           # run the watcher daemon (panel hidden)
win-clip-history --show    # show the panel
win-clip-history --toggle  # toggle the panel
win-clip-history --hide    # hide the panel
win-clip-history --no-hotkey --no-watcher --version --help
```

It autostarts at login via `~/.config/autostart/` (remove that file, or use
`NO_AUTOSTART=1 ./install.sh`, to opt out).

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
  `win-clip-history --toggle`. On Xfce, a `BadAccess` grab warning in
  `~/.local/share/win-clip-history/daemon.log` is expected and harmless:
  `xfsettingsd` owns Super grabs, so the xfconf binding is what opens it.
- **New copies don't appear** — make sure a clipboard tool is installed
  (`xclip -version`, `wl-paste --version`) and the daemon log shows no errors.
- **Old binary still running** — `install.sh` stops the old daemon before
  replacing the binary; if in doubt, restart it with `win-clip-history &`.

## Development

```bash
cargo test                 # history logic tests (dedup, 50-cap, clear, delete…)
cargo build --release      # binary: target/release/win-clip-history
./install.sh --no-build    # install an existing release build
```

Project layout: `src/main.rs` (daemon, single-instance socket, hotkey wiring),
`src/history.rs` (store), `src/clipboard.rs` (X11/Wayland backends),
`src/hotkey.rs` (X11 Super+V grab), `src/ui/app.slint` (the widget).
See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT — see [LICENSE](LICENSE). First project of the
[simplex-ss](https://github.com/simplex-ss) organisation.
