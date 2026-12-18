#!/usr/bin/env bash
# Install win-clip-history: optionally install distro build dependencies,
# build, copy binary + desktop entry, bind Super+V, enable autostart.
#
# Usage:
#   ./install.sh                  build + install everything
#   ./install.sh --install-deps   also install build/runtime deps for your
#                                 distro (Debian/Ubuntu/Mint, Fedora, Arch,
#                                 openSUSE) with apt/dnf/pacman/zypper
#   ./install.sh --no-build       reuse existing target/release binary
#   NO_AUTOSTART=1 ./install.sh   skip autostart entry
set -euo pipefail
cd "$(dirname "$0")"

export PATH="$HOME/.cargo/bin:$PATH"

INSTALL_DEPS=0
for arg in "$@"; do
  [[ "$arg" == "--install-deps" ]] && INSTALL_DEPS=1
done

# --------------------------------------------------------------------------
# Distro build dependencies (major distros, glibc-based, x86_64/aarch64)
# --------------------------------------------------------------------------
install_build_deps() {
  local id="" id_like=""
  if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    id="${ID:-}"
    id_like="${ID_LIKE:-}"
  fi
  local sudo=""
  if [[ "$EUID" -ne 0 ]] && command -v sudo >/dev/null 2>&1; then
    sudo="sudo"
  fi

  case "$id $id_like" in
    *ubuntu*|*debian*|*linuxmint*|*pop*|*elementary*|*zorin*|*kali*|*raspbian*)
      echo "==> installing build dependencies with apt (Debian/Ubuntu family)"
      $sudo apt-get update
      $sudo apt-get install -y \
        build-essential pkg-config libssl-dev \
        libx11-dev libx11-xcb-dev libxcb1-dev libxcb-render0-dev \
        libxcb-shape0-dev libxcb-randr0-dev libxkbcommon-dev \
        libfontconfig1-dev libwayland-dev libegl1-mesa-dev libgl1-mesa-dev \
        libxi-dev xclip xsel wl-clipboard
      ;;
    *fedora*|*rhel*|*centos*|*rocky*|*alma*|*nobara*)
      echo "==> installing build dependencies with dnf (Fedora/RHEL family)"
      $sudo dnf install -y \
        gcc gcc-c++ make pkgconf-pkg-config openssl-devel \
        libX11-devel libxcb-devel libxkbcommon-devel wayland-devel \
        mesa-libEGL-devel mesa-libGL-devel fontconfig-devel libXi-devel \
        xclip xsel wl-clipboard
      ;;
    *arch*|*manjaro*|*endeavouros*|*garuda*|*cachyos*)
      echo "==> installing build dependencies with pacman (Arch family)"
      $sudo pacman -Syu --needed --noconfirm \
        base-devel pkgconf openssl libx11 libxcb libxkbcommon wayland \
        mesa fontconfig libxi xclip xsel wl-clipboard
      ;;
    *opensuse*|*suse*|*leap*|*tumbleweed*)
      echo "==> installing build dependencies with zypper (openSUSE family)"
      $sudo zypper --non-interactive install \
        gcc gcc-c++ make pkg-config libopenssl-devel \
        xorg-x11-libX11-devel libxcb-devel libxkbcommon-devel \
        wayland-devel Mesa-libEGL1 Mesa-libGL1 fontconfig-devel \
        xclip xsel wl-clipboard
      ;;
    *)
      echo "error: unsupported distro for --install-deps (ID=${id:-unknown})." >&2
      echo "Install equivalent packages manually (see README 'Dependencies'):" >&2
      echo "  C/C++ toolchain, pkg-config, OpenSSL, libX11, libxcb, libxkbcommon," >&2
      echo "  wayland, Mesa EGL/GL, fontconfig, libXi, plus xclip/xsel and wl-clipboard" >&2
      exit 1
      ;;
  esac
}

if [[ "$INSTALL_DEPS" == "1" ]]; then
  install_build_deps
fi

