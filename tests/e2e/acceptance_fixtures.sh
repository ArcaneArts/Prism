#!/usr/bin/env bash

unset DATABASE_URL PRISM_TEST_UPGRADE_DATABASE_URL PRISM_TEST_RESTORE_DATABASE_URL PRISM_TEST_EXTERNAL_PG_URL PRISM_TEST_EXTERNAL_DATABASE_URL PRISM_TEST_CLOUD_DIR
unset PRISM_TEST_MINIO_ENDPOINT PRISM_TEST_MINIO_BUCKET PRISM_TEST_MINIO_ACCESS_KEY PRISM_TEST_MINIO_SECRET_KEY
unset PRISM_MASTER_KEY_HEX PRISM_SETUP_TOKEN PRISM_TMDB_API_KEY PRISM_ACOUSTID_API_KEY PRISM_TRANSCODE_TEMP_DIR
unset PRISM_P4_ONLY PRISM_P5_ONLY PRISM_P6_ONLY PRISM_P7_ONLY

GIT_STATUS_BEFORE="$(git status --porcelain)"
readonly ORIGINAL_TMPDIR="${TMPDIR:-/tmp}"
TEST_DATA_DIR="$(mktemp -d "${PRISM_TEST_ROOT:-/tmp}/prism-accept.XXXXXXXXXX")"
TEST_DATA_DIR="$(cd "$TEST_DATA_DIR" && pwd -P)"
readonly TEST_DATA_DIR GIT_STATUS_BEFORE
export TMPDIR="$TEST_DATA_DIR" PRISM_TEST_DATA_DIR="$TEST_DATA_DIR"
export PRISM_ACCEPTANCE_LABEL="art.arcane.prism.acceptance=${TEST_DATA_DIR##*/}"
readonly PRISM_ACCEPTANCE_LABEL

disk_check() {
  local used
  # A file can vanish while du reads the folder. It still prints the total.
  used="$(du -sk "$TEST_DATA_DIR" 2>/dev/null | awk '{print $1}' || true)"
  [ -n "$used" ] || return 1
  echo "[disk] $1: $used KiB (cap 25 GiB)"
  if [ "$used" -ge 26214400 ]; then
    echo "ERROR: acceptance data exceeded the 25 GiB cap" >&2
    return 1
  fi
}

fixture_processes() {
  local pid cwd
  ps -axww -o pid=,command= | awk -v root="$TEST_DATA_DIR/" '
    index($0, root) && $2 ~ /(^|\/)(prism-worker|prism-relay|postgres|ffmpeg|ffprobe|minio)$/ {print $1; next}
    # Managed PostgreSQL can name the cluster by directory identity instead of its path.
    ($2 ~ /(^|\/)postgres$/ && index($0, "prism.launch_id=")) ||
    $2 ~ /(^|\/)(ffmpeg|tray_lifecycle)$/ || ($2 ~ /(^|\/)(prism-worker|prism-desktop)$/ && $3 == "--prism-supervise-hls") {
      print "cwd:" $1
    }' | while read -r pid; do
      if [[ "$pid" != cwd:* ]]; then echo "$pid"; continue; fi
      pid="${pid#cwd:}"
      if [[ -d /proc ]]; then
        cwd="$(readlink "/proc/$pid/cwd")" || continue
      else
        cwd="$(lsof -anP -p "$pid" -d cwd -Fn | sed -n 's/^n//p')" || continue
      fi
      # The helper may run in the fixture root itself. Keep the slash boundary for descendants.
      if [[ "$cwd" == "$TEST_DATA_DIR" || "$cwd" == "$TEST_DATA_DIR/"* ]]; then echo "$pid"; fi
    done
}

fixture_resources() {
  local kind="$1"
  shift
  # Without Docker the suites start MinIO as a program and stop it themselves.
  [ -z "${PRISM_TEST_MINIO_SERVER:-}" ] || return 0
  docker "$kind" ls -q --filter "label=$PRISM_ACCEPTANCE_LABEL" "$@"
}

