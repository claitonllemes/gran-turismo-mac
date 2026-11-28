// Cuts a controller photo off its white backdrop for the launcher's Controls screen (#218): the
// backdrop, found by a flood fill from the picture's border, becomes transparent, so the
// controller sits on the white panel without a frame. Soft edge pixels keep their coverage as
// alpha instead of a white fringe.
//
//   swiftc -O tools/controller-cutout/make.swift -o /tmp/make-cutout
//   /tmp/make-cutout xbox.jpg /tmp/xbox.png
//   cwebp -q 90 -alpha_q 100 -m 6 /tmp/xbox.png -o launcher/assets/xbox-one.webp
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count == 3,
      let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, nil),
      let photo = CGImageSourceCreateImageAtIndex(src, 0, nil)
else { fatalError("usage: make-cutout in.jpg out.png") }

let w = photo.width, h = photo.height
let space = CGColorSpaceCreateDeviceRGB()
var px = [UInt8](repeating: 0, count: w * h * 4)
let drawn = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                      space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
drawn.draw(photo, in: CGRect(x: 0, y: 0, width: w, height: h))

func luma(_ i: Int) -> Double {
    0.2126 * Double(px[i * 4]) + 0.7152 * Double(px[i * 4 + 1]) + 0.0722 * Double(px[i * 4 + 2])
}

// Background: pixels brighter than `cut` connected to the border. The white logo and the
// letters inside the body are dark-bounded, so the fill never reaches them.
let cut = 150.0
var outside = [Bool](repeating: false, count: w * h)
var stack: [Int] = []
func seed(_ x: Int, _ y: Int) {
    let i = y * w + x
    if !outside[i] && luma(i) > cut { outside[i] = true; stack.append(i) }
}
for x in 0..<w { seed(x, 0); seed(x, h - 1) }
for y in 0..<h { seed(0, y); seed(w - 1, y) }
while let i = stack.popLast() {
    let x = i % w, y = i / w
    if x > 0 { seed(x - 1, y) }
    if x < w - 1 { seed(x + 1, y) }
    if y > 0 { seed(x, y - 1) }
    if y < h - 1 { seed(x, y + 1) }
}

// An edge pixel is the body colour mixed with the white backdrop: its coverage is how far it
// is from white towards the body's near-black, and its colour is the body's.
let body = 28.0
var rgba = [UInt8](repeating: 255, count: w * h * 4)
for i in 0..<(w * h) {
    if outside[i] {
        let a = min(1.0, max(0.0, (255.0 - luma(i)) / (255.0 - body)))
        let c = UInt8(body)
        rgba[i * 4] = c; rgba[i * 4 + 1] = c; rgba[i * 4 + 2] = c
        rgba[i * 4 + 3] = UInt8((a * 255).rounded())
    } else {
        for k in 0..<3 { rgba[i * 4 + k] = px[i * 4 + k] }
        rgba[i * 4 + 3] = 255
    }
}
let provider = CGDataProvider(data: Data(rgba) as CFData)!
let image = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                    space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                    provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[2]) as CFURL,
                                           UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, image, nil)
guard CGImageDestinationFinalize(dest) else { fatalError("could not write \(args[2])") }
print("\(w)x\(h), \(outside.filter { $0 }.count) backdrop pixels")
