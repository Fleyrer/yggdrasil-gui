#!/usr/bin/env bash
# Builds Yggdrasil GUI: an AppImage on Linux, an installer (.exe) on Windows (run it from Git Bash).
# Fetches the official yggdrasil binary, snapshots the public peer list, tests, then runs the Tauri bundler.
set -euo pipefail
cd "$(dirname "$0")"
VER="${YGG_VERSION:-0.5.16}"
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) OS=windows ;; *) OS=linux ;; esac
case "$OS-$(uname -m)" in
  linux-x86_64) ARCH=amd64 ;; linux-aarch64) ARCH=arm64 ;; windows-x86_64) ARCH=x64 ;;
  *) echo "unsupported platform" >&2; exit 1 ;;
esac
# this binary ends up running as root / administrator: only ship the exact release we checked
case "$VER-$ARCH" in
  0.5.16-amd64) SUM=655c09950f5b8d98d5d1144f82553da422119f25d0b892e533c3b88e23169309 ;;
  0.5.16-arm64) SUM=d55f4c9972420da188fb692d7f6c25533cc2977f3f4548f461cb90ce2448f186 ;;
  0.5.16-x64) SUM=ed3f2cbfbc0785ec51dd1ab14489e064aeb69dcf90ac95066c6cdd8d6d5f155c ;; # the .msi
  *) echo "no checksum pinned for yggdrasil $VER ($ARCH): add its sha256 to build.sh" >&2; exit 1 ;;
esac

R=src-tauri/resources
mkdir -p "$R"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT

URL="https://github.com/yggdrasil-network/yggdrasil-go/releases/download/v$VER/yggdrasil-$VER-$ARCH"
if [ "$OS" = windows ]; then
  if ! "$R/yggdrasil.exe" -version 2>/dev/null | grep -q "$VER"; then
    echo "==> Downloading yggdrasil $VER ($ARCH)"
    curl -fsSL -o "$T/y.msi" "$URL.msi"
    echo "$SUM  $T/y.msi" | sha256sum -c --quiet
    7z x -y -o"$T/msi" "$T/y.msi" >/dev/null # the MSI holds Yggdrasil(.exe) and Wintun(.dll), the TUN driver
    cp "$T/msi/Yggdrasil" "$R/yggdrasil.exe"
    cp "$T/msi/Wintun" "$R/wintun.dll"
  fi
elif ! "$R/yggdrasil" -version 2>/dev/null | grep -q "$VER"; then
  echo "==> Downloading yggdrasil $VER ($ARCH)"
  curl -fsSL -o "$T/y.deb" "$URL.deb"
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
[ "$OS" = windows ] || python3 -I tests/test_plugin.py # the NetworkManager plugin is Linux-only
(cd src-tauri && cargo test --release --quiet)

mkdir -p dist
if [ "$OS" = windows ]; then
  echo "==> Building the Windows installer"
  (cd src-tauri && cargo tauri build) # targets from tauri.windows.conf.json
  find src-tauri/target/release/bundle/nsis -maxdepth 1 -name '*.exe' -exec cp -v {} dist/ \;
else
  echo "==> Building AppImage"
  (cd src-tauri && NO_STRIP=true cargo tauri build --bundles appimage)
  find src-tauri/target/release/bundle/appimage -maxdepth 1 -name '*.AppImage' -exec cp -v {} dist/ \;
  echo "    Runs only on systems with $(getconf GNU_LIBC_VERSION) or newer. To share it, use the one built by CI (glibc 2.35)."
fi
