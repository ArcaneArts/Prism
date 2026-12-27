"""Exercise interrupted initdb, private port collisions and managed cluster ownership."""

import os
import shlex
import shutil
import socket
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
        deadline = time.monotonic() + 60
        try:
            while not (destination / "PG_VERSION").is_file():
                assert child.poll() is None and time.monotonic() < deadline
                time.sleep(0.002)
        finally:
            child.terminate()
            status = child.wait(timeout=60)
    assert status != 0 and (destination / "PG_VERSION").is_file()
    assert not (destination / "global" / "pg_control").exists()
    print("interrupted before pg_control", file=sys.stderr)
    sys.exit(1)


def claim_port(binary, args):
    # Prism starts PostgreSQL inside the cluster. Its -D can survive a rename.
    data = Path.cwd().parent
    attempts = data / "ports"
    port = int(args[args.index("-p") + 1])
    with attempts.open("a") as log:
        print(port, file=log)
    mode = os.environ["TEST_PG_START"]
    if mode == "fatal":
        print("FATAL:  invalid setting: private-value-must-stay-in-log", file=sys.stderr)
        sys.exit(1)
    if mode in ("once", "peer") and len(attempts.read_text().splitlines()) > 1:
        os.execv(binary, [binary, *args])
    if mode == "peer":
        # Serve a different real, disposable cluster on the selected port.
        # Audit its statements to prove no database was created there.
        args[args.index("-D") + 1] = str(data / "peer")
        with (data / "peer.log").open("wb") as log:
            os.dup2(log.fileno(), 2)
            os.execv(binary, [binary, *args, "-c", "prism.launch_id=peer", "-c", "log_statement=all"])
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", port))
        listener.listen()
        result = subprocess.run([binary, *args], timeout=60)
        assert result.returncode != 0
    sys.exit(result.returncode)


def port_race(root, pg, env, data, token, worker_id):
    tools = root / "collision"
    tools.mkdir()
    for name in ("initdb", "pg_ctl"):
        (tools / name).symlink_to(pg / name)
    args = shlex.join([sys.executable, "-B", str(Path(__file__).resolve()), str(pg / "postgres")])
    wrapper = tools / "postgres"
    wrapper.write_text(f'#!/bin/sh\nexec {args} "$@"\n')
    wrapper.chmod(0o700)
    env = {**env, "PRISM_PG_BIN_DIR": str(tools)}
    ports = data / "ports"
    for mode, count in (("always", 3), ("fatal", 1)):
        result = subprocess.run(
            [server.WORKER_BIN, "--bind", "127.0.0.1:0", "--data-dir", data],
            env={**env, "TEST_PG_START": mode}, capture_output=True, timeout=120,
        )
        assert result.returncode != 0 and b"private-value-must-stay-in-log" not in result.stderr
        actual = ports.read_text().splitlines()
        print(f"[postgres] {mode}: {len(actual)} attempt(s)")
        if mode == "always":
            assert b"could not create any TCP/IP sockets" in (data / "postgres.log").read_bytes()
        assert len(actual) == count and b"postgres.log" in result.stderr, result.stderr[-300:]
        assert not (data / "pgdata" / "postmaster.pid").exists()
        ports.unlink()

    subprocess.run([pg / "initdb", "-D", data / "peer", "-U", "prism", "--auth=trust", "--locale=C"],
                   check=True, stdout=subprocess.DEVNULL)
    for mode in ("once", "peer"):
        proc, log, base = server.start_worker({**env, "TEST_PG_START": mode}, data, root / f"{mode}.log")
        try:
            api = server.Api(base, token)
            assert api("GET", "/api/v1/info")["worker_id"] == worker_id
            assert api("GET", "/api/v1/auth/me")["username"] == "owner"
            first, second = ports.read_text().splitlines()
            assert first != second
        finally:
            server.stop_worker(proc, log)
        assert proc.returncode == 0 and not (data / "pgdata" / "postmaster.pid").exists()
        ports.unlink()
    statements = (data / "peer.log").read_text()
    assert "current_setting" in statements and "CREATE DATABASE" not in statements
    assert not (data / "peer" / "postmaster.pid").exists()
    print("[ok] A listener and a different cluster each caused one retry. Same session, no writes to the other cluster")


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
        env={**env, "PRISM_PG_BIN_DIR": str(tools)}, capture_output=True, timeout=180,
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
    port_race(root, pg, env, data, token, worker_id)


if __name__ == "__main__":
    if len(sys.argv) > 1:
        if Path(sys.argv[1]).name == "postgres":
            claim_port(sys.argv[1], sys.argv[2:])
        interrupt(sys.argv[1], sys.argv[2:])
    with tempfile.TemporaryDirectory(prefix="prism-initdb-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
        exercise(Path(tmp))
