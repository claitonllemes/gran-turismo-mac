// render <width px> <in.svg> <out.png>...: turns SVG files into PNG ones.
import AppKit
let a = CommandLine.arguments, w = Int(a[1])!
for i in stride(from: 2, to: a.count, by: 2) {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: w, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSImage(contentsOfFile: a[i])!.draw(in: NSRect(x: 0, y: 0, width: w, height: w))
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: a[i + 1]))
}
