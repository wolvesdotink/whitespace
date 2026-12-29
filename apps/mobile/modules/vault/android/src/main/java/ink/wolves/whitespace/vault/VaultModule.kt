package ink.wolves.whitespace.vault

import android.app.KeyguardManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.system.Os
import android.system.OsConstants
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.launch

/**
 * Holds the two storage keys of crates/ws-native, each wrapped by an AES key
 * of its own that stays in the Android Keystore, and hands them to the native
 * library: the one of the root key for one use at a time, and the other one
 * as the app starts. JavaScript gets neither.
 *
 * Wrapped keys and files are in the folder that no backup and no transfer to
 * another phone takes. Android removes both the folder and the Keystore's
 * keys with the app.
 */
class VaultModule : Module() {
  /** The question of `ask` that is open. Only the main thread reads and writes it. */
  private var question: Question? = null

  override fun definition() = ModuleDefinition {
    Name("WhitespaceVault")

    Function("unlock") { unlock() }

    Function("handRootKey") {
      val root = read("root") ?: make("root")
      try {
        check(hand(root)) { "the native library refused the key of the root key" }
      } finally {
        root.fill(0)
      }
    }

    Function("forgetRootKey") {
      forget("root")
      unlock()
    }

    Function("hasLock") { hasLock() }

    AsyncFunction("ask") { title: String, promise: Promise -> ask(title, promise) }
      .runOnQueue(Queues.MAIN)

    Function("closeQuestion") {
      appContext.mainQueue.launch { question?.answer("no") }
      Unit
    }

    OnActivityDestroys { question?.answer("no") }
  }

  /** Whether the phone has a PIN, a pattern or a password, without which nothing can ask. */
  private fun hasLock(): Boolean {
    val context = appContext.reactContext ?: throw Exceptions.ReactContextLost()
    return context.getSystemService(KeyguardManager::class.java).isDeviceSecure
  }

  /** `ScreenLock` of apps/mobile/src/session/screenLock.ts says what each answer means. */
  private fun ask(title: String, promise: Promise) {
    question?.answer("no")
    if (!hasLock()) return promise.resolve("cannot")
    val activity = appContext.currentActivity as? FragmentActivity
    // `authenticate` shows nothing in these, and says so to nobody.
    if (
      activity == null || activity.isFinishing || activity.isDestroyed ||
      activity.supportFragmentManager.isStateSaved
    ) {
      return promise.resolve("no")
    }
    val asked = Question(promise)
    val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), asked)
    asked.prompt = prompt
    question = asked
    prompt.authenticate(
      BiometricPrompt.PromptInfo.Builder()
        .setTitle(title)
        // Nothing is tied to it, so a weaker face or finger does. Android below 11 takes no
        // stronger one together with the code of the screen.
        .setAllowedAuthenticators(BIOMETRIC_WEAK or DEVICE_CREDENTIAL)
        .build(),
    )
  }

  /**
   * One question of `ask`. The first answer counts, and with it the module lets go of the question
   * and of the activity that it holds. A finger that does not fit is no answer: the system asks on.
   */
  private inner class Question(private val promise: Promise) :
    BiometricPrompt.AuthenticationCallback() {
    var prompt: BiometricPrompt? = null

    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) =
      answer("yes")

    override fun onAuthenticationError(code: Int, message: CharSequence) = answer("no")

    fun answer(given: String) {
      if (question !== this) return
      question = null
      // The library keeps one callback for an activity, so the end of the question before this
      // one can arrive here. The sheet of this one must not stay then.
      if (given == "no") prompt?.cancelAuthentication()
      promise.resolve(given)
    }
  }

  private val store by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) } }

  private val folder: File
    get() {
      val context = appContext.reactContext ?: throw Exceptions.ReactContextLost()
      return File(context.noBackupFilesDir, "vault")
    }

  private fun unlock() {
    // Without the wrapped key, nothing in the folder opens again. A missing
    // Keystore entry does not count: see `read`.
    if (!wrapped("device").exists()) {
      forget("device")
      forget("root")
      folder.deleteRecursively()
    }
    val device = read("device") ?: make("device")
    try {
      check(open(device, folder.path)) { "the native library refused the storage key" }
    } finally {
      device.fill(0)
    }
  }

  private fun alias(name: String) = "whitespace.vault.$name"

  private fun wrapped(name: String) = File(folder, ".key-$name")

  /** The file first, and for good: a file whose Keystore key is gone would fail each start. */
  private fun forget(name: String) {
    if (wrapped(name).exists()) {
      if (!wrapped(name).delete()) throw IOException("the $name key was not removed")
      val open = Os.open(folder.path, OsConstants.O_RDONLY, 0)
      try {
        Os.fsync(open)
      } finally {
        Os.close(open)
      }
    }
    store.deleteEntry(alias(name))
  }

  /**
   * `null` only if no wrapped key is there. Before Android 12 the Keystore
   * names no key also when its service fails, so a file without a key is an
   * error: the key can answer the next time.
   */
  private fun read(name: String): ByteArray? {
    if (!wrapped(name).exists()) return null
    val key = store.getKey(alias(name), null) as SecretKey?
      ?: throw IOException("the Keystore gave no $name key")
    val bytes = wrapped(name).readBytes()
    val cipher = Cipher.getInstance(AES_GCM)
    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, NONCE))
    return cipher.doFinal(bytes, NONCE, bytes.size - NONCE)
  }

  /**
   * Only where no wrapped key is: the Keystore's new key would lock an old
   * one in for good if the write below failed.
   */
  private fun make(name: String): ByteArray {
    folder.mkdirs()
    val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
    val cipher = Cipher.getInstance(AES_GCM)
    cipher.init(Cipher.ENCRYPT_MODE, wrappingKey(name))
    // Written whole before it gets its name: half a wrapped key would never
    // open. Not `AtomicFile`, which before Android 11 writes a new file in
    // place. The folder's sync after the first file covers the new name.
    val next = File(folder, ".key-$name.new")
    FileOutputStream(next).use {
      it.write(cipher.iv + cipher.doFinal(key))
      it.fd.sync()
    }
    if (!next.renameTo(wrapped(name))) throw IOException("the $name key was not stored")
    return key
  }

  /** A new Keystore key, in the phone's separate security chip where it has one. */
  private fun wrappingKey(name: String): SecretKey {
    fun generate(strongBox: Boolean): SecretKey {
      val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
      val spec = KeyGenParameterSpec.Builder(alias(name), purposes)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
      if (strongBox) spec.setIsStrongBoxBacked(true)
      return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        .apply { init(spec.build()) }
        .generateKey()
    }
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return generate(false)
    return try {
      generate(true)
    } catch (_: StrongBoxUnavailableException) {
      generate(false)
    }
  }

  /** `entry.rs` of crates/ws-native, as `hand`. */
  private external fun open(device: ByteArray, folder: String): Boolean

  private external fun hand(root: ByteArray): Boolean

  private companion object {
    const val AES_GCM = "AES/GCM/NoPadding"
    const val NONCE = 12

    init {
      System.loadLibrary("ws_native")
    }
  }
}
