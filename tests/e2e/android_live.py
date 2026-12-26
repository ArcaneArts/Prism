"""Run a native Android test against a disposable worker and isolated build output."""

import subprocess
from pathlib import Path


def run_android_live(root, env, test):
    mobile = Path(__file__).resolve().parents[2] / "apps/mobile"
    build_env = {
        **env, "ANDROID_HOME": env.get("ANDROID_HOME") or env.get("ANDROID_SDK_ROOT") or str(Path.home() / "Library/Android/sdk"),
        "PRISM_ANDROID_BUILD_DIR": str(root / "android"), "ORG_GRADLE_PROJECT_kotlin.project.persistent.dir": str(root / "kotlin"),
        "PRISM_LIVE_ANDROID_DIR": str(root),
    }
    subprocess.run(["pnpm", "exec", "cap", "sync", "android"], cwd=mobile, env=env, check=True, timeout=300)
    subprocess.run([
        "./gradlew", "--no-daemon", "--console=plain", ":prism-mobile-native:testDebugUnitTest",
        "--tests", f"*.{test}",
    ], cwd=mobile / "android", env=build_env, check=True, timeout=900)
