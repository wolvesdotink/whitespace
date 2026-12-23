package ink.wolves.whitespace.vault

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.runtime.Runtime
import expo.modules.kotlin.sharedobjects.SharedRef

/** Paints an image over white, for a format without transparency. */
class WhiteModule : Module() {
  class Painted(bitmap: Bitmap, runtime: Runtime) : SharedRef<Bitmap>(bitmap, runtime) {
    override val nativeRefType = "image"

    override fun getAdditionalMemoryPressure() = ref.allocationByteCount
  }

  override fun definition() = ModuleDefinition {
    Name("WhitespaceWhite")

    AsyncFunction("behind") { image: SharedRef<Bitmap> ->
      val source = image.ref
      val white = Bitmap.createBitmap(source.width, source.height, Bitmap.Config.ARGB_8888)
      Canvas(white).apply {
        drawColor(Color.WHITE)
        drawBitmap(source, 0f, 0f, null)
      }
      Painted(white, runtime)
    }

    // Declared, so that JavaScript can release one.
    Class<Painted>("Painted") {}
  }
}