# --------------------------------------------------------------------------
# Build
# --------------------------------------------------------------------------
if [[ "${1:-}" != "--no-build" && "${2:-}" != "--no-build" ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found. Install Rust first:" >&2
    echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    exit 1
  fi
  echo "==> cargo build --release"
  cargo build --release
fi

BIN_SRC="target/release/win-clip-history"
if [[ ! -x "$BIN_SRC" ]]; then
  echo "error: $BIN_SRC not found — run a build first" >&2
  exit 1
fi

mkdir -p "$HOME/.local/bin" \
         "$HOME/.local/share/applications" \
         "$HOME/.local/share/win-clip-history"

# Stop any running daemon before replacing the binary (it would otherwise
# keep serving the old clipboard selection / hold the old code in memory).
# Match both launch styles: bare `win-clip-history` (autostart/PATH) and
# `$HOME/.local/bin/win-clip-history --toggle` (Super+V shortcut).
DAEMON_RE='(^|/)win-clip-history( |$)'
# Only kill processes whose executable really is the daemon binary —
# this avoids matching shells/scripts whose command line merely
# mentions the name (e.g. `bash -c '...win-clip-history...'`).
daemon_pids() {
  local pid exe
  for pid in $(pgrep -f "$DAEMON_RE" 2>/dev/null || true); do
    exe="$(readlink "/proc/$pid/exe" 2>/dev/null || true)"
    [[ "$(basename "$exe")" == "win-clip-history" ]] && echo "$pid"
  done
}
if [[ -n "$(daemon_pids)" ]]; then
  echo "==> stopping running win-clip-history daemon"
  daemon_pids | xargs -r kill || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    [[ -z "$(daemon_pids)" ]] && break
    sleep 0.3
  done
  daemon_pids | xargs -r kill -9 2>/dev/null || true
fi

echo "==> installing binary to ~/.local/bin/win-clip-history"
install -m 0755 "$BIN_SRC" "$HOME/.local/bin/win-clip-history"

echo "==> installing desktop entry"
install -m 0644 win-clip-history.desktop \
  "$HOME/.local/share/applications/win-clip-history.desktop"

echo "==> installing app icon"
install -d "$HOME/.local/share/icons/hicolor/scalable/apps"
install -m 0644 packaging/win-clip-history.svg \
  "$HOME/.local/share/icons/hicolor/scalable/apps/win-clip-history.svg"
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q "$HOME/.local/share/applications" 2>/dev/null || true
fi

if [[ "${NO_AUTOSTART:-}" != "1" ]]; then
  mkdir -p "$HOME/.config/autostart"
  echo "==> installing autostart entry (~/.config/autostart)"
  # Autostart runs the daemon hidden in the background (no args); the
  # application-menu entry uses --toggle so it also works when no daemon
  # is running yet (starts and shows on the first click).
  sed 's|^Exec=.*|Exec=win-clip-history|' win-clip-history.desktop \
    > "$HOME/.config/autostart/win-clip-history.desktop"
  chmod 0644 "$HOME/.config/autostart/win-clip-history.desktop"
else
  echo "==> skipping autostart (NO_AUTOSTART=1)"
fi

BIND_CMD="$HOME/.local/bin/win-clip-history --toggle"

# Xfce (Linux Mint Xfce) owns Super+key grabs via xfsettingsd, so a direct
# X11 passive grab of Super+V conflicts with it (BadAccess/AlreadyGrabbed).
# Register the same shortcut through Xfce's own system instead — this is
# the reliable Super+V path on Mint Xfce. Guarded: only if xfconf-query
# exists and the binding is not already set to something else.
if command -v xfconf-query >/dev/null 2>&1; then
  existing="$(xfconf-query -c xfce4-keyboard-shortcuts -p '/commands/custom/<Super>v' 2>/dev/null || true)"
  if [[ -z "$existing" ]]; then
    echo "==> binding Super+V via xfconf (xfce4-keyboard-shortcuts)"
    xfconf-query -c xfce4-keyboard-shortcuts -p '/commands/custom/<Super>v' \
      -n -t string -s "$BIND_CMD" || \
      echo "    (could not set xfconf binding; bind Super+V manually — see README)"
  else
    echo "==> Super+V already bound (xfconf): $existing (leaving as-is)"
  fi
fi

# GNOME: register a custom keybinding via gsettings, only on GNOME desktops
# and only if Super+V is not already taken by another custom binding.
if command -v gsettings >/dev/null 2>&1 && \
   { [[ "${XDG_CURRENT_DESKTOP:-}" == *GNOME* ]] || [[ -n "${GNOME_DESKTOP_SESSION_ID:-}" ]]; }; then
  schema="org.gnome.settings-daemon.plugins.media-keys"
  kb_path="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/win-clip-history/"
  if gsettings list-schemas 2>/dev/null | grep -qx "$schema"; then
    current="$(gsettings get "$schema" custom-keybindings 2>/dev/null || echo '@as []')"
    case "$current" in
      *win-clip-history*)
        echo "==> Super+V custom keybinding already registered (GNOME)"
        ;;
      *)
        echo "==> binding Super+V via gsettings (GNOME)"
        inner="${current#\[}"; inner="${inner%\]}"
        if [[ -z "$inner" || "$inner" == "@as "* ]]; then
          new_list="['$kb_path']"
        else
          new_list="[$inner, '$kb_path']"
        fi
        gsettings set "$schema" custom-keybindings "$new_list" 2>/dev/null || true
        gsettings set "$schema.custom-keybinding:$kb_path" binding '<Super>v' 2>/dev/null || true
        gsettings set "$schema.custom-keybinding:$kb_path" command "$BIND_CMD" 2>/dev/null || true
        gsettings set "$schema.custom-keybinding:$kb_path" name 'Clipboard History' 2>/dev/null || true
      ;;
    esac
  fi
fi

echo
echo "Installed. Next steps:"
echo "  1. Log out/in (or just run it now) so autostart picks it up:"
echo "       win-clip-history &"
echo "  2. Press Super+V anywhere to toggle the clipboard history widget."
echo "     (If Super+V is already taken by your desktop, bind it manually:"
echo "      Settings > Keyboard > Shortcuts > Add custom shortcut:"
echo "        Name: Clipboard History   Command: win-clip-history --toggle   Key: Super+V)"
echo "  3. Copy some text, press Super+V, pick an entry — it becomes your"
echo "     current clipboard, paste with Ctrl+V."
echo
echo "History is stored in ~/.local/share/win-clip-history/history.json"
