package ink.wolves.whitespace.vault

import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/**
 * Opens a document that the person picked, for reading alone, and hands it to
 * crates/ws-native. The document has no path that the app may open, and stays
 * where it is: nothing copies it first.
 */
class PickedFileModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespacePickedFile")

    /** `source` is missing for a document that is no file on this phone, as a cloud app can give one. */
    AsyncFunction("open") { document: Uri ->
      val resolver = (appContext.reactContext ?: throw Exceptions.ReactContextLost()).contentResolver
      // The picker of expo-file-system keeps the right to read and write it for good.
      runCatching {
        resolver.releasePersistableUriPermission(
          document,
          Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
        )
      }
      val name = runCatching {
        resolver.query(document, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
          if (it.moveToFirst()) it.getString(0) else null
        }
      }.getOrNull()
      val file = runCatching { resolver.openFileDescriptor(document, "r") }.getOrNull()
      val size = file?.statSize ?: -1
      if (file == null || size < 0) {
        file?.close()
        mapOf("name" to name)
      } else {
        mapOf("name" to name, "size" to size.toDouble(), "source" to hold(file.detachFd()))
      }
    }
  }

  /** `entry.rs` of crates/ws-native, which owns the open file from then on. */
  private external fun hold(file: Int): String

  private companion object {
    init {
      System.loadLibrary("ws_native")
    }
  }
}
