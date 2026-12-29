import AVFoundation
import ExpoModulesCore

/// Turns a video that the person picked or filmed into H.264 with 8 bits and
/// AAC, with the exporter of the system. The picked file is only read. What
/// comes out still goes through the clean copy. The module of the same name in
/// Kotlin does this on Android.
///
/// The numbers of a stranger's file stay `Double`: `Int` ends the app on one
/// that it cannot hold.
public class ConvertVideoModule: Module {
  /// What runs, by the path that it writes. The main thread alone touches it.
  private var runs: [String: AVAssetExportSession] = [:]

  public func definition() -> ModuleDefinition {
    Name("WhitespaceConvertVideo")

    OnDestroy {
      DispatchQueue.main.async {
        for session in self.runs.values { session.cancelExport() }
        self.runs = [:]
      }
    }

    // The size as it shows, the length, and about how many pictures. Fails for
    // what the phone cannot read.
    AsyncFunction("look") { (video: URL) async throws -> [String: Any] in
      let asset = AVURLAsset(url: video)
      let seconds = try await asset.load(.duration).seconds
      guard seconds.isFinite, let track = try await asset.loadTracks(withMediaType: .video).first
      else { throw Exception(name: "NoVideo", description: "no video that the phone can read") }
      let (size, turn, rate) = try await track.load(
        .naturalSize, .preferredTransform, .nominalFrameRate)
      let shown = size.applying(turn)
      return [
        "width": Double(abs(shown.width).rounded()),
        "height": Double(abs(shown.height).rounded()),
        "durationMillis": (seconds * 1000).rounded(.down),
        "frames": Double(rate) * seconds,
      ]
    }

    // Writes `video` to the path `target`. The preset fits it into 1920 by
    // 1080 either way round by itself. `rate` is the most pictures per second,
    // or `nil` to leave them as they are. Resolves to whether the file is
    // there: not after `stop`, nor where the phone cannot do it.
    AsyncFunction("convert") {
      (
        video: URL, target: String, _: Double, _: Double, bitrate: Double, rate: Double?,
        promise: Promise
      ) in
      let asset = AVURLAsset(url: video)
      guard
        let session = AVAssetExportSession(asset: asset, presetName: AVAssetExportPreset1920x1080)
      else {
        promise.resolve(false)
        return
      }
      session.outputURL = URL(fileURLWithPath: target)
      session.outputFileType = .mp4
      session.metadataItemFilter = .forSharing()
      self.runs.updateValue(session, forKey: target)?.cancelExport()
      Task { @MainActor in
        try? await self.export(session, of: asset, to: target, bitrate: bitrate, rate: rate)
        if self.runs[target] === session { self.runs[target] = nil }
        promise.resolve(session.status == .completed)
      }
    }.runOnQueue(.main)

    // The share of the work that is done, from 0 to 1.
    AsyncFunction("share") { (target: String) -> Double? in
      self.runs[target].map { Double($0.progress) }
    }.runOnQueue(.main)

    AsyncFunction("stop") { (target: String) in
      self.runs.removeValue(forKey: target)?.cancelExport()
    }.runOnQueue(.main)
  }

  @MainActor private func export(
    _ session: AVAssetExportSession, of asset: AVAsset, to target: String, bitrate: Double,
    rate: Double?
  ) async throws {
    // The exporter keeps to it with less detail and cuts nothing off.
    let length = try await asset.load(.duration).seconds * bitrate / 8
    guard let most = Int64(exactly: length.rounded()) else { return }
    session.fileLengthLimit = most
    if let rate {
      let pictures = try await AVMutableVideoComposition.videoComposition(withPropertiesOf: asset)
      pictures.frameDuration = CMTime(seconds: 1 / rate, preferredTimescale: 600)
      // Else the times of the source's own pictures win.
      pictures.sourceTrackIDForFrameTiming = kCMPersistentTrackID_Invalid
      session.videoComposition = pictures
    }
    if let sound = try await asset.loadTracks(withMediaType: .audio).first {
      // A volume that nobody hears to be lower: without it, HE-AAC would stay as it is.
      let volume = AVMutableAudioMixInputParameters(track: sound)
      volume.setVolume(0.999, at: .zero)
      let mix = AVMutableAudioMix()
      mix.inputParameters = [volume]
      session.audioMix = mix
    }
    // Not after a `stop` that came meanwhile.
    if runs[target] === session { await session.export() }
  }
}
