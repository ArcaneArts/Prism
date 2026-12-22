package art.arcane.prism.mobilenative

import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionError
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors
import java.io.File
import java.util.concurrent.Callable
import java.util.concurrent.Executors

/**
 * Android Auto: a Media3 library service over the worker's car tree.
 *
 * With the app running, playback stays in its web player (the one `BackgroundAudioService`
 * publishes): picking an item sends the queue to the web layer as a `playItems` remote command,
 * and transport buttons take the lock screen's command path. With the app closed, the car's own
 * session (linked by the web layer, see `CarAccount`) browses, and `CarNativePlayback` plays the
 * queue in ExoPlayer and reports progress. When the web player starts again, it takes over.
 */
@OptIn(UnstableApi::class)
class PrismCarService : MediaLibraryService() {
    private val io = MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor { r -> Thread(r, "prism-car-browse").apply { isDaemon = true } })
    private val reports = Executors.newSingleThreadExecutor { r -> Thread(r, "prism-car-progress").apply { isDaemon = true } }
    private lateinit var library: CarLibrary
    private lateinit var player: CarPlayer
    private lateinit var loopback: CarNativePlayback.Loopback
    private lateinit var native: CarNativePlayback
    private var session: MediaLibrarySession? = null
    private val main = Handler(Looper.getMainLooper())

    override fun onCreate() {
        super.onCreate()
        val auth = CarAccount.auth(this)
        // The car's own session when one is linked; else whatever the running app pushed in.
        val carSession = { auth.session() ?: CarBridge.session }
        library = CarLibrary(CarBrowseClient(carSession))
        loopback = CarNativePlayback.Loopback(File(filesDir, "prism-offline-vault"))
        // Progress made with no signal is kept on the phone and sent once the worker answers again.
        val playback = CarPlaybackClient(
            { auth.session() },
            loopback,
            owner = { auth.linkKey() },
            progressQueue = ProgressQueue(FilePendingProgressStore(File(filesDir, "prism-pending-progress.json"))),
        )
        native = CarNativePlayback(CarNativePlayback.engine(this), playback, reports)
        reports.execute { runCatching { playback.replayProgress() } }
        player = CarPlayer(Looper.getMainLooper(), library) { items, start, position ->
            main.post {
                if (library.node(items[start].mediaId) === items[start].localConfiguration?.tag) playNatively(items, start, position)
            }
        }
        CarBridge.onAccountChange = {
            library.clear()
            main.post {
                if (session != null) {
                    native.clearMediaItems()
                    session?.player = player
                }
            }
        }
        player.onNowPlaying(BackgroundAudioService.nowPlaying())
        BackgroundAudioService.nowPlayingListener = { info -> main.post { onWebNowPlaying(info) } }
        session = MediaLibrarySession.Builder(this, player, Callback()).setId("PrismCar").build()
    }

    private fun playingNatively(): Boolean = session?.player === native

    private fun playNatively(items: List<MediaItem>, startIndex: Int, startPositionMs: Long?) {
        val s = session ?: return
        if (s.player !== native) s.player = native
        native.setMediaItems(items, startIndex, startPositionMs ?: C.TIME_UNSET)
        native.prepare()
        native.play()
    }

    /** The web player is playing again: it owns playback, and the car mirrors it. */
    private fun onWebNowPlaying(info: BackgroundAudioService.NowPlaying?) {
        if (info?.playing == true && playingNatively()) {
            native.stop()
            session?.player = player
        }
        player.onNowPlaying(info)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? = session

    /**
     * While the web player plays, `BackgroundAudioService` owns the notification and the
     * foreground slot. Native playback needs its own, or Android stops the service.
     */
    override fun onUpdateNotification(session: MediaSession, startInForegroundRequired: Boolean) {
        if (session.player === native) super.onUpdateNotification(session, startInForegroundRequired)
    }

    override fun onDestroy() {
        BackgroundAudioService.nowPlayingListener = null
        CarBridge.onAccountChange = null
        session?.let {
            it.player = player
            it.release()
        }
        native.release()
        player.release()
        reports.execute { loopback.stop() }
        session = null
        io.shutdownNow()
        reports.shutdown()
        super.onDestroy()
    }

    private inner class Callback : MediaLibrarySession.Callback {
        override fun onGetLibraryRoot(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<MediaItem>> =
            Futures.immediateFuture(LibraryResult.ofItem(rootItem(), params))

        override fun onGetChildren(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            parentId: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = io.submit(Callable {
            try {
                val all = library.children(parentId).map(::toMediaItem)
                val from = (page.coerceAtLeast(0) * pageSize.coerceAtLeast(1)).coerceAtMost(all.size)
                val to = (from + pageSize.coerceAtLeast(1)).coerceAtMost(all.size)
                LibraryResult.ofItemList(ImmutableList.copyOf(all.subList(from, to)), params)
            } catch (e: CarBrowseException.NotSignedIn) {
                LibraryResult.ofError(SessionError(SessionError.ERROR_SESSION_AUTHENTICATION_EXPIRED, e.message ?: "Sign in on your phone"))
            } catch (e: Exception) {
                LibraryResult.ofError(SessionError(SessionError.ERROR_UNKNOWN, e.message ?: "Prism is unreachable"))
            }
        })

        override fun onGetItem(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            mediaId: String,
        ): ListenableFuture<LibraryResult<MediaItem>> {
            val item = if (mediaId == CarBrowseClient.ROOT) rootItem() else library.node(mediaId)?.let(::toMediaItem)
            return Futures.immediateFuture(
                item?.let { LibraryResult.ofItem(it, null) } ?: LibraryResult.ofError(SessionError.ERROR_BAD_VALUE),
            )
        }

        /** Android Auto sends just the tapped item; play its folder from there. */
        override fun onSetMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
            startIndex: Int,
            startPositionMs: Long,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            // The app is running again: hand the pick to its web player, not ExoPlayer.
            if (playingNatively() && CarBridge.playListener != null) {
                native.stop()
                mediaSession.player = player
            }
            if (mediaItems.size == 1) {
                val (queue, index) = library.queueFor(mediaItems[0].mediaId)
                if (queue.isNotEmpty()) {
                    return Futures.immediateFuture(
                        MediaSession.MediaItemsWithStartPosition(queue.map(::toMediaItem), index, resumeAt(queue[index], startPositionMs)),
                    )
                }
            }
            return Futures.immediateFuture(
                MediaSession.MediaItemsWithStartPosition(resolve(mediaItems), startIndex, startPositionMs),
            )
        }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> = Futures.immediateFuture(resolve(mediaItems).toMutableList())

        private fun resolve(items: List<MediaItem>): List<MediaItem> =
            items.mapNotNull { library.node(it.mediaId)?.takeIf(CarNode::playable)?.let(::toMediaItem) }
    }

    /** Where to start: what the car asked for, else where this profile left off. */
    private fun resumeAt(node: CarNode, requested: Long): Long =
        if (requested != C.TIME_UNSET && requested > 0) requested else node.progressMs?.takeIf { it > 0 } ?: C.TIME_UNSET

    companion object {
        fun rootItem(): MediaItem = MediaItem.Builder()
            .setMediaId(CarBrowseClient.ROOT)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle("Prism")
                    .setIsBrowsable(true)
                    .setIsPlayable(false)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
                    .build(),
            )
            .build()

        fun mediaType(kind: CarMediaKind): Int = when (kind) {
            CarMediaKind.MIXED -> MediaMetadata.MEDIA_TYPE_FOLDER_MIXED
            CarMediaKind.ALBUMS -> MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS
            CarMediaKind.PLAYLISTS -> MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS
            CarMediaKind.AUDIOBOOKS -> MediaMetadata.MEDIA_TYPE_FOLDER_AUDIO_BOOKS
            CarMediaKind.PODCASTS -> MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS
            CarMediaKind.ALBUM -> MediaMetadata.MEDIA_TYPE_ALBUM
            CarMediaKind.PLAYLIST -> MediaMetadata.MEDIA_TYPE_PLAYLIST
            CarMediaKind.PODCAST -> MediaMetadata.MEDIA_TYPE_PODCAST
            CarMediaKind.TRACK -> MediaMetadata.MEDIA_TYPE_MUSIC
            CarMediaKind.AUDIOBOOK -> MediaMetadata.MEDIA_TYPE_AUDIO_BOOK
            CarMediaKind.EPISODE -> MediaMetadata.MEDIA_TYPE_PODCAST_EPISODE
        }

        fun toMediaItem(node: CarNode): MediaItem {
            val meta = MediaMetadata.Builder()
                .setTitle(node.title)
                .setArtist(node.subtitle)
                .setSubtitle(node.subtitle)
                .setIsBrowsable(node.browsable)
                .setIsPlayable(node.playable)
                .setMediaType(mediaType(CarMediaKind.of(node)))
            node.artworkUrl?.let { meta.setArtworkUri(Uri.parse(it)) }
            node.durationMs?.let { meta.setDurationMs(it) }
            val progress = node.queuedStartMs
            if (progress != null && node.durationMs != null && node.durationMs > 0) {
                // Android Auto draws a progress bar from this extra.
                meta.setExtras(Bundle().apply {
                    putDouble("androidx.media.MediaItem.Extras.COMPLETION_PERCENTAGE", progress.toDouble() / node.durationMs)
                    putInt("android.media.extra.PLAYBACK_STATUS", 1)
                })
            }
            val item = MediaItem.Builder().setMediaId(node.id).setMediaMetadata(meta.build())
            if (node.playable) item.setUri(CarNativePlayback.uriFor(node.itemId ?: node.id)).setTag(node)
            return item.build()
        }
    }
}

