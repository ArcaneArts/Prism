package art.arcane.prism.mobilenative

import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class CarS3PlaybackLiveTest {
    private fun range(url: String, status: Int, start: Int = 1024): Pair<String?, ByteArray> {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.useCaches = false
            connection.connectTimeout = 30_000
            connection.readTimeout = 60_000
            connection.setRequestProperty("Range", "bytes=$start-${start + 63}")
            assertEquals(status, connection.responseCode)
            return connection.contentType to if (status == 206) connection.inputStream.use { it.readBytes() } else byteArrayOf()
        } finally {
            connection.disconnect()
        }
    }

    @Test fun rawTrackAfterExpiry() {
        val env = System.getenv()
        assumeNotNull(env["PRISM_LIVE_ANDROID_DIR"], env["PRISM_LIVE_RAW_TRACK"])
        val session = CarSession(env.getValue("PRISM_LIVE_WORKER_URL"), env.getValue("PRISM_LIVE_ACCESS_TOKEN"),
            "car-android", "android-phone")
        val remote = CarNativePlayback.Loopback(File(env.getValue("PRISM_LIVE_ANDROID_DIR"), "empty"))
        val client = CarPlaybackClient({ session }, remote, owner = { session.linkKey })
        val engine = CarNativePlayback.engine(RuntimeEnvironment.getApplication()).apply { volume = 0f }
        try {
            val source = client.open(env.getValue("PRISM_LIVE_RAW_TRACK"), 5_000)
            source.use {
                assertEquals("s3_direct", source.delivery)
                assertEquals("127.0.0.1", URL(source.url).host)
                val before = range(source.url, 206).second
                Thread.sleep(11_000)
                val (type, after) = range(source.url, 206, 2_500_000)
                assertEquals("audio/mpeg", type)
                File(env.getValue("PRISM_LIVE_RESULT")).writeBytes(before + after)
                engine.setMediaItem(MediaItem.fromUri(source.url), 130_000)
                engine.prepare()
                readyAt(engine, 130_000)
                assertTrue(engine.duration in 149_800..150_200)
                engine.stop()
                revoke(session)
                Thread.sleep(11_000)
                range(source.url, 502, 1_500_000)
            }
            range(source.url, 404)
        } finally {
            engine.release()
            remote.stop()
        }
    }

    private fun readyAt(engine: Player, position: Long) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(60)
        while (engine.playbackState != Player.STATE_READY || engine.currentPosition != position) {
            engine.playerError?.let { throw it }
            check(System.nanoTime() < deadline) { "Expected $position ms, got ${engine.currentPosition} ms" }
            shadowOf(Looper.getMainLooper()).idleFor(20, TimeUnit.MILLISECONDS)
            Thread.sleep(10)
        }
    }

    @Test fun playAfterLinkExpiry() {
        val env = System.getenv()
        assumeNotNull(env["PRISM_LIVE_ANDROID_DIR"], env["PRISM_LIVE_VAULT_TRACK"])
        val root = File(env.getValue("PRISM_LIVE_ANDROID_DIR"))
        val session = CarSession(env.getValue("PRISM_LIVE_WORKER_URL"), env.getValue("PRISM_LIVE_ACCESS_TOKEN"),
            env.getValue("PRISM_LIVE_DEVICE_ID"), "android-phone")
        val remote = CarNativePlayback.Loopback(File(root, "empty"))
        val local = CarNativePlayback.Loopback(File(root, "vault"))
        val track = env.getValue("PRISM_LIVE_TRACK")
        val downloaded = env.getValue("PRISM_LIVE_VAULT_TRACK")
        val online = AtomicBoolean(true)
        val streaming = CarPlaybackClient({ session }, remote, owner = { session.linkKey })
        val synced = CarPlaybackClient({ if (online.get()) session else null }, local, owner = { session.linkKey })
        val engine = CarNativePlayback.engine(RuntimeEnvironment.getApplication()).apply { volume = 0f }
        try {
            val first = streaming.open(track, 5_000)
            val second = synced.open(downloaded, 5_000)
            first.use {
                second.use {
                    val sources = mapOf(track to first, downloaded to second)
                    val before = sources.mapValues { (_, source) ->
                        assertEquals("s3_direct", source.delivery)
                        assertEquals("127.0.0.1", URL(source.url).host)
                        range(source.url, 206).second
                    }
                    engine.setMediaItem(MediaItem.fromUri(first.url), 5_000)
                    engine.prepare()
                    readyAt(engine, 5_000)
                    online.set(false)
                    Thread.sleep(11_000)
                    for ((item, source) in sources) {
                        val (type, bytes) = range(source.url, 206)
                        assertArrayEquals(before.getValue(item), bytes)
                        assertEquals("audio/mpeg", type)
                        File(root, item).writeBytes(bytes)
                    }
                    engine.seekTo(22_000)
                    readyAt(engine, 22_000)
                    engine.setMediaItem(MediaItem.fromUri(second.url), 5_000)
                    engine.prepare()
                    readyAt(engine, 5_000)
                    assertTrue(engine.duration in 29_900..30_100)
                    engine.stop()
                }
            }
            range(first.url, 404)
            range(second.url, 404)
        } finally {
            engine.release()
            remote.stop()
            local.stop()
        }
    }
}
