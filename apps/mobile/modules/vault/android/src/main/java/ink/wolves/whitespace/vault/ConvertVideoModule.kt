package ink.wolves.whitespace.vault

import android.media.MediaCodecInfo.CodecProfileLevel
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.ColorInfo
import androidx.media3.common.Effect
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.effect.FrameDropEffect
import androidx.media3.effect.Presentation
import androidx.media3.inspector.MetadataRetriever
import androidx.media3.transformer.AudioEncoderSettings
import androidx.media3.transformer.Composition
import androidx.media3.transformer.DefaultEncoderFactory
import androidx.media3.transformer.EditedMediaItem
import androidx.media3.transformer.EditedMediaItemSequence
import androidx.media3.transformer.Effects
import androidx.media3.transformer.ExportException
import androidx.media3.transformer.ExportResult
import androidx.media3.transformer.ProgressHolder
import androidx.media3.transformer.Transformer
import androidx.media3.transformer.VideoEncoderSettings
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/**
 * Turns a video that the person picked or filmed into H.264 with 8 bits and
 * AAC, with the phone's own decoders and encoders. The picked file is only
 * read. What comes out still goes through the clean copy.
 */
@OptIn(UnstableApi::class)
class ConvertVideoModule : Module() {
  private class Run(val transformer: Transformer, val promise: Promise)

  /** What runs, by the path that it writes. The main thread alone touches it, as `Transformer` asks. */
  private val runs = mutableMapOf<String, Run>()

  private val context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  override fun definition() = ModuleDefinition {
    Name("WhitespaceConvertVideo")

    // `appContext.mainQueue` ends together with the modules, so it would drop this.
    OnDestroy {
      Handler(Looper.getMainLooper()).post {
        runs.values.forEach { it.transformer.cancel() }
        runs.clear()
      }
    }

    /**
     * The size as it shows, the length, and before Android 9 no `frames`.
     * Fails for what the phone cannot read, and for more than 8 bits without
     * a mark for HDR: graphics that take them for 8 make noise of them.
     */
    AsyncFunction("look") { video: Uri ->
      val tracks = MetadataRetriever.Builder(context, MediaItem.fromUri(video)).build()
        .use { it.retrieveTrackGroups().get() }
      for (track in 0 until tracks.length) {
        val colours = tracks[track].getFormat(0).colorInfo ?: continue
        check(colours.lumaBitdepth <= 8 || ColorInfo.isTransferHdr(colours))
      }
      val file = MediaMetadataRetriever()
      try {
        file.setDataSource(context, video)
        val read = { key: Int -> file.extractMetadata(key)?.toIntOrNull() }
        val width = checkNotNull(read(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH))
        val height = checkNotNull(read(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT))
        val lies = (read(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION) ?: 0) % 180 != 0
        mapOf(
          "width" to if (lies) height else width,
          "height" to if (lies) width else height,
          "durationMillis" to checkNotNull(read(MediaMetadataRetriever.METADATA_KEY_DURATION)),
          "frames" to if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            read(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT)
          } else {
            null
          },
        )
      } finally {
        file.release()
      }
    }

    /**
     * Writes `video` to the path `target`. `rate` is the most pictures per
     * second, or `null` to leave them as they are. Resolves to whether the
     * file is there: not after `stop`, nor where the phone cannot do it, or
     * has written nothing for a while (`Transformer` counts from the last
     * sample).
     */
    AsyncFunction("convert") {
        video: Uri, target: String, width: Int, height: Int, bitrate: Int, rate: Float?, promise: Promise ->
      val effects = listOfNotNull<Effect>(
        rate?.let { FrameDropEffect.createDefaultFrameDropEffect(it) },
        // By at most a pixel off its shape, for the even sizes that encoders take.
        Presentation.createForWidthAndHeight(width, height, Presentation.LAYOUT_STRETCH_TO_FIT),
      )
      val item = EditedMediaItem.Builder(MediaItem.fromUri(video))
        .setEffects(Effects(emptyList(), effects))
        .build()
      val composition = Composition.Builder(EditedMediaItemSequence.Builder(item).build())
        .setHdrMode(Composition.HDR_MODE_TONE_MAP_HDR_TO_SDR_USING_OPEN_GL)
        .build()
      val transformer = Transformer.Builder(context)
        .setVideoMimeType(MimeTypes.VIDEO_H264)
        .setAudioMimeType(MimeTypes.AUDIO_AAC)
        // Settings of our own make it encode both anew, also sound that is some other AAC.
        .setEncoderFactory(
          DefaultEncoderFactory.Builder(context)
            .setRequestedVideoEncoderSettings(
              VideoEncoderSettings.Builder().setBitrate(bitrate).build(),
            )
            .setRequestedAudioEncoderSettings(
              AudioEncoderSettings.Builder().setProfile(CodecProfileLevel.AACObjectLC).build(),
            )
            .build(),
        )
        // It would tell the system what was converted.
        .setUsePlatformDiagnostics(false)
        .addListener(object : Transformer.Listener {
          override fun onCompleted(composition: Composition, result: ExportResult) = end(target, true)

          override fun onError(
            composition: Composition,
            result: ExportResult,
            error: ExportException,
          ) = end(target, false)
        })
        .build()
      runs[target] = Run(transformer, promise)
      try {
        transformer.start(composition, target)
      } catch (error: RuntimeException) {
        end(target, false)
      }
    }.runOnQueue(Queues.MAIN)

    /** The share of the work that is done, from 0 to 1, or `null` while nobody can tell. */
    AsyncFunction("share") { target: String ->
      val holder = ProgressHolder()
      val state = runs[target]?.transformer?.getProgress(holder)
      if (state == Transformer.PROGRESS_STATE_AVAILABLE) holder.progress / 100.0 else null
    }.runOnQueue(Queues.MAIN)

    AsyncFunction("stop") { target: String ->
      runs[target]?.transformer?.cancel()
      end(target, false)
    }.runOnQueue(Queues.MAIN)
  }

  private fun end(target: String, isThere: Boolean) {
    runs.remove(target)?.promise?.resolve(isThere)
  }
}
