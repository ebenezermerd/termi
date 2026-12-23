import AppKit

/// One choice in a menu, as termi describes it.
struct Form: Hashable {
    let key, name, about: String
}

/// A kind of program and the drawings that fit it.
struct Kind: Identifiable {
    let key, name: String
    let forms: [Form]
    var id: String { key }
}

/// A program that runs now or has a place on the board.
struct Program: Hashable {
    let name: String
    let project: String?

    var words: String { project.map { "\(name) in \($0)" } ?? name }
}

struct Tile {
    var program: Program
    var view: String?

    var json: [String: Any] {
        var all: [String: Any] = ["program": program.name]
        all["project"] = program.project
        all["view"] = view
        return all
    }
}

/// The settings file, read and changed through `termi` so that both always agree.
final class Settings: ObservableObject {
    @Published private(set) var values: [String: Any] = [:]
    @Published private(set) var kinds: [Kind] = []
    @Published private(set) var programs: [Program: [Form]] = [:]
    @Published private(set) var file = ""
    @Published private(set) var follows = false
    @Published private(set) var watches = false
    @Published var problem: String?
    @Published private(set) var broken = false

    /// One at a time, because each change reads and writes the whole file.
    private let line = DispatchQueue(label: "termi settings")
    private var waiting = 0
    /// Looking at every program takes a while, so it does not hold up the settings.
    private let slow = DispatchQueue(label: "termi programs")

    static let termi = Bundle.main.url(forAuxiliaryExecutable: "termi")

    init() {
        read()
        look()
        NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            self?.read()
            self?.look()
        }
    }

    func text(_ path: String...) -> String { value(path) as? String ?? "" }
    func on(_ path: String...) -> Bool { value(path) as? Bool ?? false }

    var tiles: [Tile] {
        let all = value(["board", "tiles"]) as? [[String: Any]] ?? []
        return all.compactMap { t in
            guard let name = t["program"] as? String else { return nil }
            let program = Program(name: name, project: t["project"] as? String)
            return Tile(program: program, view: t["view"] as? String)
        }
    }

    func set(_ path: String..., to value: Any) {
        problem = nil
        // Shown at once. What the file really says follows.
        values = Settings.put(value, at: path[...], in: values)
        let words: String
        if let text = value as? String {
            words = text
        } else {
            let data = try? JSONSerialization.data(withJSONObject: value, options: .fragmentsAllowed)
            words = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
        }
        change(["set"] + path + [words])
    }

    /// This one is in the settings of Claude Code, and not in the file of termi.
    func follow(_ on: Bool) {
        problem = nil
        follows = on
        change(["follow", "claude", on ? "on" : "off"])
    }

    /// This one is a small program that the system starts at login.
    func watch(_ on: Bool) {
        problem = nil
        watches = on
        change(["watch", on ? "on" : "off"])
    }

    private func change(_ words: [String]) {
        waiting += 1
        line.async {
            let result = Settings.run(words)
            DispatchQueue.main.async {
                self.waiting -= 1
                if case .failure(let e) = result { self.problem = e.text }
                self.read()
            }
        }
    }

    func read() {
        line.async {
            let result = Settings.run(["settings"])
            DispatchQueue.main.async {
                // Something newer is on its way.
                if self.waiting > 0 { return }
                switch result {
                case .success(let data): self.take(data)
                case .failure(let e):
                    self.broken = true
                    self.problem = e.text
                }
            }
        }
    }

    private func look() {
        slow.async {
            guard case .success(let data) = Settings.run(["settings", "programs"]),
                  let all = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]]
            else { return }
            var found: [Program: [Form]] = [:]
            for p in all {
                guard let name = p["name"] as? String else { continue }
                found[Program(name: name, project: p["project"] as? String)] = Settings.forms(p)
            }
            DispatchQueue.main.async { self.programs = found }
        }
    }

    private func value(_ path: [String]) -> Any? {
        path.reduce(values as Any?) { at, key in (at as? [String: Any])?[key] }
    }

    private func take(_ data: Data) {
        guard let all = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            broken = true
            problem = "termi gave an answer that this window does not understand."
            return
        }
        if broken { problem = nil }
        broken = false
        values = all["values"] as? [String: Any] ?? [:]
        file = all["file"] as? String ?? ""
        follows = all["follows"] as? Bool ?? false
        watches = all["watches"] as? Bool ?? false
        kinds = (all["kinds"] as? [[String: Any]] ?? []).map {
            Kind(key: $0["key"] as? String ?? "", name: $0["name"] as? String ?? "",
                 forms: Settings.forms($0))
        }
    }

    private static func forms(_ all: [String: Any]) -> [Form] {
        (all["forms"] as? [[String: Any]] ?? []).map {
            Form(key: $0["key"] as? String ?? "", name: $0["name"] as? String ?? "",
                 about: $0["about"] as? String ?? "")
        }
    }

    private static func put(
        _ value: Any, at path: ArraySlice<String>, in all: [String: Any]
    ) -> [String: Any] {
        guard let first = path.first else { return all }
        var all = all
        let rest = path.dropFirst()
        all[first] = rest.isEmpty
            ? value : put(value, at: rest, in: all[first] as? [String: Any] ?? [:])
        return all
    }

    struct Failure: Error { let text: String }

    private static func run(_ words: [String]) -> Result<Data, Failure> {
        guard let termi else {
            return .failure(Failure(text: "termi is missing from this app. Build the app again."))
        }
        let p = Process(), out = Pipe(), errors = Pipe()
        p.executableURL = termi
        p.arguments = words
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = out
        p.standardError = errors
        do { try p.run() } catch {
            return .failure(Failure(text: error.localizedDescription))
        }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        let text = errors.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        if p.terminationStatus == 0 { return .success(data) }
        var words = String(data: text, encoding: .utf8) ?? ""
        if words.hasPrefix("termi: ") { words.removeFirst(7) }
        return .failure(Failure(text: words.trimmingCharacters(in: .whitespacesAndNewlines)))
    }
}
