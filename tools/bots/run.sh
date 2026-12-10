#!/usr/bin/env bash
# Builds MoreCore, starts it in a temporary folder (offline mode), runs check.mjs against it and
# stops it. Exit code: that of check.mjs.
#   tools/bots/run.sh
#   MC_STAY=40 MC_BOTS_PER_VERSION=5 tools/bots/run.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PORT="${MC_PORT:-25599}"

cargo build --release -p morecore --manifest-path "$ROOT/Cargo.toml"

RUN="$(mktemp -d)"
SERVER=""
cleanup() {
  if [ -n "$SERVER" ]; then
    kill "$SERVER" 2>/dev/null || true
    wait "$SERVER" 2>/dev/null || true
  fi
  rm -rf "$RUN"
}
trap cleanup EXIT

printf 'eula=true\n' > "$RUN/eula.txt"
printf 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=%s\n' "$PORT" > "$RUN/server.properties"
if [[ "${MC_VISIBILITY_TEST:-0}" == 1 ]]; then
  printf 'view-distance=2\n' >> "$RUN/server.properties"
fi
printf '[threading]\nmode = "%s"\ntick-threads = 2\n' "${MC_THREAD_MODE:-regions}" > "$RUN/morecore.toml"
# The bots are operators: they switch to creative mode to build.
(cd "$ROOT/tools/bots" && { [ -d node_modules ] || npm ci --no-audit --no-fund; } && node check.mjs --write-ops "$RUN")
(cd "$RUN" && exec "$ROOT/target/release/morecore" > "$RUN/server.log" 2>&1 < /dev/null) &
SERVER=$!
for _ in $(seq 1 200); do
  grep -q "Done" "$RUN/server.log" 2>/dev/null && break
  sleep 0.1
done
if ! grep -q "Done" "$RUN/server.log"; then
  echo "the server did not start:"
  cat "$RUN/server.log"
  exit 1
fi

cd "$ROOT/tools/bots"
status=0
MC_REGION_TEST=1 MC_PORT="$PORT" node check.mjs || status=$?

echo "--- server warnings and errors ---"
grep -E "WARN|ERROR" "$RUN/server.log" | grep -v "OFFLINE/INSECURE\|authenticate usernames" || echo "(none)"
exit "$status"
