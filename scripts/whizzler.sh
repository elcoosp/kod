#!/usr/bin/env bash
# Run the Whizzler drop-in Cargo accelerator with the toolchain that matches
# the deployed backend plugin.
#
# Usage:
#   ./scripts/whizzler.sh build --workspace
#   ./scripts/whizzler.sh test -p kod-tui --lib
#
# WHIZZLER_BIN overrides the binary, WHIZZLER_TOOLCHAIN the rustup toolchain.
set -euo pipefail

if [ -n "${WHIZZLER_BIN:-}" ]; then
  WZ="$WHIZZLER_BIN"
elif command -v whizzler >/dev/null 2>&1; then
  WZ="$(command -v whizzler)"
elif [ -x "${HOME}/.whizzler/bin/whizzler" ]; then
  WZ="${HOME}/.whizzler/bin/whizzler"
else
  echo "whizzler not found — install it with:" >&2
  echo "  curl -fsSL https://github.com/WhizzleWhizzle/whizzler/releases/latest/download/install.sh | sh" >&2
  exit 127
fi

if [ -z "${WHIZZLER_TOOLCHAIN:-}" ]; then
  WHIZZLER_HOME="${WHIZZLER_HOME:-$HOME/.whizzler}"
  if [ -f "${WHIZZLER_HOME}/manifest.json" ]; then
    WHIZZLER_TOOLCHAIN="$(sed -n 's/.*"rustc_toolchain"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
      "${WHIZZLER_HOME}/manifest.json" | head -n 1)"
  fi
fi

if [ -n "${WHIZZLER_TOOLCHAIN:-}" ]; then
  exec "${WZ}" "+${WHIZZLER_TOOLCHAIN}" "$@"
fi
exec "${WZ}" "$@"
