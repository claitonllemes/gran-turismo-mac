// Builds launcher/assets/resolution-split.webp, the picture in Video's main panel (#214): a crop
// of the launcher's own rear-wheel photo (launcher/assets/extra/rear-wheel.webp),
// pixelated on the left of a slanted white divider and sharp on the right.
//
//   sips -s format png launcher/assets/extra/rear-wheel.webp --out /tmp/wheel.png
//   swiftc -O tools/resolution-split/make.swift -o /tmp/make-split
//   /tmp/make-split /tmp/wheel.png /tmp/split.png
//   cwebp -q 90 /tmp/split.png -o launcher/assets/resolution-split.webp
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count == 3,
      let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, nil),
      let photo = CGImageSourceCreateImageAtIndex(src, 0, nil)
else { fatalError("usage: make-split in.png out.png") }

// 3:4 portrait, the 120 x 160 points of Video's panel at 4x.
let w = 480, h = 640
let crop = photo.cropping(to: CGRect(x: 560, y: 0, width: 563, height: 751))!
let space = CGColorSpaceCreateDeviceRGB()
func context(_ w: Int, _ h: Int) -> CGContext {
    CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: space,
              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
}

// Sharp: the crop at full size.
let out = context(w, h)
out.interpolationQuality = .high
out.draw(crop, in: CGRect(x: 0, y: 0, width: w, height: h))

// Blocks: the crop down to 30 x 40, back up to 480 x 640 with no smoothing, so each block is
// 16 px (8 points of the panel's 120).
let small = context(30, 40)
small.interpolationQuality = .high
small.draw(crop, in: CGRect(x: 0, y: 0, width: 30, height: 40))
let blocks = small.makeImage()!

// The divider runs from (top x) to (bottom x), the same slant for the picture and the line.
// Core Graphics' y is up, so the top of the picture is y = h.
let topX = 314.0, bottomX = 198.0
out.saveGState()
let left = CGMutablePath()
left.move(to: CGPoint(x: 0, y: 0))
left.addLine(to: CGPoint(x: bottomX, y: 0))
left.addLine(to: CGPoint(x: topX, y: Double(h)))
left.addLine(to: CGPoint(x: 0, y: Double(h)))
left.closeSubpath()
out.addPath(left)
out.clip()
out.interpolationQuality = .none
out.draw(blocks, in: CGRect(x: 0, y: 0, width: w, height: h))
out.restoreGState()

// The white line between them.
out.setStrokeColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
out.setLineWidth(8)
out.setLineCap(.butt)
out.move(to: CGPoint(x: bottomX, y: 0))
out.addLine(to: CGPoint(x: topX, y: Double(h)))
out.strokePath()

let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[2]) as CFURL,
                                           UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, out.makeImage()!, nil)
CGImageDestinationFinalize(dest)
