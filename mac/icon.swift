// Draws the icon. Run it with: swift mac/icon.swift icon.iconset, then iconutil -c icns icon.iconset
import AppKit

func picture(_ pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let k = CGFloat(pixels) / 1024
    NSColor(srgbRed: 0.075, green: 0.075, blue: 0.082, alpha: 1).setFill()
    let ground = NSRect(x: 100 * k, y: 100 * k, width: 824 * k, height: 824 * k)
    NSBezierPath(roundedRect: ground, xRadius: 186 * k, yRadius: 186 * k).fill()
    // The spiral of termi: what is done in white, what happens now in violet, the rest in grey.
    let count = pixels < 64 ? 40 : 120
    for n in 0..<count {
        let share = CGFloat(n) / CGFloat(count)
        let r = 310 * sqrt(share + 0.004), a = CGFloat(n) * 2.39996
        let size = (pixels < 64 ? 62 : 34) * k
        let colour: NSColor = share < 0.55
            ? NSColor(srgbRed: 0.957, green: 0.957, blue: 0.945, alpha: 1)
            : share < 0.72
                ? NSColor(srgbRed: 0.663, green: 0.616, blue: 0.973, alpha: 1)
                : NSColor(srgbRed: 0.29, green: 0.29, blue: 0.325, alpha: 1)
        colour.setFill()
        let x = (512 + r * cos(a)) * k, y = (512 + r * sin(a)) * k
        NSBezierPath(ovalIn: NSRect(x: x - size / 2, y: y - size / 2, width: size, height: size)).fill()
    }
    return rep.representation(using: .png, properties: [:])!
}

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try picture(size).write(to: folder.appendingPathComponent("icon_\(size)x\(size).png"))
    try picture(size * 2).write(to: folder.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
