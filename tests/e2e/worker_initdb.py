"""Interrupt first boot after initdb has written PG_VERSION, then retry the same worker."""

import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import run_phase6_web_e2e as server


def interrupt(binary, args):
    destination = Path(args[args.index("-D") + 1])
    # Keep the partial files, as after power loss. Let initdb stop its own helpers.
    with subprocess.Popen([binary, "--no-clean", *args]) as child:
        deadline = time.monotonic() + 20
        try:
            while not (destination / "PG_VERSION").is_file():
                assert child.poll() is None and time.monotonic() < deadline
                time.sleep(0.002)
        finally:
            child.terminate()
            status = child.wait(timeout=15)
    assert status != 0 and (destination / "PG_VERSION").is_file()
    assert not (destination / "global" / "pg_control").exists()
    print("interrupted before pg_control", file=sys.stderr)
    sys.exit(1)


def exercise(root):
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_") and k != "DATABASE_URL"}
    pg = os.environ.get("PRISM_PG_BIN_DIR")
    if not pg:
        initdb = shutil.which("initdb")
        pg = Path(initdb).parent if initdb else subprocess.check_output(["pg_config", "--bindir"], text=True).strip()
    pg = Path(pg).resolve()
    env["PRISM_PG_BIN_DIR"] = str(pg)
    tools = root / "tools"
    tools.mkdir()
    for name in ("postgres", "pg_ctl"):
        (tools / name).symlink_to(pg / name)
    args = shlex.join([sys.executable, "-B", str(Path(__file__).resolve()), str(pg / "initdb")])
    wrapper = tools / "initdb"
    wrapper.write_text(f'#!/bin/sh\nexec {args} "$@"\n')
    wrapper.chmod(0o700)
    data = root / "worker"
    data.mkdir()
    unrelated = data / ".prism-initdb-other"
    unrelated.mkdir()
    marker = unrelated / "owner"
    marker.write_bytes(b"keep")
    stopped = subprocess.run(
        [server.WORKER_BIN, "--bind", "127.0.0.1:0", "--data-dir", data],
        env={**env, "PRISM_PG_BIN_DIR": str(tools)}, capture_output=True, timeout=45,
    )
    assert stopped.returncode != 0 and b"interrupted before pg_control" in stopped.stderr, stopped.stderr[-500:]
    assert not (data / "pgdata").exists(), "interrupted initdb published a partial cluster"
    assert list(data.glob(".prism-initdb-*")) == [unrelated]
    print("[ok] Interrupted real initdb after PG_VERSION. The incomplete cluster stayed private and was removed")
    token = None
    for trial in ("retry", "restart"):
        proc, log, base = server.start_worker(env, data, root / f"{trial}.log")
        try:
            api = server.Api(base, token)
            if token is None:
                auth = api("POST", "/api/v1/auth/bootstrap", {
                    "username": "owner", "display_name": "Owner", "password": server.ADMIN_PASSWORD,
                })
                api.token = token = auth["access_token"]
                worker_id = api("GET", "/api/v1/info")["worker_id"]
            assert api("GET", "/api/v1/info")["worker_id"] == worker_id
            assert api("GET", "/api/v1/auth/me")["username"] == "owner"
        finally:
            server.stop_worker(proc, log)
        assert proc.returncode == 0 and not (data / "pgdata" / "postmaster.pid").exists()
        assert marker.read_bytes() == b"keep"
    print("[ok] Retry bootstrapped a worker. Restart kept its identity, owner session and unrelated files")


if __name__ == "__main__":
    if len(sys.argv) > 1:
        interrupt(sys.argv[1], sys.argv[2:])
    with tempfile.TemporaryDirectory(prefix="prism-initdb-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
        exercise(Path(tmp))
