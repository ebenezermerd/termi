import SwiftUI

struct Look: View {
    @ObservedObject var settings: Settings

    private let accents = [
        ("violet", 0xA99DF8), ("ember", 0xFF5B22), ("amber", 0xFFB800),
        ("rose", 0xFF5C93), ("ice", 0x8CCBF7), ("lime", 0xB9E04A),
    ]

    var body: some View {
        Title(text: "Look")
        Text("Accent").fontWeight(.medium).padding(.bottom, 8)
        LazyVGrid(columns: Array(repeating: GridItem(spacing: 10), count: 3), spacing: 10) {
            ForEach(accents, id: \.0) { key, hex in
                Card(name: key.capitalized, on: settings.text("accent") == key) {
                    settings.set("accent", to: key)
                } picture: {
                    RoundedRectangle(cornerRadius: 4).fill(Color(hex: hex)).frame(height: 22)
                }
            }
        }
        Text("Used for what is happening now, what has failed and what needs you.")
            .foregroundStyle(Color.quiet).padding(.vertical, 8)
        Choice(
            name: "Background", about: "Paper suits a light terminal.",
            options: [("black", "Black"), ("paper", "Paper")], value: settings.text("background")
        ) { settings.set("background", to: $0) }
        Choice(
            name: "Dots", about: "Bold is easier to see.",
            options: [("braille", "Fine"), ("bold", "Bold"), ("plain", "Letters")],
            value: settings.text("dots")
        ) { settings.set("dots", to: $0) }
        Switch(
            name: "Live movement", about: "Dots move as work happens. Off, drawings hold still.",
            value: settings.on("movement")
        ) { settings.set("movement", to: $0) }
    }
}

struct Views: View {
    @ObservedObject var settings: Settings
    @Binding var kind: String

