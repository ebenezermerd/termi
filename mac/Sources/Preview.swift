import AppKit
import SwiftUI

/// The picture that `termi preview` draws, in cells of 9 by 20 points.
struct Preview: NSViewRepresentable {
    static let columns = 54, rows = 32
    static let size = CGSize(width: columns * 9, height: rows * 20)
    let page: String

    func makeNSView(context: Context) -> Screen { Screen() }
    func updateNSView(_ view: Screen, context: Context) { view.page = page }
    static func dismantleNSView(_ view: Screen, coordinator: ()) { view.stop() }
}

final class Screen: NSView {
    private struct Run {
        let text: String
        let front, back: NSColor?
        let bold: Bool
    }

    var page = "" {
        didSet { if page != oldValue { restart() } }
    }

    private var lines: [[Run]] = []
    private var process: Process?
    private var rest = Data()
    private var watching: NSObjectProtocol?

    override var isFlipped: Bool { true }
    override var intrinsicContentSize: NSSize { Preview.size }

    override func viewDidMoveToWindow() {
        if let watching { NotificationCenter.default.removeObserver(watching) }
        watching = nil
        guard let window else { return stop() }
        // Nobody sees it while the window is covered, so nothing is drawn then.
        watching = NotificationCenter.default.addObserver(
            forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            let seen = self.window?.occlusionState.contains(.visible) ?? false
            if !seen { self.stop() } else if self.process == nil { self.restart() }
        }
        restart()
    }

    func stop() {
        (process?.standardOutput as? Pipe)?.fileHandleForReading.readabilityHandler = nil
        process?.terminate()
        process = nil
        rest = Data()
    }

    private func restart() {
        stop()
        guard window != nil, !page.isEmpty, let termi = Settings.termi else { return }
        let p = Process(), out = Pipe()
        p.executableURL = termi
        p.arguments = ["preview", page, "\(Preview.columns)", "\(Preview.rows)"]
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        out.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            if data.isEmpty { handle.readabilityHandler = nil }
            DispatchQueue.main.async {
                guard let self, self.process === p else { return }
                self.take(data)
            }
        }
        process = p
        do { try p.run() } catch { process = nil }
    }

    private func take(_ data: Data) {
        rest.append(data)
        guard let end = rest.lastIndex(of: 10) else { return }
        let whole = rest[..<end].split(separator: 10)
        rest = Data(rest[(end + 1)...])
        guard let last = whole.last,
              let all = try? JSONSerialization.jsonObject(with: Data(last)) as? [[[Any]]]
        else { return }
        lines = all.map { $0.compactMap(Screen.run) }
        needsDisplay = true
    }

    private static func run(_ r: [Any]) -> Run? {
        guard r.count == 4, let text = r[0] as? String else { return nil }
        return Run(text: text, front: colour(r[1]), back: colour(r[2]), bold: r[3] as? Bool ?? false)
    }

    private static func colour(_ v: Any) -> NSColor? {
        guard let n = v as? Int else { return nil }
        let part = { (shift: Int) in CGFloat(n >> shift & 0xFF) / 255 }
        return NSColor(srgbRed: part(16), green: part(8), blue: part(0), alpha: 1)
    }

    override func draw(_ dirty: NSRect) {
        for (y, line) in lines.enumerated() {
            var x = 0
            for run in line {
                let n = run.text.unicodeScalars.count
                let area = NSRect(x: x * 9, y: y * 20, width: n * 9, height: 20)
                if let back = run.back {
                    back.setFill()
                    area.fill()
                }
                draw(run, x, y)
                x += n
            }
        }
    }

    /// Dots are drawn as dots, because fonts disagree about their size and place.
    private func draw(_ run: Run, _ column: Int, _ row: Int) {
        let front = run.front ?? .white
        front.setFill()
        let size: CGFloat = run.bold ? 3.6 : 2.7
        let places = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)]
        let dots = NSBezierPath()
        var word = "", start = column
        func write() {
            guard !word.isEmpty else { return }
            let font = run.bold ? Screen.bold : Screen.plain
            let kern = 9 - font.maximumAdvancement.width
            (word as NSString).draw(
                at: NSPoint(x: start * 9, y: row * 20 + 1),
                withAttributes: [.font: font, .foregroundColor: front, .kern: kern])
            word = ""
        }
        for (n, c) in run.text.unicodeScalars.enumerated() {
            guard (0x2800...0x28FF).contains(c.value) || c == " " else {
                if word.isEmpty { start = column + n }
                word.unicodeScalars.append(c)
                continue
            }
            write()
            guard c != " " else { continue }
            for (bit, place) in places.enumerated() where c.value & (1 << bit) != 0 {
                let x = CGFloat(column + n) * 9 + 2.25 + CGFloat(place.0) * 4.5
                let y = CGFloat(row) * 20 + 2.5 + CGFloat(place.1) * 5
                dots.appendOval(in: NSRect(x: x - size / 2, y: y - size / 2, width: size, height: size))
            }
        }
        write()
        dots.fill()
    }

    private static let plain = NSFont.monospacedSystemFont(ofSize: 14.5, weight: .regular)
    private static let bold = NSFont.monospacedSystemFont(ofSize: 14.5, weight: .semibold)
}
