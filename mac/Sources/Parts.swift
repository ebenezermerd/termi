import SwiftUI

extension Color {
    init(hex: Int) {
        let part = { (shift: Int) in Double(hex >> shift & 0xFF) / 255 }
        self.init(.sRGB, red: part(16), green: part(8), blue: part(0))
    }

    static let window = Color(hex: 0x1E1E21)
    static let side = Color(hex: 0x161618)
    static let raised = Color(hex: 0x2B2B2F)
    static let chosen = Color(hex: 0x3A3A40)
    static let words = Color(hex: 0xEFEFEC)
    static let quiet = Color(hex: 0xA8A8AE)
}

struct Row<Control: View>: View {
    let name, about: String
    @ViewBuilder let control: Control

    var body: some View {
        HStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 2) {
                Text(name).fontWeight(.medium)
                Text(about).foregroundStyle(Color.quiet).fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityHidden(true)
            Spacer(minLength: 0)
            control
        }
        .padding(.vertical, 12)
    }
}

struct Switch: View {
    let name, about: String
    let value: Bool
    let change: (Bool) -> Void

    var body: some View {
        Row(name: name, about: about) {
            Toggle(name, isOn: Binding(get: { value }, set: change))
                .labelsHidden()
                .toggleStyle(.switch)
                .tint(Color(hex: 0x2E9E55))
                .accessibilityHint(about)
        }
    }
}

/// A choice between a few words.
struct Choice: View {
    let name, about: String
    let options: [(key: String, name: String)]
    let value: String
    let change: (String) -> Void

    var body: some View {
        Row(name: name, about: about) {
            Picker(name, selection: Binding(get: { value }, set: change)) {
                ForEach(options, id: \.key) { Text($0.name).tag($0.key) }
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            .fixedSize()
        }
    }
}

/// A picture with a name under it, for choices that are seen and not read.
struct Card<Picture: View>: View {
    let name: String
    let on: Bool
    let pick: () -> Void
    @ViewBuilder let picture: Picture

    var body: some View {
        Button(action: pick) {
            VStack(alignment: .leading, spacing: 8) {
                picture.accessibilityHidden(true)
                Text(name)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.raised, in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(on ? Color.words : .chosen, lineWidth: on ? 2 : 1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

struct Title: View {
    let text: String
    var body: some View {
        Text(text).font(.system(size: 20, weight: .semibold)).padding(.bottom, 12)
            .accessibilityAddTraits(.isHeader)
    }
}