    var body: some View {
        Title(text: "Views")
        Text("The drawing termi starts with for each kind of program.")
            .foregroundStyle(Color.quiet).padding(.bottom, 8)
        ForEach(settings.kinds) { k in
            HStack {
                Button { kind = k.key } label: {
                    Text(k.name).fontWeight(.medium)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Shows its drawing")
                .accessibilityAddTraits(kind == k.key ? .isSelected : [])
                Picker(k.name, selection: Binding(
                    get: { settings.text("views", k.key) },
                    set: {
                        kind = k.key
                        settings.set("views", k.key, to: $0)
                    }
                )) {
                    Text("Automatic").tag("")
                    Divider()
                    // Chosen in termi, for programs that report something special.
                    if let v = other(k) { Text(v.capitalized).tag(v) }
                    ForEach(k.forms, id: \.key) { Text($0.name).tag($0.key) }
                }
                .labelsHidden()
                .frame(width: 128)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(kind == k.key ? Color.raised : .clear, in: RoundedRectangle(cornerRadius: 6))
            .padding(.horizontal, -10)
        }
        Text("Automatic picks what fits best, such as layers for a build with steps.")
            .foregroundStyle(Color.quiet).padding(.top, 10)
    }

    private func other(_ k: Kind) -> String? {
        let v = settings.text("views", k.key)
        return v.isEmpty || k.forms.contains { $0.key == v } ? nil : v
    }
}

struct Layout: View {
    @ObservedObject var settings: Settings

    private let layouts = [("one", "One", 1), ("side", "Side by side", 2),
                           ("stacked", "Stacked", 2), ("four", "Four", 4)]

    var body: some View {
        let layout = settings.text("board", "layout")
        let room = layouts.first { $0.0 == layout }?.2 ?? 4
        let tiles = settings.tiles
        Title(text: "Layout")
        Choice(
            name: "Open termi on", about: "What you see when you type termi.",
            options: [("everything", "Everything"), ("board", "My board")],
            value: settings.text("start")
        ) { settings.set("start", to: $0) }
        Text("Board layout").fontWeight(.medium).padding(.top, 10).padding(.bottom, 8)
        HStack(spacing: 10) {
            ForEach(layouts, id: \.0) { key, name, _ in
                Card(name: name, on: layout == key) {
                    settings.set("board", "layout", to: key)
                } picture: {
                    boxes(key).frame(height: 52)
                }
            }
        }
        Text("What goes in each place").fontWeight(.medium).padding(.top, 22).padding(.bottom, 8)
        // The place after the last one is free. There are no holes in between.
        ForEach(0..<min(room, tiles.count + 1), id: \.self) { place($0, tiles) }
        Text("You can also press p on a program in termi.")
            .foregroundStyle(Color.quiet).padding(.top, 2)
    }

    private func boxes(_ key: String) -> some View {
        let across = key == "side" || key == "four" ? 2 : 1
        let down = key == "stacked" || key == "four" ? 2 : 1
        return VStack(spacing: 4) {
            ForEach(0..<down, id: \.self) { _ in
                HStack(spacing: 4) {
                    ForEach(0..<across, id: \.self) { _ in
                        RoundedRectangle(cornerRadius: 2).fill(Color(hex: 0x85858C))
                    }
                }
            }
        }
    }

    private func place(_ n: Int, _ tiles: [Tile]) -> some View {
        let tile = n < tiles.count ? tiles[n] : nil
        let taken = Set(tiles.map(\.program))
        var programs = settings.programs.keys.filter { !taken.contains($0) }
        if let tile { programs.append(tile.program) }
        programs.sort { $0.words.localizedStandardCompare($1.words) == .orderedAscending }
        let forms = tile.flatMap { settings.programs[$0.program] } ?? []
        let save = { (new: Tile?) in
            var all = tiles
            if let new, n < all.count { all[n] = new } else if let new { all.append(new) }
            if new == nil, n < all.count { all.remove(at: n) }
            settings.set("board", "tiles", to: all.map(\.json))
        }
        return HStack(spacing: 8) {
            Text("Place \(n + 1)").foregroundStyle(Color.quiet).frame(width: 50, alignment: .leading)
            Picker("Program in place \(n + 1)", selection: Binding(
                get: { tile?.program }, set: { p in save(p.map { Tile(program: $0) }) }
            )) {
                Text("Empty").tag(Program?.none)
                Divider()
                ForEach(programs, id: \.self) { Text($0.words).tag(Program?.some($0)) }
            }
            .labelsHidden()
            Picker("View in place \(n + 1)", selection: Binding(
                get: { tile?.view ?? "" },
                set: { v in
                    guard var t = tile else { return }
                    t.view = v.isEmpty ? nil : v
                    save(t)
                }
            )) {
                Text("Automatic").tag("")
                if let v = tile?.view, !forms.contains(where: { $0.key == v }) {
                    Text(v.capitalized).tag(v)
                }
                ForEach(forms, id: \.key) { Text($0.name).tag($0.key) }
            }
            .labelsHidden()
            .frame(width: 128)
            .disabled(tile == nil)
        }
        .padding(.bottom, 8)
    }
}

struct Processes: View {
    @ObservedObject var settings: Settings

    var body: some View {
        Title(text: "Processes")
        Switch(
            name: "Docker containers",
            about: "Show containers next to the project they belong to.",
            value: settings.on("show", "docker")
        ) { settings.set("show", "docker", to: $0) }
        Switch(
            name: "Finished and failed",
            about: "Keep finished ones for half an hour, failed ones for two hours, and those that ended while termi was closed for a day.",
            value: settings.on("show", "ended")
        ) { settings.set("show", "ended", to: $0) }
        Switch(
            name: "macOS processes", about: "Show the parts of macOS that use a port.",
            value: settings.on("show", "system")
        ) { settings.set("show", "system", to: $0) }
    }
}

struct Control: View {
    @ObservedObject var settings: Settings

    var body: some View {
        Title(text: "Control")
        Switch(
            name: "Ask before stopping",
            about: "Forcing a program, or stopping a whole family, always asks.",
            value: settings.on("confirm")
        ) { settings.set("confirm", to: $0) }
        Switch(
            name: "Fill the window when something asks me",
            about: "A question is easy to miss, so this is on.",
            value: settings.text("questions") == "colour"
        ) { settings.set("questions", to: $0 ? "colour" : "calm") }
        Switch(
            name: "Tell me when something fails or asks",
            about: "Sends a Mac notification. Works for what you start with termi run.",
            value: settings.on("notify")
        ) { settings.set("notify", to: $0) }
        Switch(
            name: "Mark the end of a job",
            about: "Dots burst, then settle into the time it took.",
            value: settings.on("celebrate")
        ) { settings.set("celebrate", to: $0) }
        Switch(
            name: "Remember what Claude Code installs",
            about: "Shows where its downloads and installs went after they end. Adds two entries to the settings of Claude Code. Its commands stay as they are.",
            value: settings.follows
        ) { settings.follow($0) }
        Switch(
            name: "Keep watching while termi is closed",
            about: "Shows downloads and installs that ended while you were away, and the last minutes of each program. Adds a small background item that starts when you log in.",
            value: settings.watches
        ) { settings.watch($0) }
    }
}
