# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
