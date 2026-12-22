package art.arcane.prism.mobilenative

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import java.io.File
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

@OptIn(UnstableApi::class)
class CarNativePlayback(
    private val engine: Player,
    private val client: CarPlaybackClient,
    private val io: ExecutorService,
) : SimpleBasePlayer(engine.applicationLooper) {
    private val main = Handler(engine.applicationLooper)
    private val clock = CarProgressClock()
    private data class Entry(val item: MediaItem, val node: CarNode, var durationMs: Long? = node.durationMs)

    private var queue = emptyList<Entry>()
    private var index = 0
    private var targetMs = 0L
    private var fileId: String? = null
    private var source: CarSource? = null
    private var positioning = false
    private var state = Player.STATE_IDLE
    private var failure: PlaybackException? = null
    private var wantsPlayback = false
    private var playReason = Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST
    @Volatile private var generation = 0L
    private var ioSlot: CarSource? = null

    private val position: Long
        get() = if (positioning) targetMs else source?.let { it.streamStartMs + engine.currentPosition } ?: targetMs

    private val length: Long?
        get() = queue.getOrNull(index)?.durationMs
            ?: source?.takeUnless { it.converted }?.let { engine.duration.takeIf { duration -> duration > 0 } }

    private val tick = object : Runnable {
        override fun run() {
            if (source == null || !engine.isPlaying) return
            report(force = false)
            main.postDelayed(this, 1_000)
        }
    }

    private val listener = object : Player.Listener {
        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            if (source == null || positioning) return
            wantsPlayback = playWhenReady
            playReason = reason
        }

        override fun onEvents(player: Player, events: Player.Events) {
            val opened = source ?: return
            when {
                player.playerError != null -> fail("Prism couldn't play this item. Try opening it again.")
                positioning && player.playbackState == Player.STATE_READY -> {
                    positioning = false
                    val relative = opened.relativePosition(targetMs)
                    if (player.currentPosition != relative) player.seekTo(relative)
                    player.playWhenReady = wantsPlayback
                    state = player.playbackState
                    report()
                }
                player.playbackState == Player.STATE_ENDED -> {
                    targetMs = length ?: position
                    report(completed = true)
                    if (index < queue.lastIndex) select(index + 1, C.TIME_UNSET)
                    else {
                        wantsPlayback = false
                        detach(Player.STATE_ENDED)
                    }
                }
                else -> {
                    val positioned = state == Player.STATE_BUFFERING && player.playbackState == Player.STATE_READY
                    state = player.playbackState
                    if (!positioning && (positioned || events.contains(Player.EVENT_PLAY_WHEN_READY_CHANGED) ||
                        events.contains(Player.EVENT_POSITION_DISCONTINUITY))) report()
                }
            }
            main.removeCallbacks(tick)
            if (player.isPlaying) main.postDelayed(tick, 1_000)
            invalidateState()
        }
    }

    init {
        engine.addListener(listener)
    }

    override fun getState(): State {
        val commands = Player.Commands.Builder().addAll(
            Player.COMMAND_PLAY_PAUSE, Player.COMMAND_STOP, Player.COMMAND_RELEASE, Player.COMMAND_PREPARE,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_METADATA, Player.COMMAND_GET_TIMELINE,
            Player.COMMAND_SET_MEDIA_ITEM, Player.COMMAND_CHANGE_MEDIA_ITEMS,
        )
        if (queue.isNotEmpty()) {
            commands.addAll(Player.COMMAND_SEEK_TO_MEDIA_ITEM, Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
                Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, Player.COMMAND_SEEK_BACK, Player.COMMAND_SEEK_FORWARD,
                Player.COMMAND_SEEK_TO_PREVIOUS)
            if (index > 0) commands.add(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
            if (index < queue.lastIndex) commands.addAll(Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
        }
        val playlist = queue.mapIndexed { slot, entry ->
            val duration = if (slot == index) length else entry.durationMs
            MediaItemData.Builder(slot to entry.item.mediaId).setMediaItem(entry.item)
                .setDurationUs(duration?.let { it * 1_000 } ?: C.TIME_UNSET).setIsSeekable(true).build()
        }
        return State.Builder().setAvailableCommands(commands.build())
            .setPlaylist(playlist).setCurrentMediaItemIndex(index)
            .setPlaybackState(state).setPlayerError(failure)
            .setPlayWhenReady(wantsPlayback, playReason)
            .setPlaybackSuppressionReason(if (source == null) Player.PLAYBACK_SUPPRESSION_REASON_NONE else engine.playbackSuppressionReason)
            .setSeekBackIncrementMs(15_000).setSeekForwardIncrementMs(30_000)
            .setContentPositionMs(PositionSupplier { position })
            .setContentBufferedPositionMs(PositionSupplier { source?.let { it.streamStartMs + engine.bufferedPosition } ?: targetMs })
            .build()
    }

    private fun report(force: Boolean = true, completed: Boolean = false) {
        val opened = source ?: return
        val itemId = queue[index].node.run { itemId ?: id }
        val recorded = System.currentTimeMillis()
        if (!clock.shouldReport(recorded, engine.isPlaying, force)) return
        val duration = length
        val elapsed = if (completed) duration ?: position else position
        val speed = engine.playbackParameters.speed
        io.execute {
            runCatching { client.reportProgress(itemId, elapsed, duration, speed, completed, recorded, opened.ownerKey) }
        }
    }

    private fun detach(nextState: Int) {
        generation++
        source = null
        positioning = false
        state = nextState
        failure = null
        main.removeCallbacks(tick)
        engine.pause()
        engine.stop()
        engine.clearMediaItems()
        io.execute {
            ioSlot?.close()
            ioSlot = null
        }
    }

    private fun select(slot: Int, startMs: Long) {
        index = slot
        fileId = null
        val start = if (startMs == C.TIME_UNSET) queue[slot].node.queuedStartMs ?: 0 else startMs
        open(start)
    }

    private fun open(startMs: Long) {
        detach(Player.STATE_BUFFERING)
        val request = generation
        val item = queue[index].node
        val start = startMs.coerceIn(0, length ?: Long.MAX_VALUE)
        targetMs = start
        val version = fileId
        io.execute {
            if (request != generation) return@execute
            val result = runCatching { client.open(item.itemId ?: item.id, start, version) }
            ioSlot = result.getOrNull()
            main.post {
                if (request != generation) return@post
                result.fold({ opened ->
                    fileId = opened.mediaFileId
                    opened.durationMs?.let { queue[index].durationMs = it }
                    val media = MediaItem.Builder().setUri(opened.url)
                    if (opened.converted) media.setMimeType(MimeTypes.APPLICATION_M3U8)
                    engine.setMediaItem(media.build(), opened.relativePosition(start))
                    positioning = true
                    source = opened
                    engine.prepare()
                }, { error ->
                    fail(when (error) {
                        is CarPlaybackException, is CarBrowseException.NotSignedIn -> error.message!!
                        else -> "Prism couldn't open this item. Check the connection and try again."
                    })
                })
                invalidateState()
            }
        }
    }

    private fun fail(message: String) {
        targetMs = position
        wantsPlayback = false
        detach(Player.STATE_IDLE)
        failure = PlaybackException(message, null, PlaybackException.ERROR_CODE_IO_UNSPECIFIED)
    }

    override fun handleSetMediaItems(mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<*> {
        report()
        queue = mediaItems.mapNotNull(::entry)
        if (queue.isEmpty()) resetQueue() else select(startIndex.coerceIn(0, queue.lastIndex), startPositionMs)
        return Futures.immediateVoidFuture()
    }

    override fun handleAddMediaItems(index: Int, mediaItems: MutableList<MediaItem>): ListenableFuture<*> {
        val additions = mediaItems.mapNotNull(::entry)
        if (queue.isNotEmpty() && index <= this.index) this.index += additions.size
        queue = queue.toMutableList().apply { addAll(index, additions) }
        return Futures.immediateVoidFuture()
    }

    override fun handleMoveMediaItems(fromIndex: Int, toIndex: Int, newIndex: Int): ListenableFuture<*> {
        val order = queue.indices.toMutableList()
        val moved = order.subList(fromIndex, toIndex).toList()
        order.subList(fromIndex, toIndex).clear()
        order.addAll(newIndex, moved)
        index = order.indexOf(index).coerceAtLeast(0)
        queue = order.map { queue[it] }
        return Futures.immediateVoidFuture()
    }

    override fun handleRemoveMediaItems(fromIndex: Int, toIndex: Int): ListenableFuture<*> {
        val removed = index in fromIndex until toIndex
        if (removed) report()
        queue = queue.toMutableList().apply { subList(fromIndex, toIndex).clear() }
        when {
            queue.isEmpty() -> resetQueue()
            removed -> select(fromIndex.coerceAtMost(queue.lastIndex), C.TIME_UNSET)
            index >= toIndex -> index -= toIndex - fromIndex
        }
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> {
        if (queue.isNotEmpty() && state == Player.STATE_IDLE) open(targetMs)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        wantsPlayback = playWhenReady
        playReason = Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST
        if (source != null && !positioning) engine.playWhenReady = playWhenReady
        else if (playWhenReady && queue.isNotEmpty() && state != Player.STATE_BUFFERING) {
            open(if (state == Player.STATE_ENDED) 0 else targetMs)
        }
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        if (mediaItemIndex !in queue.indices) return Futures.immediateVoidFuture()
        if (mediaItemIndex != index) {
            report()
            select(mediaItemIndex, positionMs)
        } else {
            val target = positionMs.coerceIn(0, length ?: Long.MAX_VALUE)
            val opened = source
            if (opened == null || positioning || (opened.converted && (target < opened.streamStartMs ||
                    !engine.isCurrentMediaItemSeekable || opened.relativePosition(target) >= engine.duration))) {
                open(target)
            } else {
                engine.seekTo(opened.relativePosition(target))
            }
        }
        return Futures.immediateVoidFuture()
    }

    override fun handleStop(): ListenableFuture<*> {
        report()
        targetMs = position
        wantsPlayback = false
        detach(Player.STATE_IDLE)
        return Futures.immediateVoidFuture()
    }

    private fun resetQueue() {
        queue = emptyList()
        index = 0
        targetMs = 0
        fileId = null
        wantsPlayback = false
        detach(Player.STATE_IDLE)
    }

    override fun handleRelease(): ListenableFuture<*> {
        report()
        engine.removeListener(listener)
        resetQueue()
        engine.release()
        return Futures.immediateVoidFuture()
    }

    private fun entry(item: MediaItem): Entry? {
        val node = item.localConfiguration?.tag as? CarNode ?: return null
        return if (node.playable && item.mediaId == node.id) Entry(item, node) else null
    }

    /** Adapts the loopback server for `CarPlaybackClient`. */
    class Loopback(vaultDir: File) : CarLoopback {
        private val vault = OfflineVault(vaultDir)
        private val server = LoopbackDecryptServer(vaultLookup = { vault.existingCopy(it) })

        override fun registerEncrypted(link: S3PlaybackLink, params: DecryptionParams, contentType: String): String {
            server.start()
            return server.register(link, params, contentType)
        }

        override fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String): String {
            server.start()
            return server.registerReader(reader, size, contentType, windowBytes = 65_536)
        }

        override fun unregister(url: String) = server.unregister(url)

        fun stop() = server.stop()
    }

    companion object {
        const val SCHEME = "prism-car"

        fun uriFor(itemId: String): Uri = Uri.Builder().scheme(SCHEME).authority("item").appendPath(itemId).build()

        fun engine(context: Context): ExoPlayer = ExoPlayer.Builder(context)
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .build()
    }
}
