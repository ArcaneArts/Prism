package art.arcane.prism.mobilenative

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import com.getcapacitor.JSObject
import com.getcapacitor.PluginCall
import java.security.KeyStore
import java.util.concurrent.Executor
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private const val IV_SIZE = 12

// Only the cipher authenticated by the prompt may finish a save or read. Bind
// the value to its login and profile even if preferences are copied or reordered.
internal fun Cipher.savePin(key: String, pin: String): ByteArray {
    check(iv.size == IV_SIZE)
    updateAAD(key.toByteArray())
    return iv + doFinal(pin.toByteArray())
}

internal fun Cipher.readPin(key: String, saved: ByteArray): String {
    updateAAD(key.toByteArray())
    return String(doFinal(saved, IV_SIZE, saved.size - IV_SIZE), Charsets.UTF_8)
}

/** This key requires a fresh biometric for every operation. Background services cannot use it. */
internal class ProfilePins(private val activity: FragmentActivity, private val io: Executor) {
    private val prefs = activity.getSharedPreferences("prism_profile_pins", Context.MODE_PRIVATE)
    private val main = ContextCompat.getMainExecutor(activity)
    private var pending: PluginCall? = null
    private var prompt: BiometricPrompt? = null

    fun status(call: PluginCall, key: String) {
        val available = BiometricManager.from(activity).canAuthenticate(BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS
        call.resolve(JSObject().put("available", available).put("saved", prefs.contains(key)))
    }

    fun forget(call: PluginCall, key: String?) {
        main.execute {
            cancel()
            val edit = prefs.edit()
            if (key == null) edit.clear() else edit.remove(key)
            edit.apply()
            call.resolve()
        }
    }

    fun cancel() {
        val old = pending
        pending = null
        prompt?.cancelAuthentication()
        prompt = null
        old?.reject(UNAVAILABLE)
    }

    private fun prepare(saved: ByteArray?): Cipher {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val secret = store.getKey(ALIAS, null) as? SecretKey ?: run {
            check(saved == null)
            val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            generator.init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setUserAuthenticationRequired(true)
                    .setInvalidatedByBiometricEnrollment(true)
                    .setKeySize(256)
                    .build(),
            )
            generator.generateKey()
        }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        try {
            if (saved == null) cipher.init(Cipher.ENCRYPT_MODE, secret)
            else cipher.init(Cipher.DECRYPT_MODE, secret, GCMParameterSpec(128, saved, 0, IV_SIZE))
        } catch (e: KeyPermanentlyInvalidatedException) {
            // Changing the enrolled set makes every saved PIN unreadable.
            store.deleteEntry(ALIAS)
            prefs.edit().clear().apply()
            throw e
        }
        return cipher
    }

    fun authenticate(call: PluginCall, key: String, pin: String?) {
        main.execute {
            if (pending != null) {
                call.reject(UNAVAILABLE)
                return@execute
            }
            pending = call
            io.execute {
                try {
                    val saved = if (pin == null) Base64.decode(requireNotNull(prefs.getString(key, null)), Base64.NO_WRAP) else null
                    val cipher = prepare(saved)
                    main.execute { show(call, key, pin, saved, cipher) }
                } catch (_: Exception) {
                    main.execute { fail(call) }
                }
            }
        }
    }

    private fun fail(call: PluginCall) {
        if (pending !== call) return
        pending = null
        prompt = null
        call.reject(UNAVAILABLE)
    }

    private fun show(call: PluginCall, key: String, pin: String?, saved: ByteArray?, cipher: Cipher) {
        if (pending !== call) return
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationError(code: Int, message: CharSequence) = fail(call)

            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                if (pending !== call) return
                try {
                    check(result.cryptoObject?.cipher === cipher)
                    val reply = JSObject()
                    if (pin != null) {
                        val sealed = cipher.savePin(key, pin)
                        prefs.edit().putString(key, Base64.encodeToString(sealed, Base64.NO_WRAP)).apply()
                    } else {
                        reply.put("pin", cipher.readPin(key, requireNotNull(saved)))
                    }
                    pending = null
                    prompt = null
                    call.resolve(reply)
                } catch (_: Exception) {
                    fail(call)
                }
            }
        }
        try {
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(if (pin == null) "Use saved profile PIN" else "Save profile PIN on this device")
                .setAllowedAuthenticators(BIOMETRIC_STRONG)
                .setNegativeButtonText("Cancel")
                .build()
            prompt = BiometricPrompt(activity, main, callback)
            prompt?.authenticate(info, BiometricPrompt.CryptoObject(cipher))
        } catch (_: Exception) {
            fail(call)
        }
    }

    private companion object {
        const val ALIAS = "art.arcane.prism.profile-pins"
        const val UNAVAILABLE = "Can't use biometrics. Enter the profile PIN or account password."
    }
}
