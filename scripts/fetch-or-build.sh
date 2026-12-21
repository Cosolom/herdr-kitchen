#!/bin/sh
# fetch-or-build.sh — herdr [[build]] step for kitchen on Linux and macOS.
#
# Fast path: download the prebuilt binary for this source's version and platform from the
# GitHub release, verify its SHA-256 and install it at target/release/kitchen.
# On any miss (no release for this version, network error, checksum mismatch, unknown
# platform, no curl/wget) build from source with cargo instead.
#
# A private repo's assets need auth: a logged-in `gh` is tried first, then a plain URL.
#
# Overrides (tests, forks): KITCHEN_RELEASE_BASE (release download base URL; skips `gh`),
# KITCHEN_FETCH_VERSION (the release to fetch instead of Cargo.toml's version).
set -u

repo="Cosolom/herdr-kitchen"
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
out="$root/target/release/kitchen"
base="${KITCHEN_RELEASE_BASE:-https://github.com/$repo/releases/download}"

have() { command -v "$1" >/dev/null 2>&1; }

build() {
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  if ! have cargo; then
    echo "kitchen: no prebuilt binary and cargo was not found; install Rust from https://rustup.rs" >&2
    exit 1
  fi
  cd "$root" && exec cargo build --release
}

fallback() {
  echo "kitchen: $1; building from source." >&2
  [ -n "${tmp:-}" ] && rm -rf "$tmp"
  build
}

download() {
  if have curl; then curl -fsSL -o "$2" "$1"
  elif have wget; then wget -q -O "$2" "$1"
  else return 127; fi
}

# The binary and its checksum into $tmp/kitchen and $tmp/kitchen.sha256: through a logged-in
# `gh` first (a private repo's assets need it), then by plain URL.
fetch_assets() {
  if [ -z "${KITCHEN_RELEASE_BASE:-}" ] && have gh && gh auth status >/dev/null 2>&1 \
    && gh release download "v$version" -R "$repo" -p "$asset" -p "$asset.sha256" -D "$tmp" >/dev/null 2>&1; then
    mv "$tmp/$asset" "$tmp/kitchen" && mv "$tmp/$asset.sha256" "$tmp/kitchen.sha256" && return 0
  fi
  download "$base/v$version/$asset" "$tmp/kitchen" && download "$base/v$version/$asset.sha256" "$tmp/kitchen.sha256"
}

sha256_of() {
  if have sha256sum; then sha256sum "$1" | awk '{print $1}'
  elif have shasum; then shasum -a 256 "$1" | awk '{print $1}'
  else return 127; fi
}

case "$(uname -s 2>/dev/null)-$(uname -m 2>/dev/null)" in
  Linux-x86_64|Linux-amd64) triple="x86_64-unknown-linux-gnu" ;;
  Darwin-arm64|Darwin-aarch64) triple="aarch64-apple-darwin" ;;
  *) fallback "no prebuilt binary for $(uname -s) $(uname -m)" ;;
esac

version=${KITCHEN_FETCH_VERSION:-$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml" | head -n 1)}
[ -n "$version" ] || fallback "cannot read the version from Cargo.toml"
asset="kitchen-$version-$triple"
tmp=$(mktemp -d) || fallback "cannot create a temp dir"
fetch_assets || fallback "no release asset $asset"
want=$(awk '{print $1}' "$tmp/kitchen.sha256")
got=$(sha256_of "$tmp/kitchen") || fallback "no sha256 tool"
[ "$want" = "$got" ] || fallback "checksum mismatch for $asset"
mkdir -p "$(dirname "$out")" || fallback "cannot create $(dirname "$out")"
mv "$tmp/kitchen" "$out" || fallback "cannot install $out"
chmod +x "$out" || fallback "cannot make $out executable"
"$out" --version >/dev/null 2>&1 || fallback "installed binary does not run"
rm -rf "$tmp"
echo "kitchen: installed prebuilt $asset"
