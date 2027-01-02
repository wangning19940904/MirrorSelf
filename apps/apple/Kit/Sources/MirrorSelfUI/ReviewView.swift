import MirrorSelfKit
import SwiftUI

struct ReviewView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: { try await hub.get("review") }) { (r: JSON) in
            let items = r["items"].array
            Page("Values read from reports that need a look before they reach Labs or any agent.") {
                Panel {
                    if items.isEmpty {
                        Text("Nothing is waiting for review.").foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, minHeight: 80)
                    }
                    ForEach(items, id: \.["id"]) { item in
                        ReviewRow(item: item)
                        if item != items.last { Divider() }
                    }
                }
                Notes(notes: ["Your decision is stored in the vault as an operation, so it survives an index rebuild."])
            }
        }
    }
}

struct ReviewRow: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow
    let item: JSON
    @State private var editing = false
    @State private var rejecting = false
    @State private var value = ""
    @State private var unit = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        let layout = narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10)) : AnyLayout(HStackLayout(alignment: .top, spacing: 16))
        VStack(alignment: .leading, spacing: 8) {
            layout {
                facts
                if !narrow { Spacer(minLength: 0) }
                actions.disabled(busy)
            }
            if editing { editor.disabled(busy) }
            if let error { Text(error).foregroundStyle(Palette.bad).font(.callout) }
        }
        .padding(.vertical, 6)
    }

    private var name: String { item["analyte_name_as_printed"].string ?? "" }

    private var facts: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(name).fontWeight(.semibold)
            if let display = item["display"].string, display != item["analyte_name_as_printed"].string {
                Text("→ \(display)\(item["code"].string.map { " (\($0))" } ?? "")" as String).foregroundStyle(.secondary)
            }
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(Fmt.lab(item)).font(.title3.weight(.semibold)).monospacedDigit()
                Flag(text: item["flag_as_printed"].string).font(.title3)
            }
            Text(source).font(.callout).foregroundStyle(.secondary)
            Flow {
                ForEach(item["reasons"].strings, id: \.self) { Pill(text: Labs.reason($0), tint: Palette.warn) }
            }
        }
    }

    private var source: String {
        var parts = ["ref \(item["ref_text_as_printed"].string ?? "–")"]
        if let panel = item["panel_as_printed"].string { parts.append("panel \(panel)") }
        parts.append("confidence \(Fmt.number(item["confidence"].double, digits: 2))")
        parts.append([item["provider"].string ?? "", Fmt.date(item["report_date"].string)].filter { !$0.isEmpty }.joined(separator: ", "))
        parts.append("page \(item["source"]["page"].string ?? "–")")
        return parts.joined(separator: " · ")
    }

    private var actions: some View {
        Flow(spacing: 8) {
            Button("Confirm") { decide(["action": "confirm"]) }.buttonStyle(.borderedProminent)
            Button("Edit") {
                // Every digit, so that saving without a change changes nothing.
                if case .number(let v) = item["value"] { value = Fmt.exact(v) } else { value = "" }
                unit = item["unit"].string ?? ""
                error = nil
                editing.toggle()
            }
            .buttonStyle(.bordered)
            Button("Reject", role: .destructive) { rejecting = true }.buttonStyle(.bordered).tint(Palette.bad)
                // Names the value: where this opens differs by platform.
                .confirmationDialog(Text("Reject \(name)?" as String), isPresented: $rejecting, titleVisibility: .visible) {
                    Button("Reject", role: .destructive) { decide(["action": "reject"]) }
                } message: {
                    Text("It stays out of Labs.")
                }
            if let raw = item["source"]["raw_id"].string {
                LinkButton("Original…") { hub.showOriginal(raw, name: "report") }.padding(.leading, 4)
            }
        }
    }

    private var editor: some View {
        Flow(spacing: 8) {
            Text("Correct to:").foregroundStyle(.secondary)
            TextField("Value", text: $value).frame(width: 120)
                #if os(iOS)
                .keyboardType(.numbersAndPunctuation)
                #endif
            TextField("Unit", text: $unit).frame(width: 120)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
            Button("Save") {
                guard let body = Labs.edit(value: value, unit: unit) else {
                    error = "“\(value)” is not a number. Write it like 5.1."
                    return
                }
                decide(body)
            }
            .buttonStyle(.borderedProminent)
            Button("Cancel") { editing = false; error = nil }.buttonStyle(.bordered)
        }
        .textFieldStyle(.roundedBorder)
    }

    private func decide(_ body: [String: any Sendable]) {
        guard let id = item["id"].string else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                _ = try await hub.call { try await $0.post("review", id, body: body) }
                editing = false
                error = nil
                hub.reload()
            } catch is CancellationError {
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}
