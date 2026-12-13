# Contributing

Thanks for your interest in **win-clip-history**!

## Development setup

You need a Rust toolchain and the distro build dependencies listed in the
README (or run `./install.sh --install-deps` first):

```bash
cargo build --release
cargo test
./install.sh --no-build
```

## Guidelines

- Keep changes focused; open an issue before large features.
- `cargo test` must pass, and new history/clipboard logic needs tests.
- The UI is intentionally grey-only and minimal — please keep new UI elements
  consistent with `src/ui/app.slint` (no colour accents).
- Test on a real X11 session when you touch clipboard or hotkey code; if you
  change Wayland behaviour, test on a wlroots compositor (Hyprland/sway) too.
- Run `cargo fmt` before submitting.

## Reporting bugs

Please include your distro, desktop environment, display server
(`echo $XDG_SESSION_TYPE`), and the daemon log tail
(`~/.local/share/win-clip-history/daemon.log`).
