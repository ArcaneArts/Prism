"""Verify a refused worker start cannot initialize a server or change its settings."""

import os
import socket
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

import run_phase6_web_e2e as server


PROVIDERS = "/api/v1/admin/settings/providers"
TEST_KEY = "disposable-provider-setting"


def conflict(env, data):
    with socket.socket() as owner:
        owner.bind(("127.0.0.1", 0))
        owner.listen()
        port = owner.getsockname()[1]
        address = f"127.0.0.1:{port}"
        result = subprocess.run(
            [server.WORKER_BIN, "--data-dir", data, "--bind", address],
            env={**env, "PRISM_TMDB_API_KEY": TEST_KEY},
            capture_output=True, timeout=120,
        )
        assert result.returncode != 0
        assert b"failed to bind " + address.encode() in result.stderr
        assert TEST_KEY.encode() not in result.stdout + result.stderr
        assert not (data / "pgdata" / "postmaster.pid").exists()
        # The original listener still receives connections.
        with socket.create_connection(owner.getsockname(), timeout=2) as client:
            peer, _ = owner.accept()
            with peer:
                client.sendall(b"ok")
                assert peer.recv(2) == b"ok"
        return port


def stop_during_listening_log(env, data, worker_id):
    """A supervisor can stop the server as soon as HTTP responds, even if stdout is blocked."""
    address = f"127.0.0.1:{server.pick_free_port()}"
    api = server.Api(f"http://{address}")
    # Only the standalone worker's listening message should block on this pipe.
    env = {**env, "RUST_LOG": "off,prism_worker=info,prism_worker_lib=off"}
    read, write = os.pipe()
    with os.fdopen(read, "rb") as output, os.fdopen(write, "wb") as log:
        os.set_blocking(write, False)
        filled = 0
        for size in (4096, 1):
            try:
                while True:
                    filled += os.write(write, b"x" * size)
            except BlockingIOError:
                pass
        os.set_blocking(write, True)
        proc = subprocess.Popen([server.WORKER_BIN, "--data-dir", data, "--bind", address],
                                env=env, stdout=log, stderr=subprocess.STDOUT)
        log.close()
        try:
            info = server.wait_until(lambda: api("GET", "/api/v1/info"), 60, "worker on a slow log")
            assert info["worker_id"] == worker_id
            proc.terminate()
            output.read(filled)
            assert proc.wait(timeout=60) == 0, f"worker exited with {proc.returncode} during startup"
            messages = output.read()
            assert b"prism-worker listening" in messages and b"received shutdown signal" in messages
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
    print("[ok] Worker handled SIGTERM before the listening log could be written")


def exercise(root, database_url=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_") and k != "DATABASE_URL"}
    env["PRISM_TMDB_API_BASE_URL"] = "http://127.0.0.1:9"
    if database_url:
        env["DATABASE_URL"] = database_url
    data = root / "worker"
    unused = root / "new"
    port = conflict(env, unused)
    assert not unused.exists(), "a refused launch initialized a new worker"
    token = None
    for trial in ("new", "retry", "configured"):
        startup = env
        if trial == "configured":
            startup = {**env, "PRISM_TMDB_API_KEY": TEST_KEY}
        if trial == "retry":
            port = conflict(env, data)
        elif trial == "configured":
            port = server.pick_free_port()
        with patch.object(server, "pick_free_port", return_value=port):
            proc, log, base = server.start_worker(startup, data, root / f"{trial}.log")
        try:
            api = server.Api(base, token)
            if token is None:
                auth = api("POST", "/api/v1/auth/bootstrap", {
                    "username": "owner", "display_name": "Owner", "password": server.ADMIN_PASSWORD,
                })
                api.token = token = auth["access_token"]
                worker_id = api("GET", "/api/v1/info")["worker_id"]
            assert api("GET", "/api/v1/info")["worker_id"] == worker_id
            settings = api("GET", PROVIDERS)
            assert not settings.get("tmdb_api_key")
            assert settings["tmdb_configured"] == (trial == "configured"), trial
        finally:
            server.stop_worker(proc, log)
        assert proc.returncode == 0, f"{trial}: worker exited with {proc.returncode}"
        assert not (data / "pgdata" / "postmaster.pid").exists()
    if database_url:
        stop_during_listening_log(env, data, worker_id)
    print("[ok] Port conflict left the owner, fresh directory and saved settings intact")
    print("[ok] Retried on the released port with the same worker and session. A successful start applied the key")


if __name__ == "__main__":
    database = f"postgres://prism:prismpass@127.0.0.1:{int(sys.argv[1])}/port_conflict"
    for mode, url in [("managed", None), ("external", database)]:
        with tempfile.TemporaryDirectory(prefix="prism-port-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
            print(f"[port] {mode} PostgreSQL")
            exercise(Path(tmp), url)
