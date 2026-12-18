#!/usr/bin/env bash
# Build a portable .AppImage for the current architecture.
# Usage: packaging/build-appimage.sh [--no-build]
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
  x86_64)  APP_ARCH=x86_64 ;;
  aarch64|arm64) APP_ARCH=aarch64 ;;
  *) echo "error: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
APPDIR="$WORK/WinClipHistory.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps"

install -m 0755 "$BIN" "$APPDIR/usr/bin/win-clip-history"
install -m 0644 win-clip-history.desktop "$APPDIR/win-clip-history.desktop"
install -m 0644 win-clip-history.desktop \
  "$APPDIR/usr/share/applications/win-clip-history.desktop"
install -m 0644 packaging/win-clip-history.svg "$APPDIR/win-clip-history.svg"
install -m 0644 packaging/win-clip-history.svg \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps/win-clip-history.svg"
ln -sf win-clip-history.svg "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/win-clip-history" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

CACHE="packaging/.cache"
TOOL="$CACHE/appimagetool-${APP_ARCH}.AppImage"
if [[ ! -x "$TOOL" ]]; then
  mkdir -p "$CACHE"
  URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${APP_ARCH}.AppImage"
  echo "==> downloading appimagetool (${APP_ARCH})"
  curl -fsSL --retry 3 -o "$TOOL" "$URL"
  chmod +x "$TOOL"
fi

mkdir -p dist
OUT="dist/win-clip-history-${VERSION}-${APP_ARCH}.AppImage"
rm -f "$OUT"
# APPIMAGE_EXTRACT_AND_RUN allows appimagetool to work without FUSE (containers/CI).
ARCH="$APP_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" "$APPDIR" "$OUT" >/dev/null
chmod +x "$OUT"
echo "built $OUT"
