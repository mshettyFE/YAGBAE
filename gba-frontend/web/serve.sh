#!/usr/bin/env bash
# Serve the web frontend (build first with ./build.sh). Development static server only.
set -euo pipefail
cd "$(dirname "$0")"
exec python3 -m http.server "${1:-8000}"
