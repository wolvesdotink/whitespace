package ink.wolves.whitespace.scanner

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.Looper
import android.util.Size
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.Promise
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView

/**
 * What the camera sees, for the QR code of an approval. The app reads the code
 * itself: `frame` gives it one picture at a time. The README says the rest.
 */
class ScannerModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespaceScanner")

    View(ScannerView::class) {
      Events("onEnd")

      AsyncFunction("frame") { view: ScannerView, promise: Promise -> view.frame(promise) }
    }
  }
}

/** The most pixels of a picture. */
private const val MAX_PIXELS = 1280 * 960

/**
 * Shows the camera on a surface, which Android turns as the phone is held. The
 * surface goes when the app or the page does, and the camera with it. All of
 * this runs on the main thread.
 */
class ScannerView(context: Context, appContext: AppContext) :
  ExpoView(context, appContext), SurfaceHolder.Callback {
  /** There is no camera, or it stopped by itself. */
  private val onEnd by EventDispatcher<Unit>()

  private val main = Handler(Looper.getMainLooper())
  private val cameras = context.getSystemService(CameraManager::class.java)
  private val lens = runCatching { lensOf(cameras) }.getOrNull()
  private val preview = SurfaceView(context)
  private var running: Running? = null

  /** Who waits for the next picture. */
  private var asked: Promise? = null

  init {
    if (lens != null) preview.holder.setFixedSize(lens.size.width, lens.size.height)
    preview.holder.addCallback(this)
    addView(preview)
  }

  fun frame(promise: Promise) {
    asked?.resolve(null)
    asked = promise
  }

  /** The whole picture in its own shape, in the middle. */
  override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
    val (width, height) = Pair(right - left, bottom - top)
    val (shownWidth, shownHeight) = lens?.shown(display?.rotation) ?: Pair(width, height)
    val scale = minOf(width.toFloat() / shownWidth, height.toFloat() / shownHeight)
    val (across, down) = Pair((shownWidth * scale).toInt(), (shownHeight * scale).toInt())
    preview.measure(
      MeasureSpec.makeMeasureSpec(across, MeasureSpec.EXACTLY),
      MeasureSpec.makeMeasureSpec(down, MeasureSpec.EXACTLY),
    )
    val (x, y) = Pair((width - across) / 2, (height - down) / 2)
    preview.layout(x, y, x + across, y + down)
  }

  override fun surfaceCreated(holder: SurfaceHolder) {
    if (lens == null) onEnd(Unit)
  }

  override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
    if (lens == null || running != null || Size(width, height) != lens.size) return
    running = Running(lens, holder.surface).also { it.start() }
  }

  override fun surfaceDestroyed(holder: SurfaceHolder) {
    running?.close()
    running = null
    asked?.resolve(null)
    asked = null
  }

  /** One opening of the camera. */
  private inner class Running(private val lens: Lens, private val surface: Surface) :
    CameraDevice.StateCallback() {
    private val pictures =
      ImageReader.newInstance(lens.size.width, lens.size.height, ImageFormat.YUV_420_888, 2)
    private var device: CameraDevice? = null
    private var closed = false

    // Without the permission `openCamera` throws, and the app asks for it before.
    @SuppressLint("MissingPermission")
    fun start() {
      pictures.setOnImageAvailableListener({ from ->
        // A picture can wait in the queue of the main thread while the reader closes.
        if (!closed) orEnd {
          from.acquireLatestImage()?.use { image ->
            asked?.resolve(pictureOf(image))
            asked = null
          }
        }
      }, main)
      orEnd { cameras.openCamera(lens.id, this, main) }
    }

    @Suppress("DEPRECATION") // The one that replaces it is not in Android 7 and 8.
    override fun onOpened(camera: CameraDevice) {
      device = camera
      if (closed) return camera.close()
      // The camera or the surface can be gone again by now, and then each of these throws.
      orEnd {
        val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
        val surfaces = listOf(surface, pictures.surface)
        surfaces.forEach(request::addTarget)
        camera.createCaptureSession(surfaces, object : CameraCaptureSession.StateCallback() {
          override fun onConfigured(session: CameraCaptureSession) {
            if (!closed) orEnd { session.setRepeatingRequest(request.build(), null, main) }
          }

          override fun onConfigureFailed(session: CameraCaptureSession) = end()
        }, main)
      }
    }

    override fun onDisconnected(camera: CameraDevice) {
      device = camera
      end()
    }

    override fun onError(camera: CameraDevice, error: Int) = onDisconnected(camera)

    fun close() {
      closed = true
      device?.close()
      pictures.close()
    }

    private fun orEnd(run: () -> Unit) {
      if (runCatching(run).isFailure) end()
    }

    private fun end() {
      if (closed) return
      close()
      onEnd(Unit)
    }
  }
}

/** The brightness of each pixel, which is the first plane of the picture. */
private fun pictureOf(image: Image): Map<String, Any> {
  val (width, height) = Pair(image.width, image.height)
  val plane = image.planes[0]
  val luma = ByteArray(width * height)
  for (y in 0 until height) {
    plane.buffer.position(y * plane.rowStride)
    plane.buffer.get(luma, y * width, width)
  }
  return mapOf("luma" to luma, "width" to width, "height" to height)
}

/** A camera, and the size of its pictures. */
private class Lens(val id: String, val size: Size, private val turned: Int) {
  /** The shape of the picture on a screen that is turned by `rotation` quarters. */
  fun shown(rotation: Int?): Pair<Int, Int> {
    val upright = (turned / 90 + (rotation ?: Surface.ROTATION_0)) % 2 == 0
    return if (upright) Pair(size.width, size.height) else Pair(size.height, size.width)
  }
}

/** The camera that looks away from the person, or the only one there is. */
private fun lensOf(cameras: CameraManager): Lens? {
  val known = cameras.cameraIdList.map { it to cameras.getCameraCharacteristics(it) }
  val (id, about) = known.firstOrNull { (_, about) ->
    about[CameraCharacteristics.LENS_FACING] == CameraCharacteristics.LENS_FACING_BACK
  } ?: known.firstOrNull() ?: return null
  val sizes = about[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP]
    ?.getOutputSizes(ImageFormat.YUV_420_888)
    ?.sortedBy { it.width * it.height } ?: return null
  val size = sizes.lastOrNull { it.width * it.height <= MAX_PIXELS } ?: sizes.firstOrNull()
  return size?.let { Lens(id, it, about[CameraCharacteristics.SENSOR_ORIENTATION] ?: 0) }
}
