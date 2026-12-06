package art.arcane.prism.mobilenative

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import java.io.File
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutorService

/** The car's own session on disk, in a Keystore-encrypted store separate from the web layer's. */
class KeystoreCarCredentialStore(private val keystore: KeystoreManager) : CarCredentialStore {
    override fun load(): CarCredentials? = runCatching { keystore.get(KEY) }.getOrNull()?.let(CarCredentials::fromJson)

    override fun save(credentials: CarCredentials?) {
        if (credentials == null) keystore.delete(KEY) else keystore.set(KEY, credentials.toJson())
    }

    private companion object {
        const val KEY = "car.credentials"
    }
}

/** One `CarAuth` per process, shared by the plugin (which links it) and the car service. */
object CarAccount {
    @Volatile private var instance: CarAuth? = null

    fun auth(context: Context): CarAuth = instance ?: synchronized(this) {
        instance ?: CarAuth(KeystoreCarCredentialStore(KeystoreManager(context.applicationContext, "prism_car_store")))
            .also { instance = it }
    }
}

/**
 * ExoPlayer for Android Auto when the app isn't running. Queue items carry `prism-car://item/<id>`
 * URIs; the first time one loads, it gets a playback session from the worker and plays the
 * loopback URL (decrypting S3 on the phone, or proxying the worker stream with a fresh token).
 * Position goes back to the worker every 10 s while playing and on every pause, skip and seek.
 */
@OptIn(UnstableApi::class)
class CarNativePlayback(
    context: Context,
    private val client: CarPlaybackClient,
    private val io: ExecutorService,
) {
    private val sources = ConcurrentHashMap<String, CarSource>()
    private val main = Handler(Looper.getMainLooper())
    private val clock = CarProgressClock()
    private var last: Snapshot? = null

    private data class Snapshot(val itemId: String, val positionMs: Long, val durationMs: Long?, val rate: Float)

    val player: ExoPlayer

    init {
        val resolving = ResolvingDataSource.Factory(DefaultDataSource.Factory(context)) { spec -> resolve(spec) }
        player = ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(resolving))
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setSeekBackIncrementMs(15_000)
            .setSeekForwardIncrementMs(30_000)
            .build()
        player.addListener(Listener())
    }

    fun play(items: List<MediaItem>, startIndex: Int, startPositionMs: Long?) {
        sources.clear()
        player.setMediaItems(items, startIndex.coerceIn(0, maxOf(0, items.size - 1)), startPositionMs ?: C.TIME_UNSET)
        player.prepare()
        player.play()
    }

    fun stop() {
        report(force = true)
        player.stop()
    }

    fun release() {
        stop()
        main.removeCallbacksAndMessages(null)
        player.release()
    }

    private fun resolve(spec: DataSpec): DataSpec {
        if (spec.uri.scheme != SCHEME) return spec
        val itemId = spec.uri.lastPathSegment ?: throw IOException("no item in ${spec.uri}")
        val source = sources[itemId] ?: try {
            client.open(itemId, null).also { sources[itemId] = it }
        } catch (e: IOException) {
            throw e
        } catch (e: Exception) {
            throw IOException(e.message ?: "Prism couldn't start this item", e)
        }
        return spec.withUri(Uri.parse(source.url))
    }

    private fun snapshot(): Snapshot? {
        val item = player.currentMediaItem ?: return null
        val id = itemIdOf(item) ?: return null
        val duration = player.duration.takeIf { it != C.TIME_UNSET && it > 0 }
        return Snapshot(id, player.currentPosition, duration, player.playbackParameters.speed)
    }

    private fun report(force: Boolean, completed: Boolean = false, of: Snapshot? = snapshot()) {
        val snap = of ?: return
        if (!clock.shouldReport(System.currentTimeMillis(), player.isPlaying, force)) return
        io.execute {
            runCatching { client.reportProgress(snap.itemId, snap.positionMs, snap.durationMs, snap.rate, completed) }
        }
    }

    private val tick = object : Runnable {
        override fun run() {
            last = snapshot() ?: last
            report(force = false)
            if (player.isPlaying) main.postDelayed(this, 1_000)
        }
    }

    private inner class Listener : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            main.removeCallbacks(tick)
            if (isPlaying) main.post(tick) else report(force = true)
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            // The track that just ended (or was skipped) gets its final position first.
            val previous = last
            if (previous != null && previous.itemId != mediaItem?.let(::itemIdOf)) {
                val done = reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO
                report(force = true, completed = done, of = if (done) previous.copy(positionMs = previous.durationMs ?: previous.positionMs) else previous)
            }
            last = snapshot()
        }

        override fun onPositionDiscontinuity(oldPosition: Player.PositionInfo, newPosition: Player.PositionInfo, reason: Int) {
            if (reason == Player.DISCONTINUITY_REASON_SEEK) report(force = true)
        }

        override fun onPlaybackStateChanged(state: Int) {
            if (state == Player.STATE_ENDED) {
                val snap = snapshot() ?: return
                report(force = true, completed = true, of = snap.copy(positionMs = snap.durationMs ?: snap.positionMs))
            }
        }
    }

    /** Adapts the loopback server for `CarPlaybackClient`. */
    class Loopback(vaultDir: File) : CarLoopback {
        private val vault = OfflineVault(vaultDir)
        private val server = LoopbackDecryptServer(vaultLookup = { vault.existingCopy(it) })

        override fun registerEncrypted(presignedUrl: String, params: DecryptionParams): String {
            server.start()
            return server.register(presignedUrl, params, "application/octet-stream")
        }

        override fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String): String {
            server.start()
            return server.registerReader(reader, size, contentType)
        }

        fun stop() = server.stop()
    }

    companion object {
        const val SCHEME = "prism-car"

        fun uriFor(itemId: String): Uri = Uri.Builder().scheme(SCHEME).authority("item").appendPath(itemId).build()

        fun itemIdOf(item: MediaItem): String? =
            item.localConfiguration?.uri?.takeIf { it.scheme == SCHEME }?.lastPathSegment ?: item.mediaId.takeIf { it.isNotEmpty() }
    }
}
