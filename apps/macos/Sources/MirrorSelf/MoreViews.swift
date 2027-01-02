import SwiftUI

struct FilesView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: { try await hub.get("items", ["include_text": "true", "limit": "100"]) }) { (d: JSON) in
            Page("Documents, notes and photos, with what was read from each file.") {
                Panel {
                    if d["items"].array.isEmpty { Text("No files yet.").foregroundStyle(.secondary) }
                    ForEach(Array(d["items"].array.enumerated()), id: \.element) { i, it in
                        file(it)
                        if i < d["items"].array.count - 1 { Divider() }
                    }
                }
                Notes(notes: d["notes"].strings)
            }
        }
    }

    @ViewBuilder private func file(_ it: JSON) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(it["title"].string ?? it["file_name"].string ?? "").font(.headline)
                    HStack(spacing: 6) {
                        Pill(text: [it["type"].string, it["subtype"].string].compactMap { $0 }.joined(separator: " / "))
                        Pill(text: "\(it["status"].string ?? "") · \(it["method"].string ?? "")",
                             tint: it["status"].string == "needs_review" ? .orange : .secondary)
                    }
                    Text(meta(it)).font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                if let raw = it["citations"][0]["raw_id"].string {
                    Button("Original…") { Task { await hub.saveOriginal(rawId: raw, suggestedName: it["file_name"].string) } }
                }
            }
            if let text = it["text"].string, !text.isEmpty {
                Text("Text from the file").font(.caption).foregroundStyle(.tertiary)
                ScrollView {
                    Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 200)
                .padding(10)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            }
        }
        .padding(.vertical, 6)
    }

    private func meta(_ it: JSON) -> String {
        var parts: [String] = []
        if let f = it["file_name"].string { parts.append(f) }
        if let d = it["local_date"].string {
            parts.append("taken \(Fmt.date(d)) \(Fmt.time(it["event_start"].string))")
        } else {
            parts.append("received \(Fmt.stamp(it["received_at"].string))")
        }
        if let lat = it["lat"].double, let lon = it["lon"].double {
            parts.append("at \(Fmt.number(lat, digits: 4)), \(Fmt.number(lon, digits: 4))\(it["place"].string.map { " (\($0))" } ?? "")")
        }
        return parts.joined(separator: " · ")
    }
}

struct SearchView: View {
    @Environment(Hub.self) private var hub
    @State private var text = ""
    @State private var query = ""

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("Search events, merchants, people, files, metrics…", text: $text)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { query = text.trimmingCharacters(in: .whitespaces) }
                Button("Search") { query = text.trimmingCharacters(in: .whitespaces) }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 10)
            Divider()
            if query.isEmpty {
                ContentUnavailableView("Search across every source", systemImage: "magnifyingglass",
                                       description: Text("Chinese, Japanese and Korean match by substring."))
            } else {
                AsyncContent(key: query, load: { try await hub.get("search", ["q": query, "limit": "50"]) }) { (d: JSON) in
                    if d["results"].array.isEmpty {
                        ContentUnavailableView.search(text: query)
                    } else {
                        List(d["results"].array, id: \.self) { r in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 6) {
                                    Pill(text: r["kind"].string ?? "")
                                    if r["kind"].string == "metric" {
                                        Button(r["title"].string ?? "") { hub.showMetric(r["id"].string ?? "") }.buttonStyle(.link)
                                    } else {
                                        Text(r["title"].string ?? "").fontWeight(.semibold)
                                    }
                                    if let d = r["local_date"].string { Text(Fmt.date(d)).foregroundStyle(.tertiary) }
                                }
                                snippet(r["snippet"].string ?? "").foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 3)
                        }
                        .listStyle(.inset)
                    }
                }
            }
        }
    }

    /// Matches arrive in [brackets]; they are shown highlighted, as text.
    private func snippet(_ s: String) -> Text {
        var out = Text("")
        var rest = Substring(s)
        while let open = rest.firstIndex(of: "["), let close = rest[open...].firstIndex(of: "]") {
            out = out + Text(String(rest[..<open]))
            out = out + Text(String(rest[rest.index(after: open)..<close])).bold().foregroundColor(.orange)
            rest = rest[rest.index(after: close)...]
        }
        return out + Text(String(rest))
    }
}

struct AuditRow: Identifiable {
    let id: Int
    let json: JSON
}

struct AuditView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: { try await hub.get("audit", ["limit": "200"]) }) { (d: JSON) in
            VStack(alignment: .leading, spacing: 0) {
                Text("Every read by an agent or API client, newest first. This app’s own reads appear as “rest”.")
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 20).padding(.vertical, 10)
                Table(d["items"].array.enumerated().map { AuditRow(id: $0.offset, json: $0.element) }) {
                    TableColumn("When") { Text(Fmt.stamp($0.json["ts"].string)).monospacedDigit() }.width(min: 140, ideal: 160)
                    TableColumn("Actor") { Text($0.json["actor"].string ?? "") }.width(min: 50, ideal: 60)
                    TableColumn("Client") { Text($0.json["client_id"].string ?? "").foregroundStyle(.secondary) }
                    TableColumn("Action") { Text($0.json["action"].string ?? "").font(.system(.body, design: .monospaced)) }
                    TableColumn("Scope") { Text($0.json["scope"].string ?? "").foregroundStyle(.secondary) }
                    TableColumn("Rows") { Text($0.json["rows"].string ?? "").monospacedDigit() }.width(min: 40, ideal: 50)
                    TableColumn("Outcome") { r in
                        Pill(text: r.json["outcome"].string ?? "", tint: r.json["outcome"].string == "ok" ? .green : .red)
                    }
                    .width(min: 60, ideal: 70)
                }
            }
        }
    }
}
