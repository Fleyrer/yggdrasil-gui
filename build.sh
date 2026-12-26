#!/usr/bin/env bash
# Builds Yggdrasil GUI as an AppImage: fetches the official yggdrasil binary,
# snapshots the public peer list, then runs the Tauri bundler.
set -euo pipefail
cd "$(dirname "$0")"
VER="${YGG_VERSION:-0.5.16}"
case "$(uname -m)" in x86_64) ARCH=amd64 ;; aarch64) ARCH=arm64 ;; *) echo "unsupported arch" >&2; exit 1 ;; esac
# this binary ends up running as root: only ship the exact release we checked
case "$VER-$ARCH" in
  0.5.16-amd64) SUM=655c09950f5b8d98d5d1144f82553da422119f25d0b892e533c3b88e23169309 ;;
  0.5.16-arm64) SUM=d55f4c9972420da188fb692d7f6c25533cc2977f3f4548f461cb90ce2448f186 ;;
  *) echo "no checksum pinned for yggdrasil $VER ($ARCH): add its sha256 to build.sh" >&2; exit 1 ;;
esac

R=src-tauri/resources
mkdir -p "$R"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT

if ! "$R/yggdrasil" -version 2>/dev/null | grep -q "$VER"; then
  echo "==> Downloading yggdrasil $VER ($ARCH)"
  curl -fsSL -o "$T/y.deb" "https://github.com/yggdrasil-network/yggdrasil-go/releases/download/v$VER/yggdrasil-$VER-$ARCH.deb"
  echo "$SUM  $T/y.deb" | sha256sum -c --quiet
  (cd "$T" && ar x y.deb && tar xf data.tar.*)
  install -m755 "$T/usr/bin/yggdrasil" "$R/yggdrasil"
fi

echo "==> Snapshotting public peers"
curl -fsSL -o "$T/peers.tgz" https://codeload.github.com/yggdrasil-network/public-peers/tar.gz/refs/heads/master
tar xzf "$T/peers.tgz" -C "$T"
# one "uri<TAB>region/country" per line
grep -rHoE --include='*.md' --exclude=README.md '`(tls|tcp)://[^`[:space:]]+`' "$T"/public-peers-*/ \
  | sed -E 's#^.*/public-peers-[^/]*/([^/]+)/([^/]+)\.md:`([^`]+)`$#\3\t\1/\2#' | sort -u > "$R/peers.txt"
echo "    $(wc -l < "$R/peers.txt") peers"
[ -s "$R/peers.txt" ] || { echo "peer list is empty" >&2; exit 1; }

echo "==> Testing"
node --test --test-reporter=dot tests/config-form.test.js
python3 -I nm/test_plugin.py

echo "==> Building AppImage"
(cd src-tauri && cargo test --release --quiet && NO_STRIP=true cargo tauri build --bundles appimage)
find src-tauri/target/release/bundle/appimage -name '*.AppImage' -exec cp -v {} . \;
