#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

LISTEN="${CM_PLUGIN_LISTEN:-127.0.0.1:18780}"
DATA_DIR="${CM_PLUGIN_DATA_DIR:-/tmp/pan115-standalone}"
UI_PORT="${PAN115_UI_PORT:-5175}"
BACKEND_URL="http://${LISTEN}"

mkdir -p "${DATA_DIR}"

if [[ -n "${PAN115_BIN:-}" && -x "${PAN115_BIN}" ]]; then
  BIN="${PAN115_BIN}"
elif [[ -x "${SCRIPT_DIR}/rust/target/release/cm-pan115" ]]; then
  BIN="${SCRIPT_DIR}/rust/target/release/cm-pan115"
elif [[ -x "${SCRIPT_DIR}/bin/cm-pan115-darwin-arm64" ]]; then
  BIN="${SCRIPT_DIR}/bin/cm-pan115-darwin-arm64"
else
  echo "cm-pan115 binary not found; build it with:" >&2
  echo "  cargo build --manifest-path ${SCRIPT_DIR}/rust/Cargo.toml --release" >&2
  exit 1
fi

CM_PLUGIN_ID="cm.pan115" \
CM_PLUGIN_VERSION="1.0.0" \
CM_PLUGIN_DATA_DIR="${DATA_DIR}" \
"${BIN}" --listen "${LISTEN}" &
BACKEND_PID=$!

cleanup() {
  if kill -0 "${BACKEND_PID}" 2>/dev/null; then
    kill "${BACKEND_PID}" 2>/dev/null || true
    wait "${BACKEND_PID}" 2>/dev/null || true
  fi
}
trap cleanup INT TERM EXIT

echo "[pan115-standalone] backend PID=${BACKEND_PID} listen=${BACKEND_URL} data=${DATA_DIR}"
for _ in $(seq 1 50); do
  if curl -fsS "${BACKEND_URL}/healthz" >/dev/null 2>&1; then
    break
  fi
  sleep 0.1
done

if ! curl -fsS "${BACKEND_URL}/healthz" >/dev/null 2>&1; then
  echo "[pan115-standalone] backend failed to become healthy at ${BACKEND_URL}/healthz" >&2
  exit 1
fi

echo "[pan115-standalone] UI: http://127.0.0.1:${UI_PORT}/standalone.html"
PAN115_BACKEND_URL="${BACKEND_URL}" \
PAN115_UI_PORT="${UI_PORT}" \
node "${REPO_ROOT}/node_modules/vite/bin/vite.js" \
  --config "${SCRIPT_DIR}/ui/vite.standalone.config.mjs"
