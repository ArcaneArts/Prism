package art.arcane.prism.mobilenative

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.media.app.NotificationCompat.MediaStyle
import java.net.URL
import java.util.concurrent.Executors

/**
 * Foreground `mediaPlayback` service that keeps WebView audio alive in the background and exposes a
 * MediaSession (lock screen, notification shade, Bluetooth/headset buttons, Android Auto). Spoken-word
 * content (audiobooks, podcasts) gets 15s back / 30s forward controls; music gets previous / next.
 */
class BackgroundAudioService : Service() {
    data class NowPlaying(
        val title: String,
        val artist: String?,
        val album: String?,
        val artworkUrl: String?,
        val durationMs: Long?,
        val positionMs: Long?,
        val playbackRate: Float,
        val playing: Boolean,
        val skipByTime: Boolean,
    )

    /** `(action, intervalSeconds, positionMs)` */
    fun interface CommandListener {
        fun onCommand(action: String, intervalSeconds: Int?, positionMs: Long?)
    }

    companion object {
        private const val CHANNEL_ID = "prism_playback"
        private const val NOTIFICATION_ID = 0x5052
        private const val ACTION_UPDATE = "art.arcane.prism.audio.UPDATE"
        private const val ACTION_COMMAND = "art.arcane.prism.audio.COMMAND"
        private const val EXTRA_COMMAND = "command"

        @Volatile var commandListener: CommandListener? = null
        /** The Android Auto player mirrors what the web player reports here. */
        @Volatile var nowPlayingListener: ((NowPlaying?) -> Unit)? = null
        @Volatile private var current: NowPlaying? = null
        @Volatile private var running = false

        fun nowPlaying(): NowPlaying? = current

        /** Sends a transport command to the web player, as the lock screen would. */
        fun command(action: String, intervalSeconds: Int? = null, positionMs: Long? = null) {
            commandListener?.onCommand(action, intervalSeconds, positionMs)
        }

        fun update(context: Context, info: NowPlaying) {
            current = info
            nowPlayingListener?.invoke(info)
            val intent = Intent(context, BackgroundAudioService::class.java).setAction(ACTION_UPDATE)
            if (info.playing) ContextCompat.startForegroundService(context, intent)
            else if (running) context.startService(intent)
        }

        fun clear(context: Context) {
            current = null
            nowPlayingListener?.invoke(null)
            context.stopService(Intent(context, BackgroundAudioService::class.java))
            // Pausing detached this notification from the foreground service.
            context.getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_ID)
        }
    }

    private lateinit var session: MediaSessionCompat
    private val artworkLoader = Executors.newSingleThreadExecutor()
    @Volatile private var artworkUrl: String? = null
    @Volatile private var artwork: Bitmap? = null

    override fun onCreate() {
        super.onCreate()
        running = true
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "Playback", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Prism audio and video playback controls"
                setShowBadge(false)
            },
        )
        session = MediaSessionCompat(this, "PrismPlayback").apply {
            setCallback(object : MediaSessionCompat.Callback() {
                override fun onPlay() = dispatch("play")
                override fun onPause() = dispatch("pause")
                override fun onStop() = dispatch("stop")
                override fun onSkipToNext() = dispatch("next")
                override fun onSkipToPrevious() = dispatch("previous")
                override fun onFastForward() = dispatch("skipForward", 30)
                override fun onRewind() = dispatch("skipBackward", 15)
                override fun onSeekTo(pos: Long) = dispatch("seek", positionMs = pos)
            })
            isActive = true
        }
    }

    private fun dispatch(action: String, interval: Int? = null, positionMs: Long? = null) {
        commandListener?.onCommand(action, interval, positionMs)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (current != null && intent?.action == ACTION_COMMAND) {
            when (val cmd = intent.getStringExtra(EXTRA_COMMAND)) {
                "skipForward" -> dispatch(cmd, 30)
                "skipBackward" -> dispatch(cmd, 15)
                null -> Unit
                else -> dispatch(cmd)
            }
        }
        val info = current
        if (info == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        publish(info)
        return START_NOT_STICKY
    }

    private fun publish(info: NowPlaying) {
        loadArtwork(info)
        val meta = MediaMetadataCompat.Builder()
            .putString(MediaMetadataCompat.METADATA_KEY_TITLE, info.title)
            .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, info.artist)
            .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, info.album)
        info.durationMs?.let { meta.putLong(MediaMetadataCompat.METADATA_KEY_DURATION, it) }
        artwork?.takeIf { artworkUrl == info.artworkUrl }?.let { meta.putBitmap(MediaMetadataCompat.METADATA_KEY_ART, it) }
        session.setMetadata(meta.build())

        val base = PlaybackStateCompat.ACTION_PLAY or PlaybackStateCompat.ACTION_PAUSE or
            PlaybackStateCompat.ACTION_PLAY_PAUSE or PlaybackStateCompat.ACTION_SEEK_TO or PlaybackStateCompat.ACTION_STOP
        val actions = if (info.skipByTime) {
            base or PlaybackStateCompat.ACTION_FAST_FORWARD or PlaybackStateCompat.ACTION_REWIND
        } else {
            base or PlaybackStateCompat.ACTION_SKIP_TO_NEXT or PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS
        }
        session.setPlaybackState(
            PlaybackStateCompat.Builder()
                .setActions(actions)
                .setState(
                    if (info.playing) PlaybackStateCompat.STATE_PLAYING else PlaybackStateCompat.STATE_PAUSED,
                    info.positionMs ?: PlaybackStateCompat.PLAYBACK_POSITION_UNKNOWN,
                    if (info.playing) info.playbackRate else 0f,
                )
                .build(),
        )

        val notification = buildNotification(info)
        if (info.playing) {
            val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK else 0
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, type)
        } else {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_DETACH)
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification)
        }
    }

    private fun commandIntent(command: String, requestCode: Int): PendingIntent =
        PendingIntent.getService(
            this, requestCode,
            Intent(this, BackgroundAudioService::class.java).setAction(ACTION_COMMAND).putExtra(EXTRA_COMMAND, command),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    private fun buildNotification(info: NowPlaying): Notification {
        val launch = packageManager.getLaunchIntentForPackage(packageName)?.let {
            PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        }
        val playPause = if (info.playing) {
            NotificationCompat.Action(android.R.drawable.ic_media_pause, "Pause", commandIntent("pause", 2))
        } else {
            NotificationCompat.Action(android.R.drawable.ic_media_play, "Play", commandIntent("play", 2))
        }
        val (left, right) = if (info.skipByTime) {
            NotificationCompat.Action(android.R.drawable.ic_media_rew, "Back 15 seconds", commandIntent("skipBackward", 1)) to
                NotificationCompat.Action(android.R.drawable.ic_media_ff, "Forward 30 seconds", commandIntent("skipForward", 3))
        } else {
            NotificationCompat.Action(android.R.drawable.ic_media_previous, "Previous", commandIntent("previous", 1)) to
                NotificationCompat.Action(android.R.drawable.ic_media_next, "Next", commandIntent("next", 3))
        }
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(info.title)
            .setContentText(info.artist)
            .setSubText(info.album)
            .setLargeIcon(artwork?.takeIf { artworkUrl == info.artworkUrl })
            .setContentIntent(launch)
            .setDeleteIntent(commandIntent("stop", 4))
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setOnlyAlertOnce(true)
            .setOngoing(info.playing)
            .addAction(left)
            .addAction(playPause)
            .addAction(right)
            .setStyle(MediaStyle().setMediaSession(session.sessionToken).setShowActionsInCompactView(0, 1, 2))
            .build()
    }

    private fun loadArtwork(info: NowPlaying) {
        val url = info.artworkUrl
        if (url == artworkUrl) return
        artworkUrl = url
        artwork = null
        if (url == null) return
        artworkLoader.execute {
            val bmp = runCatching { URL(url).openStream().use { BitmapFactory.decodeStream(it) } }.getOrNull() ?: return@execute
            Handler(mainLooper).post {
                if (artworkUrl != url) return@post
                artwork = bmp
                current?.let { publish(it) }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        running = false
        artworkUrl = null
        session.isActive = false
        session.release()
        artworkLoader.shutdownNow()
        super.onDestroy()
    }
}
