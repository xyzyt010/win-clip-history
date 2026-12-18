#!/usr/bin/env bash
# Build a native Debian/Ubuntu/Mint .deb package for the current architecture.
# Usage: packaging/build-deb.sh [--no-build]
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
BIN="target/release/win-clip-history"

if [[ "${1:-}" != "--no-build" && ! -x "$BIN" ]]; then
  cargo build --release --locked
fi
if [[ ! -x "$BIN" ]]; then
  echo "error: $BIN not found — run cargo build --release --locked first" >&2
  exit 1
fi

case "$(uname -m)" in
  x86_64)  DEB_ARCH=amd64 ;;
  aarch64|arm64) DEB_ARCH=arm64 ;;
  *) echo "error: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" \
  "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/scalable/apps" \
  "$STAGE/usr/share/doc/win-clip-history" \
  "$STAGE/etc/xdg/autostart"
chmod 0755 "$STAGE" "$STAGE/DEBIAN" "$STAGE/usr" "$STAGE/usr/bin" "$STAGE/usr/share" \
  "$STAGE/usr/share/applications" "$STAGE/usr/share/icons" \
  "$STAGE/usr/share/icons/hicolor" "$STAGE/usr/share/icons/hicolor/scalable" \
  "$STAGE/usr/share/icons/hicolor/scalable/apps" \
  "$STAGE/usr/share/doc" "$STAGE/usr/share/doc/win-clip-history" \
  "$STAGE/etc" "$STAGE/etc/xdg" "$STAGE/etc/xdg/autostart"

install -m 0755 "$BIN" "$STAGE/usr/bin/win-clip-history"
install -m 0644 win-clip-history.desktop \
  "$STAGE/usr/share/applications/win-clip-history.desktop"
install -m 0644 packaging/win-clip-history.svg \
  "$STAGE/usr/share/icons/hicolor/scalable/apps/win-clip-history.svg"
install -m 0644 packaging/win-clip-history-autostart.desktop \
  "$STAGE/etc/xdg/autostart/win-clip-history.desktop"
install -m 0644 README.md "$STAGE/usr/share/doc/win-clip-history/README.md"
install -m 0644 LICENSE "$STAGE/usr/share/doc/win-clip-history/copyright"
gzip -9nc CHANGELOG.md > "$STAGE/usr/share/doc/win-clip-history/changelog.Debian.gz"
chmod 0644 "$STAGE/usr/share/doc/win-clip-history/changelog.Debian.gz"

INSTALLED_SIZE=$(du -sk "$STAGE" | cut -f1)
cat > "$STAGE/DEBIAN/control" <<EOF
Package: win-clip-history
Version: $VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Installed-Size: $INSTALLED_SIZE
Maintainer: simplex-ss contributors <noreply@github.com>
Depends: libc6 (>= 2.39), libfontconfig1 (>= 2.12.6), libfreetype6 (>= 2.2.1), libstdc++6 (>= 4.1.1), libgcc-s1, libexpat1, libpng16-16t64, libbrotli1, libbz2-1.0, zlib1g
Recommends: xclip | xsel, wl-clipboard
Description: Windows Win+V-style clipboard history widget for Linux
 A minimal floating clipboard-history widget for Linux written in
 Rust + Slint and rendered with Skia. Press Super+V to see the last
 50 copied texts; click an entry or press Enter to copy and paste it
 instantly. Includes a settings sheet (three-dot menu) with a
 launch-on-startup toggle.
EOF
chmod 0644 "$STAGE/DEBIAN/control"

mkdir -p dist
OUT="dist/win-clip-history_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT" >/dev/null
echo "built $OUT"
