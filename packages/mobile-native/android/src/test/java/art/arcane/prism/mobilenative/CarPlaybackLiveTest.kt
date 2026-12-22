package art.arcane.prism.mobilenative

import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MimeTypes
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class CarPlaybackLiveTest {
    private fun fetch(url: URL, expected: Set<Int> = setOf(200)): ByteArray {
        val connection = url.openConnection() as HttpURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 5_000
            connection.readTimeout = 10_000
            val code = connection.responseCode
            assertTrue("HTTP $code", code in expected)
            return if (code == 200) connection.inputStream.use { it.readBytes() } else byteArrayOf()
        } finally {
            connection.disconnect()
        }
    }

    private fun fragment(playlist: URL): ByteArray {
        val lines = fetch(playlist).decodeToString().lines()
        assertEquals("#EXTM3U", lines.first())
        val first = lines.first { it.isNotBlank() && !it.startsWith('#') }
        if (lines.any { it.startsWith("#EXT-X-STREAM-INF:") }) return fragment(URL(playlist, first))
        val init = lines.first { it.startsWith("#EXT-X-MAP:") }.substringAfter("URI=\"").substringBefore('"')
        return fetch(URL(playlist, init)) + fetch(URL(playlist, first))
    }

    @Test fun cappedTrackUsesScopedPlaylist() {
        val env = System.getenv()
        assumeNotNull(env["PRISM_LIVE_ANDROID_DIR"])
        val root = File(env.getValue("PRISM_LIVE_ANDROID_DIR"))
        val session = CarSession(env.getValue("PRISM_LIVE_WORKER_URL"), env.getValue("PRISM_LIVE_ACCESS_TOKEN"), "android-live", "kids")
        val loopback = CarNativePlayback.Loopback(File(root, "vault"))
        val client = CarPlaybackClient({ session }, loopback, owner = { session.linkKey })
        val track = env.getValue("PRISM_LIVE_TRACK")
        val direct = env.getValue("PRISM_LIVE_DIRECT_TRACK")
        val io = Executors.newSingleThreadExecutor()
        val engine = CarNativePlayback.engine(RuntimeEnvironment.getApplication()).apply { volume = 0f }
        val player = CarNativePlayback(engine, client, io)
        val retired = setOf(401, 403, 404)
        fun item(id: String, duration: Long) = PrismCarService.toMediaItem(
            CarNode(id, id, null, null, false, true, id, "track", duration, 7_000),
        )
        fun await(expected: String, done: () -> Boolean) {
            val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(15)
            while (!done()) {
                shadowOf(Looper.getMainLooper()).idleFor(20, TimeUnit.MILLISECONDS)
                if (!done()) player.playerError?.let { throw it }
                check(System.nanoTime() < deadline) { "Timed out waiting for $expected: ${player.playbackState}, position=${player.currentPosition}" }
                Thread.sleep(10)
            }
        }
        fun ready() = await("Media3 readiness") { player.playbackState == Player.STATE_READY }
        fun current() = URL(engine.currentMediaItem!!.localConfiguration!!.uri.toString())
        fun drain() = io.submit {}.get(15, TimeUnit.SECONDS)
        try {
            player.setMediaItems(listOf(item(track, 24_000), item(direct, 12_000)), 0, 8_000)
            player.prepare()
            player.play()
            player.pause()
            ready()
            assertFalse(player.playWhenReady)
            assertEquals("prism-car", player.currentMediaItem!!.localConfiguration!!.uri.scheme)
            assertTrue(player.currentMediaItem!!.mediaMetadata.extras == null)
            assertEquals(MimeTypes.APPLICATION_M3U8, engine.currentMediaItem!!.localConfiguration!!.mimeType)
            assertEquals(8_000L, player.currentPosition)
            assertTrue(player.duration in 23_900..24_100)
            val first = current()
            assertTrue(first.toString().startsWith(session.baseUrl + "/api/v1/transcode/") && first.path.contains("/native/"))
            File(root, "converted.mp4").writeBytes(fragment(first))
            player.seekTo(3_250)
            ready()
            assertEquals(3_250L, player.currentPosition)
            assertFalse(engine.playWhenReady)
            fetch(first, retired)
            val second = current()
            player.seekTo(22_500)
            ready()
            assertEquals(22_500L, player.currentPosition)
            player.seekToNextMediaItem()
            ready()
            assertEquals(direct, player.currentMediaItem!!.mediaId)
            assertEquals(0L, player.currentPosition)
            fetch(second, retired)
            val local = current()
            assertEquals("127.0.0.1", local.host)
            player.seekTo(0, 22_500)
            ready()
            fetch(local, retired)
            val tail = current()
            player.play()
            await("automatic Next") { player.currentMediaItemIndex == 1 }
            player.pause()
            ready()
            assertEquals(0L, player.currentPosition)
            fetch(tail, retired)
            player.setMediaItem(item(track, 24_000), 22_500)
            ready()
            val finalTrack = current()
            player.play()
            await("queue end") { player.playbackState == Player.STATE_ENDED }
            drain()
            assertEquals(player.duration, player.currentPosition)
            fetch(finalTrack, retired)
            player.pause()
            player.setMediaItem(item(track, 24_000), 4_000)
            player.seekTo(1_000)
            player.seekTo(6_250)
            ready()
            assertEquals(6_250L, player.currentPosition)
            val last = current()
            val saved = player.currentPosition
            player.stop()
            drain()
            fetch(last, retired)
            client.open(track, 0).use { source ->
                fetch(URL(source.url))
                val logout = URL(session.baseUrl + "/api/v1/auth/logout").openConnection() as HttpURLConnection
                try {
                    logout.requestMethod = "POST"
                    logout.setRequestProperty("Authorization", "Bearer ${session.accessToken}")
                    assertEquals(204, logout.responseCode)
                } finally {
                    logout.disconnect()
                }
                fetch(URL(source.url), retired)
            }
            player.setMediaItem(item(track, 24_000))
            player.prepare()
            await("sign-in error") { player.playerError != null }
            assertEquals(Player.STATE_IDLE, player.playbackState)
            assertFalse(player.playWhenReady)
            assertTrue(player.playerError!!.message!!.contains("sign in"))
            File(root, "android-position-ms").writeText(saved.toString())
        } finally {
            player.release()
            io.shutdown()
            assertTrue(io.awaitTermination(20, TimeUnit.SECONDS))
            loopback.stop()
        }
    }
}
