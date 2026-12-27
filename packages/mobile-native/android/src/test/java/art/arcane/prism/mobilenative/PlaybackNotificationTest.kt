package art.arcane.prism.mobilenative

import android.app.NotificationManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class PlaybackNotificationTest {
    @Test fun closingAPausedRoomRemovesItsControls() {
        val service = Robolectric.buildService(BackgroundAudioService::class.java).create()
        val context = service.get()
        val notifications = context.getSystemService(NotificationManager::class.java)
        val movie = BackgroundAudioService.NowPlaying(
            "Film", null, null, null, 45_000, 12_500, 1f, playing = false, skipByTime = true,
        )
        val commands = mutableListOf<String>()
        BackgroundAudioService.commandListener = BackgroundAudioService.CommandListener { action, _, _ -> commands.add(action) }
        try {
            BackgroundAudioService.update(context, movie)
            context.onStartCommand(null, 0, 1)
            val paused = notifications.activeNotifications.single().notification
            assertEquals(listOf("Back 15 seconds", "Play", "Forward 30 seconds"), paused.actions.map { it.title })
            val play = shadowOf(paused.actions[1].actionIntent).savedIntent
            context.onStartCommand(play, 0, 2)
            assertEquals(listOf("play"), commands)
            BackgroundAudioService.clear(context)
            context.onStartCommand(play, 0, 3)
            assertEquals("old Play after clear", listOf("play"), commands)
            assertTrue("paused room still on the lock screen", notifications.activeNotifications.isEmpty())
        } finally {
            BackgroundAudioService.commandListener = null
            BackgroundAudioService.clear(context)
            service.destroy()
        }
    }
}
