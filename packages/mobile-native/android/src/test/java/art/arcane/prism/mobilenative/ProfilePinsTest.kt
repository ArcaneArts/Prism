package art.arcane.prism.mobilenative

import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.spec.GCMParameterSpec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test

/** JVM coverage of the record format. The OS prompt and Keystore require a device. */
class ProfilePinsTest {
    private val secret = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()

    private fun save() = Cipher.getInstance("AES/GCM/NoPadding").run {
        init(Cipher.ENCRYPT_MODE, secret)
        savePin("login/kids", "0048")
    }

    private fun read(key: String, saved: ByteArray) = Cipher.getInstance("AES/GCM/NoPadding").run {
        init(Cipher.DECRYPT_MODE, secret, GCMParameterSpec(128, saved, 0, 12))
        readPin(key, saved)
    }

    @Test fun aPinOnlyOpensForItsOwnProfileAndLogin() {
        val saved = save()
        assertEquals("0048", read("login/kids", saved))
        assertFalse(saved.contentEquals(save()))
        assertThrows(AEADBadTagException::class.java) { read("login/other", saved) }
        assertThrows(AEADBadTagException::class.java) { read("new/kids", saved) }
    }
}
