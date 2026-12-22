import SwiftUI

@main
struct TermiSettings: App {
    @NSApplicationDelegateAdaptor(Delegate.self) private var delegate
    @StateObject private var settings = Settings()

    var body: some Scene {
        Window("termi settings", id: "settings") {
            Main(settings: settings).preferredColorScheme(.dark)
        }
        .windowStyle(.hiddenTitleBar)
        .windowResizability(.contentSize)
    }
}

final class Delegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }
}

private enum Page: String, CaseIterable {
    case look = "Look", views = "Views", layout = "Layout"
    case processes = "Processes", control = "Control"
}

private struct Main: View {
    @ObservedObject var settings: Settings
    @AppStorage("page") private var page = Page.look
    @AppStorage("kind") private var kind = "install"

    private var picture: String {
        switch page {
        case .look, .control: "look"
        case .views: "views/\(kind)"
        case .layout: "board"
        case .processes: "processes"
        }
    }

    var body: some View {
        HStack(spacing: 0) {
            side
            Group {
                if settings.broken {
                    mistake
                } else if !settings.values.isEmpty {
                    content
                } else {
                    Color.clear
                }
            }
            .padding(EdgeInsets(top: 52, leading: 28, bottom: 20, trailing: 28))
            .frame(width: 478)
            preview
        }
        .font(.system(size: 13))
        .foregroundStyle(Color.words)
        .frame(maxHeight: .infinity)
        .background(Color.window)
        .ignoresSafeArea()
        // The title bar adds its own height to this.
        .frame(width: 1188, height: 768)
        .background(Color.window.ignoresSafeArea())
    }

    private var side: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Page.allCases, id: \.self) { p in
                Button { page = p } label: {
                    Text(p.rawValue).fontWeight(.medium)
                        .padding(.horizontal, 10)
                        .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
                        .background(
                            page == p ? Color.chosen : .clear, in: RoundedRectangle(cornerRadius: 6))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(page == p ? .isSelected : [])
            }
            Spacer()
            Button(action: open) {
                Text("Open termi").fontWeight(.medium).foregroundStyle(Color(hex: 0x0A0A0B))
                    .frame(maxWidth: .infinity, minHeight: 32)
                    .background(Color.words, in: RoundedRectangle(cornerRadius: 7))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .padding(EdgeInsets(top: 52, leading: 12, bottom: 20, trailing: 12))
        .frame(width: 196)
        .background(Color.side)
    }

    private var content: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                if let problem = settings.problem {
                    Text("This could not be saved. \(problem)")
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.raised, in: RoundedRectangle(cornerRadius: 6))
                        .padding(.bottom, 16)
                }
                switch page {
                case .look: Look(settings: settings)
                case .views: Views(settings: settings, kind: $kind)
                case .layout: Layout(settings: settings)
                case .processes: Processes(settings: settings)
                case .control: Control(settings: settings)
                }
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollBounceBehavior(.basedOnSize)
        .padding(.horizontal, -12)
    }

    /// Changing anything now would throw away what the user wrote by hand.
    private var mistake: some View {
        VStack(alignment: .leading, spacing: 12) {
            Title(text: "The settings cannot be read")
            Text(settings.problem ?? "").font(.system(size: 12, design: .monospaced))
                .textSelection(.enabled)
            Text("Correct the file, then come back to this window.").foregroundStyle(Color.quiet)
            Button("Try again") { settings.read() }
            Spacer()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var preview: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("In your terminal").fontWeight(.medium).foregroundStyle(Color.quiet)
            Preview(page: picture)
                .frame(width: Preview.size.width, height: Preview.size.height)
                .background(.black)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityElement()
                .accessibilityLabel("Example of termi with these settings")
            if !settings.file.isEmpty {
                Text("Changes show in the terminal straight away. They are saved in \(short(settings.file)), which you can also edit by hand.")
                    .foregroundStyle(Color.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(.top, 52)
        .padding(.trailing, 28)
        // Its height must not decide the height of the window.
        .frame(width: 514, alignment: .leading)
        .frame(minHeight: 0, alignment: .top)
    }

    private func short(_ path: String) -> String {
        (path as NSString).abbreviatingWithTildeInPath
    }

    private func open() {
        if let url = Bundle.main.url(forResource: "termi", withExtension: "command") {
            NSWorkspace.shared.open(url)
        }
    }
}
