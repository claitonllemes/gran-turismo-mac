// Makes the frosted copy of a launcher photo that shows behind a dialog: the photo brought
// down to 640 px wide and blurred with a Gaussian of radius 14 (about 70 px at the full 3200),
// written as PNG; `cwebp -q 80` then turns it into the embedded WebP.
//
//     swift scripts/blur-photo.swift assets/home.webp /tmp/home-blur.png
//     cwebp -quiet -q 80 /tmp/home-blur.png -o assets/home-blur.webp
import CoreImage
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count == 3 else {
    FileHandle.standardError.write("usage: blur-photo <in> <out.png>\n".data(using: .utf8)!)
    exit(2)
}
guard let source = CIImage(contentsOf: URL(fileURLWithPath: args[1])) else {
    FileHandle.standardError.write("cannot read \(args[1])\n".data(using: .utf8)!)
    exit(1)
}
let width: CGFloat = 640
let scale = width / source.extent.width
let small = source.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
let extent = small.extent.integral
// Clamped to its edges first, so the blur does not fade the borders into transparency.
let blurred = small.clampedToExtent()
    .applyingGaussianBlur(sigma: 14)
    .cropped(to: extent)
let context = CIContext()
guard let image = context.createCGImage(blurred, from: extent),
      let out = CGImageDestinationCreateWithURL(
          URL(fileURLWithPath: args[2]) as CFURL, UTType.png.identifier as CFString, 1, nil)
else {
    FileHandle.standardError.write("cannot write \(args[2])\n".data(using: .utf8)!)
    exit(1)
}
CGImageDestinationAddImage(out, image, nil)
exit(CGImageDestinationFinalize(out) ? 0 : 1)
