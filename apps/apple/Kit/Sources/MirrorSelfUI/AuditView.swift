import MirrorSelfKit
import SwiftUI

struct AuditView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow

    private struct Entry: Identifiable {
        let id: Int
        let json: JSON
        func text(_ key: String) -> String { json[key].string ?? "" }
        var ok: Bool { text("outcome") == "ok" }
    }

    private static let about = "Every read by an agent or API client, newest first. This app’s own reads appear as “rest”."

    var body: some View {
        AsyncContent(load: { try await hub.get("audit", query: ["limit": "200"]) }) { (d: JSON) in
            let entries = d["items"].array.enumerated().map { Entry(id: $0.offset, json: $0.element) }
            if narrow { list(entries) } else { table(entries) }
        }
    }

    private func outcome(_ e: Entry) -> some View {
        Pill(text: e.text("outcome"), tint: e.ok ? Palette.good : Palette.bad)
    }

    private func list(_ entries: [Entry]) -> some View {
        List {
            Section {
                ForEach(entries) { e in
                    VStack(alignment: .leading, spacing: 3) {
                        Text(e.text("action")).font(.system(.body, design: .monospaced))
                        Flow {
                            outcome(e)
                            Text(Fmt.stamp(e.json["ts"].string)).font(.footnote).foregroundStyle(.secondary)
                        }
                        Text([e.text("actor"), e.text("client_id"), e.text("scope"), e.json["rows"].int.map { Fmt.count($0, "row") } ?? ""]
                            .filter { !$0.isEmpty }.joined(separator: " · "))
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                    .accessibilityElement(children: .combine)
                }
            } header: {
                Text(Self.about).textCase(nil).font(.subheadline)
            }
        }
    }

    private func table(_ entries: [Entry]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(Self.about)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 20).padding(.vertical, 10)
            Table(entries) {
                TableColumn("When") { Text(Fmt.stamp($0.json["ts"].string)).monospacedDigit() }.width(min: 140, ideal: 160)
                TableColumn("Actor") { Text($0.text("actor")) }.width(min: 50, ideal: 60)
                TableColumn("Client") { Text($0.text("client_id")).foregroundStyle(.secondary) }
                TableColumn("Action") { Text($0.text("action")).font(.system(.body, design: .monospaced)) }
                TableColumn("Scope") { Text($0.text("scope")).foregroundStyle(.secondary) }
                TableColumn("Rows") { Text($0.text("rows")).monospacedDigit() }.width(min: 40, ideal: 50)
                TableColumn("Outcome") { outcome($0) }.width(min: 60, ideal: 70)
            }
        }
    }
}
