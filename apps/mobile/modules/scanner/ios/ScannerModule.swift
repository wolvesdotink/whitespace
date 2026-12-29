import AVFoundation
import ExpoModulesCore

/// What the camera sees, for the QR code of an approval. The app reads the code
/// itself: `frame` gives it one picture at a time. The README says the rest.
public class ScannerModule: Module {
  public func definition() -> ModuleDefinition {
    Name("WhitespaceScanner")

    View(ScannerView.self) {
      Events("onEnd")

      AsyncFunction("frame") { (view: ScannerView, promise: Promise) in view.frame(promise) }
    }
  }
}

/// The camera runs while the view is in a window. iOS pauses it by itself while
/// the app is in the background.
class ScannerView: ExpoView, AVCaptureVideoDataOutputSampleBufferDelegate {
  /// There is no camera, or it stopped by itself.
  let onEnd = EventDispatcher()

  private let session = AVCaptureSession()
  private let preview = AVCaptureVideoPreviewLayer()
  /// Starts and stops the camera and takes its pictures, off the main thread.
  private let queue = DispatchQueue(label: "ink.wolves.whitespace.scanner")
  /// Who waits for the next picture. Only `queue` touches it.
  private var asked: Promise?
  private var failed: NSObjectProtocol?

  required init(appContext: AppContext? = nil) {
    super.init(appContext: appContext)
    clipsToBounds = true
    preview.session = session
    preview.videoGravity = .resizeAspectFill
    layer.addSublayer(preview)
    failed = NotificationCenter.default.addObserver(
      forName: AVCaptureSession.runtimeErrorNotification, object: session, queue: .main
    ) { [weak self] _ in self?.onEnd() }
  }

  deinit {
    if let failed { NotificationCenter.default.removeObserver(failed) }
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    let shows = window != nil
    queue.async { shows ? self.start() : self.stop() }
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    preview.frame = bounds
    // An iPad can turn. Both count the four ways alike.
    if let facing = window?.windowScene?.interfaceOrientation,
      let turned = AVCaptureVideoOrientation(rawValue: facing.rawValue),
      let connection = preview.connection, connection.isVideoOrientationSupported
    {
      connection.videoOrientation = turned
    }
  }

  func frame(_ promise: Promise) {
    queue.async {
      self.asked?.resolve(nil)
      self.asked = promise
    }
  }

  private func start() {
    if session.inputs.isEmpty {
      guard connect() else {
        DispatchQueue.main.async { self.onEnd() }
        return
      }
      // The preview has a connection to turn only now, after the first layout.
      DispatchQueue.main.async { self.setNeedsLayout() }
    }
    session.startRunning()
  }

  private func stop() {
    session.stopRunning()
    asked?.resolve(nil)
    asked = nil
  }

  private func connect() -> Bool {
    let output = AVCaptureVideoDataOutput()
    guard let camera = AVCaptureDevice.default(for: .video),
      let input = try? AVCaptureDeviceInput(device: camera),
      session.canAddInput(input), session.canAddOutput(output)
    else { return false }
    session.beginConfiguration()
    session.addInput(input)
    session.addOutput(output)
    if session.canSetSessionPreset(.hd1280x720) { session.sessionPreset = .hd1280x720 }
    // Its first plane is the brightness.
    output.videoSettings = [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
    ]
    output.setSampleBufferDelegate(self, queue: queue)
    session.commitConfiguration()
    return true
  }

  func captureOutput(
    _: AVCaptureOutput, didOutput sample: CMSampleBuffer, from _: AVCaptureConnection
  ) {
    guard let promise = asked, let image = CMSampleBufferGetImageBuffer(sample) else { return }
    asked = nil
    CVPixelBufferLockBaseAddress(image, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
    guard let start = CVPixelBufferGetBaseAddressOfPlane(image, 0) else {
      return promise.resolve(nil)
    }
    let width = CVPixelBufferGetWidthOfPlane(image, 0)
    let height = CVPixelBufferGetHeightOfPlane(image, 0)
    let stride = CVPixelBufferGetBytesPerRowOfPlane(image, 0)
    var luma = Data(capacity: width * height)
    for y in 0..<height {
      let row = start.advanced(by: y * stride).assumingMemoryBound(to: UInt8.self)
      luma.append(row, count: width)
    }
    promise.resolve(["luma": luma, "width": width, "height": height])
  }
}
