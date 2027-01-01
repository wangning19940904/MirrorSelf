import SwiftUI

struct ReviewView: View {
    @Environment(Hub.self) private var hub

    static let reasons = [
        "low_confidence": "Low reading confidence",
        "unit_mismatch": "Unit doesn’t fit this analyte",
        "implausible_value": "Value outside the plausible range",
        "flag_range_disagree": "Printed flag disagrees with printed range",
        "unmapped_analyte": "No LOINC code for this name",
    ]

    var body: some View {
        AsyncContent(load: { try await hub.get("review") }) { (r: JSON) in
            Page("Values read from reports that need a look before they reach Labs or any agent.") {
                Panel {
                    if r["items"].array.isEmpty {
                        Text("Nothing is waiting for review.").foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, minHeight: 80)
                    }
                    ForEach(Array(r["items"].array.enumerated()), id: \.element) { i, item in
                        ReviewRow(item: item)
                        if i < r["items"].array.count - 1 { Divider() }
                    }
                }
                Notes(notes: ["Your decision is stored in the vault as an operation, so it survives an index rebuild."])
            }
        }
    }
}

struct ReviewRow: View {
    @Environment(Hub.self) private var hub
    let item: JSON
    @State private var editing = false
    @State private var value = ""
    @State private var unit = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(item["analyte_name_as_printed"].string ?? "").fontWeight(.semibold)
                        if let display = item["display"].string, display != item["analyte_name_as_printed"].string {
                            Text("→ \(display)\(item["code"].string.map { " (\($0))" } ?? "")").foregroundStyle(.secondary)
                        }
                    }
                    HStack(spacing: 4) {
                        Text(item["value"].double.map { "\(Fmt.number($0)) \(Fmt.unit(item["unit"].string))" } ?? item["value_text"].string ?? "–")
                            .font(.title3.weight(.semibold)).monospacedDigit()
                        if let flag = item["flag_as_printed"].string {
                            Text(flag).font(.title3.weight(.bold)).foregroundStyle(.orange).help("Flag as printed")
                        }
                    }
                    Text("ref \(item["ref_text_as_printed"].string ?? "–") · confidence \(Fmt.number(item["confidence"].double, digits: 2)) · \(item["provider"].string ?? ""), \(Fmt.date(item["report_date"].string)) · page \(item["source"]["page"].string ?? "–")")
                        .font(.callout).foregroundStyle(.secondary)
                    HStack(spacing: 6) {
                        ForEach(item["reasons"].strings, id: \.self) { Pill(text: ReviewView.reasons[$0] ?? Fmt.label($0), tint: .orange) }
                    }
                    if let error { Text(error).foregroundStyle(.red).font(.callout) }
                }
                Spacer()
                HStack {
                    Button("Confirm") { decide(["action": "confirm"]) }.buttonStyle(.borderedProminent)
                    Button("Edit") {
                        value = item["value"].double.map { Fmt.number($0, digits: 6) } ?? ""
                        unit = item["unit"].string ?? ""
                        editing.toggle()
                    }
                    Button("Reject", role: .destructive) { decide(["action": "reject"]) }
                    if let raw = item["source"]["raw_id"].string {
                        Button("Original…") { Task { await hub.saveOriginal(rawId: raw, suggestedName: "report") } }
                            .buttonStyle(.link)
                    }
                }
                .disabled(busy)
            }
            if editing {
                HStack {
                    Text("Correct to:").foregroundStyle(.secondary)
                    TextField("Value", text: $value).frame(width: 120)
                    TextField("Unit", text: $unit).frame(width: 120)
                    Button("Save") {
                        var body: [String: Any] = ["action": "edit"]
                        if let v = Double(value.replacingOccurrences(of: ",", with: "")) { body["value"] = v }
                        if !unit.trimmingCharacters(in: .whitespaces).isEmpty { body["unit"] = unit.trimmingCharacters(in: .whitespaces) }
                        decide(body)
                    }
                    .buttonStyle(.borderedProminent)
                    Button("Cancel") { editing = false }
                }
                .textFieldStyle(.roundedBorder)
                .disabled(busy)
            }
        }
        .padding(.vertical, 6)
    }

    private func decide(_ body: [String: Any]) {
        guard let id = item["id"].string else { return }
        busy = true
        Task {
            do {
                _ = try await hub.post("review/\(id)", body: body)
                hub.reload()
            } catch {
                self.error = error.localizedDescription
            }
            busy = false
        }
    }
}
