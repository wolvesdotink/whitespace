package ink.wolves.whitespace.vault

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.IOException
import kotlinx.coroutines.launch

/**
 * Hands a file to the person through the system's file dialog. The bytes go
 * from memory straight into the document the person made, so no copy lies in
 * a folder of the app.
 */
class SaveFileModule : Module() {
  private class Open(val bytes: ByteArray, val promise: Promise)

  private var open: Open? = null

  override fun definition() = ModuleDefinition {
    Name("WhitespaceSaveFile")

    AsyncFunction("save") { name: String, mediaType: String, bytes: ByteArray, promise: Promise ->
      if (open != null) throw CodedException("a dialog is open already")
      val dialog = Intent(Intent.ACTION_CREATE_DOCUMENT)
        .addCategory(Intent.CATEGORY_OPENABLE)
        .setType(mediaType)
        .putExtra(Intent.EXTRA_TITLE, name)
      appContext.throwingActivity.startActivityForResult(dialog, REQUEST)
      open = Open(bytes, promise)
    }

    OnActivityResult { _, answer ->
      val asked = open
      if (answer.requestCode == REQUEST && asked != null) {
        open = null
        val document = answer.data?.data
        if (answer.resultCode == Activity.RESULT_OK && document != null) {
          appContext.backgroundCoroutineScope.launch { write(asked, document) }
        } else {
          asked.bytes.fill(0)
          asked.promise.resolve(false)
        }
      }
    }
  }

  private fun write(asked: Open, document: Uri) {
    val resolver = appContext.throwingActivity.contentResolver
    try {
      val out = resolver.openOutputStream(document, "wt") ?: throw IOException("no document")
      out.use { it.write(asked.bytes) }
      asked.promise.resolve(true)
    } catch (_: Exception) {
      // Half an export is worse than none.
      runCatching { DocumentsContract.deleteDocument(resolver, document) }
      asked.promise.reject(CodedException("the document could not be written"))
    } finally {
      asked.bytes.fill(0)
    }
  }

  private companion object {
    const val REQUEST = 7301
  }
}
