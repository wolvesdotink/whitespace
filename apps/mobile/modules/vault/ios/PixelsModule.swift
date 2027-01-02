import ExpoModulesCore
import UIKit

/// Gives the pixels of an image over white: red, green and blue of each, row by
/// row, and the colour profile that they need, which is empty for sRGB.
public class PixelsModule: Module {
  public func definition() -> ModuleDefinition {
    Name("WhitespacePixels")

    AsyncFunction("of") { (image: SharedRef<UIImage>) -> [String: Any] in
      guard let picture = image.ref.cgImage,
        let (context, profile) = Self.canvas(like: picture),
        let drawn = context.data
      else {
        throw Exception(name: "NoPixels", description: "The image gives no pixels")
      }
      let (width, height, bytesPerRow) = (picture.width, picture.height, context.bytesPerRow)
      let frame = CGRect(x: 0, y: 0, width: width, height: height)
      context.setFillColor(UIColor.white.cgColor)
      context.fill(frame)
      context.draw(picture, in: frame)

      var pixels = Data(count: width * height * 3)
      pixels.withUnsafeMutableBytes { (to: UnsafeMutableRawBufferPointer) in
        var at = 0
        for y in 0..<height {
          for x in 0..<width {
            let from = y * bytesPerRow + x * 4
            for channel in 0..<3 {
              to[at] = drawn.load(fromByteOffset: from + channel, as: UInt8.self)
              at += 1
            }
          }
        }
      }
      return ["pixels": pixels, "width": width, "height": height, "profile": profile]
    }
  }

  /// A canvas of 8 bits for each colour, with the profile of its colours: Display
  /// P3 for a wide `picture`, else sRGB. The colours of the picture itself never
  /// go along, since their profile can name a device or a person.
  private static func canvas(like picture: CGImage) -> (CGContext, Data)? {
    // A phone with a wide screen scales every picture in extended sRGB, whose
    // gamut counts as that of sRGB.
    let isWide = picture.colorSpace.map {
      $0.isWideGamutRGB || CGColorSpaceUsesExtendedRange($0)
    } ?? false
    guard let space = CGColorSpace(name: isWide ? CGColorSpace.displayP3 : CGColorSpace.sRGB),
      let context = CGContext(
        data: nil, width: picture.width, height: picture.height, bitsPerComponent: 8,
        bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
    else { return nil }
    if !isWide { return (context, Data()) }
    guard let profile = space.copyICCData() else { return nil }
    return (context, profile as Data)
  }
}
