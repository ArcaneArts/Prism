"""Run Prism's desktop adapter with the Rust headless engine in place of the Tauri window."""

import json
import os
import queue
import subprocess
import sys
import threading
from contextlib import contextmanager, suppress
from pathlib import Path

sys.dont_write_bytecode = True

from run_phase7_audio_e2e import (
    FILM, VIDEO, attach_meter, check_position, hear, make_movie, run_movie_test, sign_in, wait_until,
)
from run_phase7_seek_e2e import observe_jobs

DESKTOP = Path(__file__).resolve().parents[2] / "apps/desktop/src-tauri"
SESSION = "**/api/v1/playback/session"
ADAPTER = """
localStorage.setItem('prism.player.engine', 'mpv');
let polling = false;
let active = false;
async function invoke(command, args) {
    if (command !== 'events' && !command.startsWith('mpv_')) return false;
    if (command === 'mpv_load') active = true;
    if (command === 'mpv_stop') active = false;
    const {events, result} = await window.nativeCommand({command, ...args});
    for (const detail of events) window.dispatchEvent(new CustomEvent('prism:mpv-event', {detail}));
    if (result.Err) throw Error(result.Err);
    return result.Ok;
}
window.__TAURI_INTERNALS__ = {invoke};
setInterval(async () => {
    if (!active || polling) return;
    polling = true;
    try { await invoke('events'); } finally { polling = false; }
}, 50);
"""


@contextmanager
def native_engine(base):
    env = os.environ.copy()
    if path := env.get("PRISM_TEST_LIBMPV_PATH"):
        env["PRISM_LIBMPV_PATH"] = path
        if sys.platform == "darwin":
            env.setdefault("DYLD_FALLBACK_LIBRARY_PATH", str(Path(path).parent))
    binary = Path(env.get("CARGO_TARGET_DIR", DESKTOP / "target")) / "debug/examples/mpv_bridge"
    process = subprocess.Popen([binary], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    replies = queue.Queue()

    def read():
        for line in process.stdout:
            replies.put(line)
        replies.put(None)

    reader = threading.Thread(target=read, daemon=True)
    reader.start()

    def send(command):
        if command["command"] == "mpv_load":
            assert command["url"].startswith(base + "/api/v1/")
            assert all(sub["url"].startswith(base + "/api/v1/") for sub in command.get("subtitles") or [])
        print(json.dumps(command), file=process.stdin, flush=True)
        reply = replies.get(timeout=12)
        assert reply, "mpv_bridge exited before replying"
        return json.loads(reply)

    try:
        yield send
    finally:
        with suppress(BrokenPipeError):
            process.stdin.close()
        try:
            process.wait(timeout=8)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            raise
        reader.join(timeout=2)
        process.stdout.close()
        assert process.returncode == 0, process.returncode


def desktop(ctx, send):
    browser, page, token = sign_in(ctx, "mpv")
    page.expose_function("nativeCommand", send)
    page.add_init_script(ADAPTER)
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    return browser, page, token


def recovery(ctx, item_id):
    failure = None
    loads = 0
    stops = 0

    def invoke(command):
        nonlocal failure, loads, stops
        if command["command"] == "mpv_stop":
            stops += 1
        if command["command"] == "mpv_load":
            loads += 1
            if loads == 1:
                reply = send({**command, "url": ctx["base"] + "/api/v1/missing.mkv"})
                assert "Ok" in reply["result"]

                def failed():
                    reply["events"].extend(send({"command": "events"})["events"])
                    return next((event for event in reply["events"] if event["kind"] == "playback_error"), None)

                failure = wait_until(failed, 6, "libmpv to report the missing media", 0.05)
                return reply
        return send(command)

    with native_engine(ctx["base"]) as send:
        browser, page, token = desktop(ctx, invoke)
        sessions, stopped = observe_jobs(page)
        play = page.get_by_test_id("detail-play-btn")
        play.click()
        fallback = page.get_by_test_id("mpv-fallback-error")
        fallback.wait_for(timeout=10_000)
        assert failure and failure["message"] == fallback.inner_text() and token not in failure["message"]
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("document.querySelector('video')?.currentTime > 0.25")
        assert loads == 1 and stops == 1 and len(sessions) == 2
        assert sessions[0].json()["media_file_id"] == sessions[1].request.post_data_json["media_file_id"]
        print(f"[ok] real native load failed before invoke returned: {failure['message']}; HTML5 advanced")
        page.get_by_test_id("close-player-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(state="detached")
        play.click()
        stage = page.get_by_test_id("mpv-stage")
        stage.wait_for()
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) >= 250, 8, "native video advancing")
        assert abs(int(stage.get_attribute("data-duration-ms")) - 24000) < 100
        toggle = page.get_by_test_id("mpv-play-toggle")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "mpv paused")
        page.get_by_test_id("mpv-rate-select").select_option("1.25")
        audio = page.get_by_test_id("mpv-audio-select")
        audio.select_option("2")
        wait_until(lambda: audio.input_value() == "2", 5, "native commentary selected")
        scrub = page.get_by_test_id("mpv-seek")
        box = scrub.bounding_box()
        scrub.click(position={"x": box["width"] * 7.33 / 24, "y": box["height"] / 2})

        def saved():
            stage.wait_for()
            progress = ctx["api"]("GET", f"/api/v1/items/{item_id}", token=token)["summary"].get("progress") or {}
            if abs(progress.get("position_ms", 0) - 7330) < 120:
                return progress

        progress = wait_until(saved, 9, "native progress saved")
        assert progress["playback_rate"] == 1.25 and progress["selected_audio_stream"] == 2, progress
        print(f"[ok] real mpv saved commentary at {progress['position_ms']} ms, paused at 1.25x")
        with page.expect_response(SESSION, timeout=8000) as replacement:
            page.evaluate("detail => window.dispatchEvent(new CustomEvent('prism:mpv-event', {detail}))", failure)
        request = replacement.value.request.post_data_json
        assert request["item_id"] == item_id and request["media_file_id"] == sessions[2].json()["media_file_id"]
        assert request["audio_stream_index"] == 2 and abs(request["start_position_ms"] - 7330) < 120
        assert replacement.value.json()["delivery"] == "worker_hls"
        position = check_position(video)
        attach_meter(video)
        video.evaluate("video => video.play()")
        tone = hear(video, 880)
        with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
            page.get_by_test_id("close-player-btn").click()
        assert loads == 2 and stops == 2 and len(sessions) == 4
        assert stopped == [replacement.value.json()["session_id"]]
        print(f"[ok] replayed fatal event: browser kept red frame at {position:.3f} s, 1.25x and {tone} Hz; one retry")
        browser.close()


if __name__ == "__main__":
    run_movie_test(make_movie, recovery)
