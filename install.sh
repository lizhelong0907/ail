#!/bin/sh
# AIL one-command installer (Linux/macOS).
# Release download:  ./install.sh [--version X.Y.Z]   (GitHub origin, AIL_RELEASE_BASE_URL, or the built-in repo)
# Local checkout:    ./install.sh --local [BINARY]    (default target/release/ail; builds if missing)
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" 2>/dev/null && pwd || pwd)
MODE=release
VERSION=${AIL_VERSION:-}
PREFIX=${AIL_PREFIX:-}
INSTALL_DIR=${AIL_INSTALL_DIR:-}
LOCAL_BIN=${AIL_LOCAL_BIN:-}
SHA256_EXPECTED=${AIL_SHA256:-}
RELEASE_BASE=${AIL_RELEASE_BASE_URL:-}

usage() {
  cat <<'USAGE'
Usage: install.sh [options]

Install the AIL compiler/interpreter as a single `ail` binary.

Options:
  --local [BINARY]     Install a local build (default: ./target/release/ail;
                       builds with cargo if that binary is missing).
  --source             Build from the current checkout with cargo, then install.
  --version VERSION    Release version to install (e.g. 0.1.0 or v0.1.0).
  --prefix DIR         Install into DIR/bin (default: ~/.local/bin for users,
                       /usr/local/bin for root; AIL_INSTALL_DIR overrides).
  --sha256 HEX         Expected sha256 for the release archive (optional;
                       SHA256SUMS is downloaded and checked by default).
  --release-url URL    Base URL of releases (default: GitHub origin, built-in
                       project repo, or AIL_RELEASE_BASE_URL). URL layout: URL/vX.Y.Z/<asset>.
  -h, --help           Show this help.

Environment:
  AIL_VERSION, AIL_INSTALL_DIR, AIL_PREFIX, AIL_SHA256,
  AIL_RELEASE_BASE_URL, AIL_LOCAL_BIN, TMPDIR.
USAGE
}

