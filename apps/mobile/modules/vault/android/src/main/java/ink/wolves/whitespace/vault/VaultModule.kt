package ink.wolves.whitespace.vault

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.AtomicFile
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Holds the two storage keys of crates/ws-native, each wrapped by an AES key
 * of its own that stays in the Android Keystore, and hands them to the native
 * library. JavaScript gets neither.
 *
 * Wrapped keys and files are in the folder that no backup and no transfer to
 * another phone takes. Android removes both the folder and the Keystore's
 * keys with the app.
 */
class VaultModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespaceVault")

    Function("unlock") { unlock() }

    Function("forgetRootKey") {
      forget("root")
      unlock()
    }
  }

  private val store by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) } }

  private val folder: File
    get() {
      val context = appContext.reactContext ?: throw Exceptions.ReactContextLost()
      return File(context.noBackupFilesDir, "vault")
    }

  private fun unlock() {
    // Without the key that wrapped it, nothing in the folder opens again.
    if (!store.containsAlias(alias("device")) || !wrapped("device").baseFile.exists()) {
      forget("device")
      forget("root")
      folder.deleteRecursively()
    }
    val device = read("device") ?: make("device")
    val root = read("root") ?: make("root")
    check(open(device, root, folder.path)) { "the native library refused the storage keys" }
    device.fill(0)
    root.fill(0)
  }

  private fun alias(name: String) = "whitespace.vault.$name"

  private fun wrapped(name: String) = AtomicFile(File(folder, ".key-$name"))

  private fun forget(name: String) {
    store.deleteEntry(alias(name))
    wrapped(name).delete()
  }

  private fun read(name: String): ByteArray? {
    val key = store.getKey(alias(name), null) as SecretKey? ?: return null
    if (!wrapped(name).baseFile.exists()) return null
    val bytes = wrapped(name).readFully()
    val cipher = Cipher.getInstance(AES_GCM)
    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, NONCE))
    return cipher.doFinal(bytes, NONCE, bytes.size - NONCE)
  }

  private fun make(name: String): ByteArray {
    folder.mkdirs()
    val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
    val cipher = Cipher.getInstance(AES_GCM)
    cipher.init(Cipher.ENCRYPT_MODE, wrappingKey(name))
    val file = wrapped(name)
    val out = file.startWrite()
    out.write(cipher.iv + cipher.doFinal(key))
    file.finishWrite(out)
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

  /** `entry.rs` of crates/ws-native. */
  private external fun open(device: ByteArray, root: ByteArray, folder: String): Boolean

  private companion object {
    const val AES_GCM = "AES/GCM/NoPadding"
    const val NONCE = 12

    init {
      System.loadLibrary("ws_native")
    }
  }
}
