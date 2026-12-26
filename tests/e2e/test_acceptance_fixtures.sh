#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source tests/e2e/acceptance_fixtures.sh

# A new PostgreSQL child briefly shows its parent's command line, so one sample can hold an extra process.
expect_processes() {
  local expected actual
  expected="$(printf '%s\n' "$@" | sort -n)"
  for _ in {1..100}; do
    actual="$(fixture_processes | sort -n)" || true
    if [[ "$actual" == "$expected" ]]; then return; fi
    sleep 0.1
  done
  echo "Expected processes $expected, found $actual" >&2
  return 1
}

pnpm --filter @prism/web build
build_acceptance_worker
RUST_LOG=info ./target/debug/prism-worker --bind 127.0.0.1:0 --data-dir "$TEST_DATA_DIR/worker" >"$TEST_DATA_DIR/worker.log" 2>&1 &
worker=$!
for _ in {1..1200}; do
  if grep -q 'prism-worker listening' "$TEST_DATA_DIR/worker.log"; then break; fi
  sleep 0.1
done
postgres="$(head -1 "$TEST_DATA_DIR/worker/pgdata/postmaster.pid")"
expect_processes "$worker" "$postgres"
binary="$PWD/target/debug/prism-worker"
mkfifo "$TEST_DATA_DIR/control"
(cd "$TEST_DATA_DIR" && exec "$binary" --prism-supervise-hls < control) &
helper=$!
exec 3>"$TEST_DATA_DIR/control"
for _ in {1..300}; do
  if fixture_processes | grep -qx "$helper"; then break; fi
  sleep 0.1
done
expect_processes "$worker" "$postgres" "$helper"
exec 3>&-
result=0
wait "$helper" || result=$?
[[ "$result" == 1 ]]
expect_processes "$worker" "$postgres"
(cd "$TEST_DATA_DIR" && exec ffmpeg -v error -nostdin -re -f lavfi -i sine -t 600 -f null -) &
encoder=$!
for _ in {1..300}; do
  if fixture_processes | grep -qx "$encoder"; then break; fi
  sleep 0.1
done
expect_processes "$worker" "$postgres" "$encoder"
kill -TERM "$encoder"
wait "$encoder" || true
expect_processes "$worker" "$postgres"
python3 - "$TEST_DATA_DIR/worker.log" <<'PY'
import pathlib, re, subprocess, sys, time, urllib.error, urllib.request

address = re.search(r'127\.0\.0\.1:\d+', pathlib.Path(sys.argv[1]).read_text()).group()
url = f"http://{address}/"
expected = pathlib.Path("apps/web/dist/index.html").read_bytes()
with subprocess.Popen(["pnpm", "--filter", "@prism/web", "build"], stdout=subprocess.DEVNULL) as build:
    reads = 0
    failures = 0
    while build.poll() is None:
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                failures += response.read() != expected
        except urllib.error.HTTPError:
            failures += 1
        reads += 1
        time.sleep(0.01)
    assert build.returncode == 0
    assert reads and not failures, f"{failures} of {reads} UI loads failed during a concurrent build"
    print(f"[ok] {reads} UI loads during a concurrent web build")
PY
start_minio
docker rename "$MINIO_ID" "prism-test-minio-${TEST_DATA_DIR##*/}"
volume="$(docker volume create --label "$PRISM_ACCEPTANCE_LABEL" "prism-test-${TEST_DATA_DIR##*/}")"
network="$(docker network create --label "$PRISM_ACCEPTANCE_LABEL" "prism-test-${TEST_DATA_DIR##*/}")"
touch "$TEST_DATA_DIR/sibling"

for scenario in success failure interrupt; do
  result=0
  DATABASE_URL=unused PRISM_TEST_RESTORE_DATABASE_URL=unused PRISM_TEST_EXTERNAL_DATABASE_URL=unused PRISM_TEST_MINIO_ENDPOINT=unused PRISM_TRANSCODE_TEMP_DIR=unused \
    bash -euo pipefail -s -- "$scenario" "$TEST_DATA_DIR" "$MINIO_PORT" <<'RUN' || result=$?
source tests/e2e/acceptance_fixtures.sh
[[ -z "${DATABASE_URL+x}${PRISM_TEST_RESTORE_DATABASE_URL+x}${PRISM_TEST_EXTERNAL_DATABASE_URL+x}${PRISM_TEST_MINIO_ENDPOINT+x}${PRISM_TRANSCODE_TEMP_DIR+x}" ]]
[[ "$TEST_DATA_DIR" != "$2" ]]
echo "$TEST_DATA_DIR" > "$2/child-dir"
echo "$PRISM_ACCEPTANCE_LABEL" > "$2/child-label"
start_minio
[[ "$MINIO_PORT" != "$3" ]]
[[ "$(docker port "$MINIO_ID" 9000/tcp)" == "127.0.0.1:$MINIO_PORT" ]]
case "$1" in
  success) finish_acceptance ;;
  failure) start_postgres
           [[ "$(docker port "$PG_ID" 5432/tcp)" == "127.0.0.1:$PG_PORT" ]]
           exit 23 ;;
  interrupt) kill -TERM "$$" ;;
esac
RUN
  case "$scenario" in
    success) [[ $result == 0 ]] ;;
    failure) [[ $result == 23 ]] ;;
    interrupt) [[ $result == 143 ]] ;;
  esac
  [[ -e "$TEST_DATA_DIR/sibling" && ! -e "$(cat "$TEST_DATA_DIR/child-dir")" ]]
  label="$(cat "$TEST_DATA_DIR/child-label")"
  left="$(docker ps -aq --filter "label=$label" && docker volume ls -q --filter "label=$label")"
  [[ -z "$left" ]]
  expect_processes "$worker" "$postgres"
  curl -fsS "http://127.0.0.1:$MINIO_PORT/minio/health/ready" >/dev/null
  docker volume inspect "$volume" >/dev/null
  docker network inspect "$network" >/dev/null
  echo "[ok] $scenario: sibling worker, PostgreSQL, data, MinIO, volume and network intact"
done
kill -TERM "$worker"
wait "$worker"
finish_acceptance