die() { echo "install.sh: $*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

fetch() { # fetch URL DEST
  if have curl; then
    curl -fsSL --retry 2 -o "$2" "$1" || return 1
  elif have wget; then
    wget -qO "$2" "$1" || return 1
  else
    die "need curl or wget to download releases"
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --local|--from-local)
      MODE=local
      if [ $# -gt 1 ]; then
        case "$2" in
          -*) ;;
          *) LOCAL_BIN=$2; shift ;;
        esac
      fi
      ;;
    --source) MODE=source ;;
    --version)
      [ $# -ge 2 ] || die "--version needs a value"
      VERSION=$2; shift ;;
    --prefix)
      [ $# -ge 2 ] || die "--prefix needs a value"
      PREFIX=$2; shift ;;
    --sha256)
      [ $# -ge 2 ] || die "--sha256 needs a value"
      SHA256_EXPECTED=$2; shift ;;
    --release-url)
      [ $# -ge 2 ] || die "--release-url needs a value"
      RELEASE_BASE=$2; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
  shift
done

if [ -n "$INSTALL_DIR" ]; then
  :
elif [ -n "$PREFIX" ]; then
  INSTALL_DIR="$PREFIX/bin"
elif [ "$(id -u)" -eq 0 ]; then
  INSTALL_DIR=/usr/local/bin
else
  INSTALL_DIR="$HOME/.local/bin"
fi

TMP=$(mktemp -d "${TMPDIR:-/tmp}/ail-install.XXXXXX") || die "cannot create temp dir"
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT HUP INT TERM

BIN_SRC=""
if [ "$MODE" = "local" ] || [ "$MODE" = "source" ]; then
  if [ -n "$LOCAL_BIN" ]; then
    BIN_SRC=$LOCAL_BIN
  elif [ "$MODE" = "source" ] || [ ! -f "$SCRIPT_DIR/target/release/ail" ]; then
    [ -f "$SCRIPT_DIR/Cargo.toml" ] || die "no Cargo.toml in $SCRIPT_DIR; pass --local BINARY"
    have cargo || die "cargo is required to build from source (or pass --local BINARY)"
    echo "building ail (release)..."
    (cd "$SCRIPT_DIR" && cargo build --release) || die "cargo build --release failed"
    BIN_SRC="$SCRIPT_DIR/target/release/ail"
  else
    BIN_SRC="$SCRIPT_DIR/target/release/ail"
  fi
  [ -f "$BIN_SRC" ] || die "local binary not found: $BIN_SRC"
else
  case "$(uname -s)" in
    Linux) OS=linux ;;
    Darwin) OS=macos ;;
    *) die "unsupported OS $(uname -s); install.sh supports Linux/macOS (Windows: use the release zip)" ;;
  esac
  case "$(uname -m)" in
    x86_64|amd64) ARCH=x86_64 ;;
    arm64|aarch64) ARCH=aarch64 ;;
    *) die "unsupported architecture $(uname -m)" ;;
  esac
  if [ "$OS" = "linux" ] && [ "$ARCH" != "x86_64" ]; then
    die "no prebuilt Linux-$ARCH release yet; use --source/--local from a checkout"
  fi
  # release.yml currently names the macOS artifact simply `macos`.
  if [ "$OS" = "macos" ]; then NAME=macos; else NAME="$OS-$ARCH"; fi

  if [ -z "$RELEASE_BASE" ] && [ -d "$SCRIPT_DIR/.git" ] && have git; then
    origin=$(git -C "$SCRIPT_DIR" remote get-url origin 2>/dev/null || true)
    case "$origin" in
      https://github.com/*)
        repo=${origin#https://github.com/}; repo=${repo%.git}
        RELEASE_BASE="https://github.com/$repo/releases/download" ;;
      git@github.com:*)
        repo=${origin#git@github.com:}; repo=${repo%.git}
        RELEASE_BASE="https://github.com/$repo/releases/download" ;;
    esac
  fi
  if [ -z "$RELEASE_BASE" ]; then
    RELEASE_BASE="https://github.com/lizhelong0907/ail/releases/download"
  fi

  if [ -z "$VERSION" ] && [ -f "$SCRIPT_DIR/Cargo.toml" ]; then
    VERSION=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$SCRIPT_DIR/Cargo.toml" | head -n 1)
  fi
  [ -n "$VERSION" ] || die "release version required: pass --version 0.1.0 or set AIL_VERSION"
  VER=${VERSION#v}
  TAG="v$VER"
  ASSET="ail-${TAG}-${NAME}.tar.gz"
  URL="${RELEASE_BASE%/}/${TAG}/${ASSET}"

  echo "downloading $URL..."
  fetch "$URL" "$TMP/$ASSET" || die "download failed: $URL"
  if [ -z "$SHA256_EXPECTED" ]; then
    SUMS_URL="${RELEASE_BASE%/}/${TAG}/SHA256SUMS"
    fetch "$SUMS_URL" "$TMP/SHA256SUMS" || die "cannot download checksums: $SUMS_URL"
    SHA256_EXPECTED=$(awk -v f="$ASSET" '{n=$2; sub(/^\*/, "", n); if (n==f) {print $1; exit}}' "$TMP/SHA256SUMS")
    [ -n "$SHA256_EXPECTED" ] || die "no checksum entry for $ASSET in SHA256SUMS"
  fi
  if have sha256sum; then
    GOT=$(sha256sum "$TMP/$ASSET" | awk '{print $1}')
  elif have shasum; then
    GOT=$(shasum -a 256 "$TMP/$ASSET" | awk '{print $1}')
  elif have openssl; then
    GOT=$(openssl dgst -sha256 "$TMP/$ASSET" | awk '{print $NF}')
  else
    die "need sha256sum, shasum or openssl to verify the download"
  fi
  [ "$GOT" = "$SHA256_EXPECTED" ] || die "sha256 mismatch for $ASSET (expected $SHA256_EXPECTED, got $GOT)"
  mkdir -p "$TMP/extract"
  tar -xzf "$TMP/$ASSET" -C "$TMP/extract" || die "cannot extract $ASSET"
  BIN_SRC="$TMP/extract/ail"
  [ -f "$BIN_SRC" ] || die "$ASSET did not contain an ail binary"
  TOOLCHAIN_SRC="$TMP/extract/toolchain"
fi

mkdir -p "$INSTALL_DIR" || die "cannot create $INSTALL_DIR"
# Bundled Rust toolchain (release archives only): install under <prefix>/lib/ail/toolchain so
# `ail build` works without a Rust toolchain on PATH; found from <install_dir>/../lib/ail/toolchain.
if [ -n "${TOOLCHAIN_SRC:-}" ] && [ -d "$TOOLCHAIN_SRC" ]; then
  TOOLCHAIN_DIR="$(dirname "$INSTALL_DIR")/lib/ail/toolchain"
  mkdir -p "$(dirname "$TOOLCHAIN_DIR")" || die "cannot create $(dirname "$TOOLCHAIN_DIR")"
  rm -rf "$TOOLCHAIN_DIR.tmp.$$"
  cp -R "$TOOLCHAIN_SRC" "$TOOLCHAIN_DIR.tmp.$$" || die "cannot copy bundled toolchain"
  rm -rf "$TOOLCHAIN_DIR"
  mv "$TOOLCHAIN_DIR.tmp.$$" "$TOOLCHAIN_DIR" || die "cannot install bundled toolchain"
  echo "installed toolchain: $TOOLCHAIN_DIR (ail build no longer needs a Rust install)"
fi
DEST="$INSTALL_DIR/ail"
TMP_DEST="$INSTALL_DIR/.ail.install.$$"
cp "$BIN_SRC" "$TMP_DEST" || die "cannot write $TMP_DEST"
chmod 0755 "$TMP_DEST"
mv -f "$TMP_DEST" "$DEST" || die "cannot install to $DEST"
INFO=$("$DEST" --version 2>/dev/null || true)
[ -n "$INFO" ] || die "installed binary failed to run: $DEST"
echo "installed: $DEST ($INFO)"
case ":${PATH:-}:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "note: $INSTALL_DIR is not in PATH; add it with: export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
