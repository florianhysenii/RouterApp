#!/usr/bin/env bash
set -euo pipefail

# Usage:
#   ROUTER_HOST=192.168.1.1 ROUTER_USER=root ./scripts/deploy.sh

: "${ROUTER_HOST:?ROUTER_HOST is required}"
ROUTER_USER="${ROUTER_USER:-root}"
TARGET="aarch64-unknown-linux-musl"
BIN_PATH="target/${TARGET}/release/router-app"

echo "Building router-app for ${TARGET}..."
if [[ "${USE_CROSS:-0}" == "1" ]]; then
  cross build --release --target "${TARGET}"
else
  cargo build --release --target "${TARGET}"
fi

if [[ ! -f "${BIN_PATH}" ]]; then
  echo "Build artifact missing: ${BIN_PATH}" >&2
  exit 1
fi

echo "Deploying binary and init script to ${ROUTER_USER}@${ROUTER_HOST}..."
scp "${BIN_PATH}" "${ROUTER_USER}@${ROUTER_HOST}:/usr/bin/router-app"
scp "openwrt/router-app.init" "${ROUTER_USER}@${ROUTER_HOST}:/etc/init.d/router-app"
scp -r "static" "${ROUTER_USER}@${ROUTER_HOST}:/opt/router-app-static"

ssh "${ROUTER_USER}@${ROUTER_HOST}" "chmod +x /usr/bin/router-app /etc/init.d/router-app && /etc/init.d/router-app enable && /etc/init.d/router-app restart"

echo "Done. Open: http://${ROUTER_HOST}:8080"
