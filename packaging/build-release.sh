#!/usr/bin/env bash
# Build all release artifacts for the current architecture:
#   dist/win-clip-history_<ver>_<deb-arch>.deb
#   dist/win-clip-history-<ver>-<arch>.AppImage
#   dist/win-clip-history-<ver>-linux-<arch>.tar.gz
# plus dist/SHA256SUMS.
# Usage: packaging/build-release.sh [--no-build]
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
if [[ "${1:-}" != "--no-build" ]]; then
  cargo build --release --locked
fi

packaging/build-deb.sh --no-build
packaging/build-appimage.sh --no-build

ARCH=$(uname -m)
STAGE="win-clip-history-${VERSION}-linux-${ARCH}"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/$STAGE"
install -m 0755 target/release/win-clip-history "$WORK/$STAGE/win-clip-history"
install -m 0644 win-clip-history.desktop "$WORK/$STAGE/"
install -m 0644 packaging/win-clip-history.svg "$WORK/$STAGE/"
install -m 0644 README.md LICENSE CHANGELOG.md "$WORK/$STAGE/"
tar -czf "dist/${STAGE}.tar.gz" -C "$WORK" "$STAGE"

( cd dist && sha256sum win-clip-history* > SHA256SUMS )
ls -lh dist