/**
 * The head unit's view of the web player: one item (what the web player reports through
 * `BackgroundAudioService`) and transport commands that go back to it.
 */
@OptIn(UnstableApi::class)
class CarPlayer(
    looper: Looper,
    private val library: CarLibrary,
    /** Plays the queue in the car service when the app isn't there to take it. */
    private val playNatively: (List<MediaItem>, Int, Long?) -> Unit = { _, _, _ -> },
) : SimpleBasePlayer(looper) {
    private var info: BackgroundAudioService.NowPlaying? = null

    fun onNowPlaying(next: BackgroundAudioService.NowPlaying?) {
        info = next
        invalidateState()
    }

    override fun getState(): State {
        val commands = Player.Commands.Builder()
            .addAll(
                Player.COMMAND_PLAY_PAUSE,
                Player.COMMAND_STOP,
                Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_NEXT,
                Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_PREVIOUS,
                Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                Player.COMMAND_SEEK_BACK,
                Player.COMMAND_SEEK_FORWARD,
                Player.COMMAND_SET_MEDIA_ITEM,
                Player.COMMAND_CHANGE_MEDIA_ITEMS,
                Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
                Player.COMMAND_GET_METADATA,
                Player.COMMAND_GET_TIMELINE,
                Player.COMMAND_PREPARE,
            )
            .build()
        val builder = State.Builder()
            .setAvailableCommands(commands)
            .setSeekBackIncrementMs(15_000)
            .setSeekForwardIncrementMs(30_000)
        val np = info ?: return builder.setPlaybackState(Player.STATE_IDLE).build()
        val meta = MediaMetadata.Builder()
            .setTitle(np.title)
            .setArtist(np.artist)
            .setAlbumTitle(np.album)
            .setIsPlayable(true)
            .setIsBrowsable(false)
        np.artworkUrl?.let { meta.setArtworkUri(Uri.parse(it)) }
        val item = MediaItem.Builder().setMediaId("now-playing").setMediaMetadata(meta.build()).build()
        val data = MediaItemData.Builder("now-playing")
            .setMediaItem(item)
            .setDurationUs(np.durationMs?.let { it * 1000 } ?: C.TIME_UNSET)
            .build()
        val rate = if (np.playbackRate > 0f) np.playbackRate else 1f
        return builder
            .setPlaylist(listOf(data))
            .setCurrentMediaItemIndex(0)
            .setPlaybackState(Player.STATE_READY)
            .setPlayWhenReady(np.playing, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackParameters(PlaybackParameters(rate))
            .setContentPositionMs(
                SimpleBasePlayer.PositionSupplier.getExtrapolating(np.positionMs ?: 0, if (np.playing) rate else 0f),
            )
            .build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        BackgroundAudioService.command(if (playWhenReady) "play" else "pause")
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> = Futures.immediateVoidFuture()

    override fun handleStop(): ListenableFuture<*> {
        BackgroundAudioService.command("stop")
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val (action, interval, position) = CarTransport.seekAction(seekCommand, positionMs)
        BackgroundAudioService.command(action, interval, position)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetMediaItems(mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<*> {
        val nodes = mediaItems.mapNotNull { library.node(it.mediaId) }.filter { it.playable }
        val start = if (startIndex == C.INDEX_UNSET) 0 else startIndex
        val pos = if (startPositionMs == C.TIME_UNSET) null else startPositionMs
        if (!CarBridge.play(nodes, start, pos)) {
            val queue = nodes.map(PrismCarService::toMediaItem)
            if (queue.isNotEmpty()) playNatively(queue, start.coerceIn(0, queue.size - 1), pos ?: nodes.getOrNull(start)?.progressMs)
        }
        return Futures.immediateVoidFuture()
    }
}
