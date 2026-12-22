package art.arcane.prism.mobilenative

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeNotNull
import org.junit.Before
import org.junit.Test
import java.io.File

class OfflineSyncLiveTest {
    private val env = System.getenv()
    private lateinit var root: File
    private lateinit var session: CarSession
    private lateinit var sync: OfflineSyncEngine

    @Before fun setUp() {
        assumeNotNull(env["PRISM_LIVE_ANDROID_DIR"], env["PRISM_LIVE_DEVICE_ID"])
        root = File(env.getValue("PRISM_LIVE_ANDROID_DIR"))
        session = CarSession(env.getValue("PRISM_LIVE_WORKER_URL"), env.getValue("PRISM_LIVE_ACCESS_TOKEN"),
            env.getValue("PRISM_LIVE_DEVICE_ID"), "android-phone")
        sync = OfflineSyncEngine({ session }, OfflineVault(File(root, "vault")),
            OfflineManifest(File(root, "manifest.json")), File(root, "partial"))
    }

    @Test fun download() {
        val report = sync.run(env.getValue("PRISM_LIVE_DEVICE_ID"))
        assertTrue(report.failed.toString(), report.failed.isEmpty())
        assertEquals(2, report.downloaded.size)
        val again = sync.run(env.getValue("PRISM_LIVE_DEVICE_ID"))
        assertEquals(2, again.heldFiles)
        assertTrue(again.failed.isEmpty() && again.downloaded.isEmpty())
    }

    @Test fun removeAfterPause() {
        val report = sync.run(env.getValue("PRISM_LIVE_DEVICE_ID"))
        assertTrue(report.failed.isEmpty())
        assertEquals(0, report.heldFiles)
        File(root, "removed.json").writeText(report.toJson().toString())
    }
}