finish_acceptance() {
  trap - EXIT
  local failed=0 ids resource id after inspected=1
  export TMPDIR="$ORIGINAL_TMPDIR"
  disk_check 'before cleanup' || failed=1
  # A process that is already exiting is not a leak.
  for _ in {1..100}; do
    ids="$(fixture_processes)" || break
    [ -n "$ids" ] || break
    sleep 0.1
  done
  if ! ids="$(fixture_processes)"; then
    inspected=0
  elif [ -n "$ids" ]; then
    echo "AUDIT FAIL: stray test processes: $ids" >&2
    failed=1
    while read -r resource; do kill -TERM "$resource" || true; done <<< "$ids"
    for _ in {1..50}; do
      if ! ids="$(fixture_processes)"; then inspected=0; break; fi
      [ -z "$ids" ] && break
      sleep 0.1
    done
  fi
  if [ "$inspected" -eq 0 ]; then
    echo "AUDIT FAIL: could not determine whether $TEST_DATA_DIR is still in use" >&2
    failed=1
  elif [ -z "$ids" ]; then
    rm -rf -- "$TEST_DATA_DIR" || { sleep 5; rm -rf -- "$TEST_DATA_DIR"; } || failed=1
  else
    echo "AUDIT FAIL: test processes still using $TEST_DATA_DIR: $ids" >&2
  fi
  ids="$(fixture_resources container --all --no-trunc)" || failed=1
  if [ -n "$ids" ]; then
    while read -r id; do docker rm -fv "$id" >/dev/null || failed=1; done <<< "$ids"
  fi
  for resource in volume network; do
    ids="$(fixture_resources "$resource")" || failed=1
    [ -n "$ids" ] || continue
    while read -r id; do docker "$resource" rm "$id" >/dev/null || failed=1; done <<< "$ids"
  done
  ids="$(fixture_resources container --all && fixture_resources volume && fixture_resources network)" || failed=1
  if [ -n "$ids" ] || [ -e "$TEST_DATA_DIR" ]; then
    echo "AUDIT FAIL: check $TEST_DATA_DIR and $PRISM_ACCEPTANCE_LABEL: $ids" >&2
    failed=1
  fi
  after="$(git status --porcelain)" || failed=1
  if [ "$after" != "$GIT_STATUS_BEFORE" ]; then
    echo "AUDIT FAIL: acceptance run changed the working tree:" >&2
    diff <(echo "$GIT_STATUS_BEFORE") <(echo "$after") >&2 || true
    failed=1
  fi
  if [ "$failed" -ne 0 ]; then return 1; fi
  echo "[audit] no Docker resources, stray processes or test data for this run; working tree unchanged"
}
trap finish_acceptance EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

build_acceptance_worker() {
  cargo build --locked -p prism-worker -p prism-worker-lib --bin prism-worker --features rust-embed/debug-embed
}

build_acceptance_android() {
  env PRISM_ANDROID_BUILD_DIR="$TEST_DATA_DIR/android" \
    "ORG_GRADLE_PROJECT_kotlin.project.persistent.dir=$TEST_DATA_DIR/kotlin" \
    sh apps/mobile/scripts/build-android.sh
}

start_minio() {
  MINIO_ID="$(docker run -d --label "$PRISM_ACCEPTANCE_LABEL" -p 127.0.0.1::9000 \
    -e MINIO_ROOT_USER=prismminio -e MINIO_ROOT_PASSWORD=prismminiosecret \
    cgr.dev/chainguard/minio:latest server /tmp/minio-data)"
  MINIO_PORT="$(docker port "$MINIO_ID" 9000/tcp)"
  MINIO_PORT="${MINIO_PORT##*:}"
  for _ in {1..120}; do
    if curl -sf --max-time 2 "http://127.0.0.1:$MINIO_PORT/minio/health/ready" >/dev/null; then
      echo "[ok] MinIO is ready on 127.0.0.1:$MINIO_PORT"
      return
    fi
    sleep 0.5
  done
  echo 'MinIO did not become ready' >&2
  return 1
}

start_postgres() {
  local volume
  volume="$(docker volume create --label "$PRISM_ACCEPTANCE_LABEL")"
  PG_ID="$(docker run -d --label "$PRISM_ACCEPTANCE_LABEL" -p 127.0.0.1::5432 \
    -v "$volume:/var/lib/postgresql/data" \
    -e POSTGRES_USER=prism -e POSTGRES_PASSWORD=prismpass -e POSTGRES_DB=prism \
    postgres:16-alpine)"
  PG_PORT="$(docker port "$PG_ID" 5432/tcp)"
  PG_PORT="${PG_PORT##*:}"
  for _ in {1..120}; do
    if docker exec "$PG_ID" pg_isready -h 127.0.0.1 -U prism -d prism >/dev/null 2>&1; then
      echo "[ok] Docker Postgres is ready on 127.0.0.1:$PG_PORT"
      return
    fi
    sleep 0.5
  done
  echo 'PostgreSQL did not become ready' >&2
  return 1
}
