#!/usr/bin/env bash
set -Eeuo pipefail

VERSION="1.0.0"
REPO="jdjdhdh82727/dnshe-tool"
BASE_URL="https://github.com/${REPO}/releases/download/v${VERSION}"

BIN="dnshe-tool"
PREFIX="${PREFIX:-/usr/local/bin}"
SUDO=""
TMP_DIR="$(mktemp -d)"
EXTRACT_DIR="${TMP_DIR}/extract"

info() { echo "[INFO] $*"; }
warn() { echo "[WARN] $*" >&2; }
error() { echo "[ERROR] $*" >&2; exit 1; }

trap 'rm -rf "$TMP_DIR"' EXIT

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix)
            [ "$#" -ge 2 ] || error "--prefix requires a directory"
            PREFIX="$2"
            shift 2
            ;;
        -h|--help)
            echo "Usage: install.sh [--prefix DIRECTORY]"
            exit 0
            ;;
        *)
            error "Unknown option: $1"
            ;;
    esac
done

OS="$(uname -s)"
ARCH="$(uname -m)"

[ "$OS" = "Linux" ] || error "Unsupported OS: $OS"

case "$ARCH" in
    x86_64|amd64)
        ARCHIVE="dnshe-tool-linux-amd64.tar.gz"
        ;;
    aarch64|arm64)
        ARCHIVE="dnshe-tool-linux-arm64.tar.gz"
        ;;
    *)
        error "Unsupported architecture: $ARCH"
        ;;
esac

URL="${BASE_URL}/${ARCHIVE}"

info "Installing dnshe-tool v${VERSION} for ${ARCH}"

if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 "$URL" -o "${TMP_DIR}/${ARCHIVE}"
elif command -v wget >/dev/null 2>&1; then
    wget -O "${TMP_DIR}/${ARCHIVE}" "$URL"
else
    error "Install curl or wget first."
fi

mkdir -p "$EXTRACT_DIR"
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "$EXTRACT_DIR"

[ -f "${EXTRACT_DIR}/${BIN}" ] ||
    error "${BIN} was not found in archive."

# Installation permissions
if [ ! -d "$PREFIX" ]; then
    if ! mkdir -p "$PREFIX" 2>/dev/null; then
        info "Cannot create ${PREFIX} — will use sudo."
        SUDO="sudo"
    fi
elif [ ! -w "$PREFIX" ]; then
    info "Write permission required for ${PREFIX} — will use sudo."
    SUDO="sudo"
fi

# Check sudo before using it
if [ -n "$SUDO" ] && ! command -v sudo >/dev/null 2>&1; then
    error "Installing to ${PREFIX} requires elevated permissions, but 'sudo' was not found. Re-run with --prefix pointing to a writable directory, e.g. --prefix \"$HOME/.local/bin\"."
fi

if [ -n "$SUDO" ]; then
    $SUDO mkdir -p "$PREFIX"
fi

$SUDO install -m 755 "${EXTRACT_DIR}/${BIN}" "${PREFIX}/${BIN}"

info "Binary installed to ${PREFIX}/${BIN}"

# Success
echo ""
info "dnshe-tool (${VERSION}) installed successfully!"
echo ""
echo "  Binary:    ${PREFIX}/${BIN}"
echo "  Verify:    dnshe-tool --version"
echo "  Tip:       run 'dnshe-tool completion --install' for shell tab-completion"
echo ""

if ! printf '%s' ":$PATH:" | grep -qF ":${PREFIX}:"; then
    warn "${PREFIX} is not on your PATH — add it to use 'dnshe-tool' directly."
    echo "  export PATH=\"${PREFIX}:\$PATH\""
fi

echo ""
echo "Share this one-liner with your team:"
echo ""
echo "curl -fsSL https://raw.githubusercontent.com/${REPO}/main/install.sh | bash"
echo ""
