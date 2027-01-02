import MirrorSelfKit
import SwiftUI

struct SearchView: View {
    @Environment(Hub.self) private var hub
    @State private var text = ""
    @State private var query = ""

    #if os(macOS)
    private static let prompt = "Search events, merchants, people, files, metrics…"
    #else
    private static let prompt = "Events, people, files, metrics…"
    #endif

    var body: some View {
        #if os(macOS)
        results
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    HStack {
                        TextField(Self.prompt, text: $text).textFieldStyle(.roundedBorder).onSubmit(search)
                        Button("Search", action: search).keyboardShortcut(.defaultAction)
                    }
                    .padding(.horizontal, 20)
                    .padding(.vertical, 10)
                    Divider()
                }
                .background(.bar)
            }
        #else
        results
            .searchable(text: $text, placement: .navigationBarDrawer(displayMode: .always), prompt: Text(Self.prompt))
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .onSubmit(of: .search, search)
            .onChange(of: text) { _, now in if now.isEmpty { query = "" } }
        #endif
    }

    private func search() { query = text.trimmingCharacters(in: .whitespacesAndNewlines) }

    @ViewBuilder private var results: some View {
        if query.isEmpty {
            ContentUnavailableView("Search across every source", systemImage: "magnifyingglass",
                                   description: Text("Chinese, Japanese and Korean match by substring."))
        } else {
            AsyncContent(key: query, load: { [query] in
                (query, try await hub.get("search", query: ["q": query, "limit": "50"]))
            }) { (asked: String, d: JSON) in
                let hits = d["results"].array
                if hits.isEmpty {
                    ContentUnavailableView {
                        Label { Text("Nothing matches “\(asked)”." as String) } icon: { Image(systemName: "magnifyingglass") }
                    }
                } else {
                    List(hits.indices, id: \.self) { SearchHit(hit: hits[$0]) }
                    #if os(macOS)
                        .listStyle(.inset)
                    #endif
                }
            }
        }
    }
}

private struct SearchHit: View {
    @Environment(Hub.self) private var hub
    let hit: JSON

    var body: some View {
        let title = hit["title"].string ?? ""
        VStack(alignment: .leading, spacing: 4) {
            if hit["kind"].string == "metric" {
                LinkButton(title) { hub.showMetric(hit["id"].string ?? "") }.fontWeight(.semibold)
            } else {
                Text(title).fontWeight(.semibold)
            }
            Flow {
                Pill(text: hit["kind"].string ?? "")
                if let d = hit["local_date"].string { Text(Fmt.date(d)).font(.caption).foregroundStyle(.secondary) }
            }
            snippet.foregroundStyle(.secondary).font(.callout)
        }
        .padding(.vertical, 3)
    }

    /// Matches are highlighted; all of it is text.
    private var snippet: Text {
        var out = AttributedString()
        for part in Snippet.parts(hit["snippet"]) {
            var s = AttributedString(part.text)
            if part.isMatch {
                s.foregroundColor = Palette.warn
                s.inlinePresentationIntent = .stronglyEmphasized
            }
            out += s
        }
        return Text(out)
    }
}
