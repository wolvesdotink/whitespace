package ink.wolves.whitespace.vault

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.sharedobjects.SharedRef

/**
 * Gives the pixels of an image over white: red, green and blue of each, row by
 * row. They are in sRGB, so they need no profile.
 */
class PixelsModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespacePixels")

    AsyncFunction("of") { image: SharedRef<Bitmap> ->
      val source = image.ref
      // Some rows at a time: another whole bitmap would be larger than what it gives.
      val strip = Bitmap.createBitmap(source.width, ROWS, Bitmap.Config.ARGB_8888)
      try {
        val pixels = overWhite(source, strip)
        mapOf("pixels" to pixels, "width" to source.width, "height" to source.height, "profile" to ByteArray(0))
      } finally {
        strip.recycle()
      }
    }
  }

  private fun overWhite(source: Bitmap, strip: Bitmap): ByteArray {
    val width = source.width
    val pixels = ByteArray(width * source.height * 3)
    val canvas = Canvas(strip)
    val colors = IntArray(width * ROWS)
    var at = 0
    for (top in 0 until source.height step ROWS) {
      val rows = minOf(ROWS, source.height - top)
      canvas.drawColor(Color.WHITE)
      canvas.drawBitmap(source, 0f, -top.toFloat(), null)
      strip.getPixels(colors, 0, width, 0, 0, width, rows)
      for (i in 0 until width * rows) {
        val color = colors[i]
        pixels[at++] = (color shr 16).toByte()
        pixels[at++] = (color shr 8).toByte()
        pixels[at++] = color.toByte()
      }
    }
    return pixels
  }

  private companion object {
    const val ROWS = 64
  }
}
