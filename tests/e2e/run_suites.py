"""Run Phase 7 browser suites side by side: run_suites.py [--jobs N] [--shard K/N] [suite ...]. All that work on this system if none is named.

Each suite gets its own data directory and cleanup audit. Suites that measure time run alone at the end.
"""

import argparse
import os
import re
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
# These drive Apple's players or its hardware encoder.
MACOS_ONLY = {"apple_tv", "car", "encoder"}
TIMED = {"adaptive", "adaptive_limit", "playback_perf", "seek"}
RUN = 'source tests/e2e/acceptance_fixtures.sh && python3 -Bu "$0" && finish_acceptance'


def run(suite, logs):
    began = time.monotonic()
    log = logs / f"{suite}.log"
    with log.open("wb") as out:
        code = subprocess.run(["bash", "-euo", "pipefail", "-c", RUN, f"tests/e2e/run_phase7_{suite}_e2e.py"],
                              cwd=HERE.parent.parent, stdout=out, stderr=subprocess.STDOUT).returncode
    print(f"{'ok  ' if code == 0 else 'FAIL'} {suite} ({time.monotonic() - began:.0f} s)", flush=True)
    return suite, code, log


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 4) // 4))
    parser.add_argument("--shard", default="1/1", help="only every Nth suite, beginning with the Kth")
    parser.add_argument("suites", nargs="*")
    args = parser.parse_args()
    every = sorted(re.fullmatch(r"run_phase7_(\w+)_e2e", path.stem)[1] for path in HERE.glob("run_phase7_*_e2e.py"))
    if unknown := set(args.suites) - set(every):
        parser.error(f"no such suite: {', '.join(sorted(unknown))}")
    chosen = args.suites or [suite for suite in every if sys.platform == "darwin" or suite not in MACOS_ONLY]
    if not args.suites and sys.platform != "darwin":
        print(f"Not run here, they need macOS: {', '.join(sorted(MACOS_ONLY))}", flush=True)
    part, parts = map(int, args.shard.split("/"))
    chosen = chosen[part - 1::parts]
    with tempfile.TemporaryDirectory(prefix="prism-suite-logs-") as directory:
        logs = Path(directory)
        with ThreadPoolExecutor(args.jobs) as pool:
            results = list(pool.map(lambda suite: run(suite, logs), [s for s in chosen if s not in TIMED]))
        results += [run(suite, logs) for suite in chosen if suite in TIMED]
        failed = [(suite, log) for suite, code, log in results if code]
        for suite, log in failed:
            lines = [line for line in log.read_text(errors="replace").splitlines() if not re.search(r":(http|error)\]", line)]
            print(f"\n=== {suite}\n" + "\n".join(lines[-60:]), flush=True)
    print(f"\n{len(results) - len(failed)} of {len(results)} suites passed")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
