import MirrorSelfKit
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct FilesView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: { try await hub.get("items", query: ["include_text": "true", "limit": "100"]) }) { (d: JSON) in
            let items = d["items"].array
            Page("Documents, notes and photos, with what was read from each file.") {
                AddFiles()
                Panel {
                    if items.isEmpty { Text("No files yet.").foregroundStyle(.secondary) }
                    ForEach(items.indices, id: \.self) { i in
                        FileRow(item: items[i])
                        if i < items.count - 1 { Divider() }
                    }
                }
                Notes(notes: d["notes"].strings)
            }
        }
    }
}

private struct FileRow: View {
    @Environment(Hub.self) private var hub
    @Environment(\.dynamicTypeSize) private var textSize
    let item: JSON
    @State private var whole = false

    var body: some View {
        let layout = textSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(alignment: .top))
        VStack(alignment: .leading, spacing: 6) {
            layout {
                VStack(alignment: .leading, spacing: 4) {
                    Text(item["title"].string ?? item["file_name"].string ?? item["id"].string ?? "").font(.headline)
                    Flow {
                        Pill(text: [item["type"].string, item["subtype"].string].compactMap { $0 }.joined(separator: " / "))
                        Pill(text: [item["status"].string, item["method"].string].compactMap { $0 }.joined(separator: " · "),
                             tint: item["status"].string == "needs_review" ? Palette.warn : .secondary)
                    }
                    Text(about).font(.callout).foregroundStyle(.secondary)
                }
                if !textSize.isAccessibilitySize { Spacer(minLength: 8) }
                if let raw = item["raw_id"].string ?? item["citations"].array.compactMap({ $0["raw_id"].string }).first {
                    LinkButton("Original…") { hub.showOriginal(raw, name: item["file_name"].string) }
                }
            }
            if let text = item["text"].string, !text.isEmpty {
                let long = text.count > 600 || text.split(separator: "\n", omittingEmptySubsequences: false).count > 8
                Text(item["text_source"].string == "ocr" ? "Text read from the image" : "Text from the file")
                    .font(.caption).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 6) {
                    Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                        .lineLimit(whole ? nil : 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if long { LinkButton(whole ? "Show less" : "Show all") { whole.toggle() }.font(.callout) }
                }
                .padding(10)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            }
        }
        .padding(.vertical, 6)
    }

    private var about: String {
        var parts: [String] = []
        if let f = item["file_name"].string { parts.append(f) }
        if let d = item["local_date"].string {
            parts.append("taken \(Fmt.date(d)) \(Fmt.time(item["event_start"].string))".trimmingCharacters(in: .whitespaces))
        } else {
            parts.append("received \(Fmt.stamp(item["received_at"].string))")
        }
        if let lat = item["lat"].double, let lon = item["lon"].double {
            parts.append("at \(Fmt.number(lat, digits: 4)), \(Fmt.number(lon, digits: 4))\(item["place"].string.map { " (\($0))" } ?? "")")
        }
        return parts.joined(separator: " · ")
    }
}

/// Sends files to the home, one after the other, and says what became of each.
private struct AddFiles: View {
    @Environment(Hub.self) private var hub
    @State private var choosing = false
    @State private var photos: [PhotosPickerItem] = []
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Flow(spacing: 10) {
                #if os(iOS)
                PhotosPicker(selection: $photos, matching: .images, preferredItemEncoding: .current) {
                    Label("Add photos", systemImage: "photo.on.rectangle")
                }
                .buttonStyle(.borderedProminent)
                Button { choosing = true } label: { Label("Add files", systemImage: "doc.badge.plus") }.buttonStyle(.bordered)
                #else
                Button("Add files…") { choosing = true }.buttonStyle(.borderedProminent)
                #endif
                if busy { ProgressView().controlSize(.small) }
                Text("Photos, PDFs, bills and Health exports.").foregroundStyle(.secondary)
            }
            .disabled(busy)
            if let error { Text(error).foregroundStyle(Palette.bad) }
            ForEach(hub.sent) { f in
                Text("\(f.name): \(f.text)" as String)
                    .foregroundStyle(f.ok == false ? Palette.bad : .secondary)
            }
        }
        .font(.callout)
        .frame(maxWidth: .infinity, alignment: .leading)
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): send(urls.map(Chosen.file))
            case .failure(let e): error = e.localizedDescription
            }
        }
        .onChange(of: photos) { _, items in
            guard !items.isEmpty else { return }
            photos = []
            send(items.map(Chosen.photo))
        }
        #if os(macOS)
        .dropDestination(for: URL.self) { urls, _ in
            let files = urls.filter(\.isFileURL)
            guard !files.isEmpty, !busy else { return false }
            send(files.map(Chosen.file))
            return true
        }
        #endif
    }

    private enum Chosen {
        case file(URL)
        case photo(PhotosPickerItem)
    }

    private func send(_ files: [Chosen]) {
        busy = true
        error = nil
        Task {
            for file in files {
                // Another home was opened meanwhile: these were not for it.
                if Task.isCancelled || hub.client == nil { break }
                await send(file)
            }
            busy = false
            hub.reload()
        }
    }

    private func send(_ chosen: Chosen) async {
        var entry: SentFile
        switch chosen {
        case .file(let url): entry = SentFile(name: url.lastPathComponent)
        case .photo: entry = SentFile(name: "Photo")
        }
        hub.sent.insert(entry, at: 0)
        func update() { if let i = hub.sent.firstIndex(where: { $0.id == entry.id }) { hub.sent[i] = entry } }
        do {
            let outcome: UploadOutcome
            switch chosen {
            case .file(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                outcome = try await hub.call { try await $0.upload(file: url, name: url.lastPathComponent) }
            case .photo(let item):
                guard let photo = try await item.loadTransferable(type: PickedPhoto.self) else { throw CocoaError(.fileReadUnknown) }
                entry.name = photo.name
                update()
                outcome = try await hub.call { try await $0.upload(data: photo.data, name: photo.name) }
            }
            entry.text = outcome.text
            entry.ok = outcome.ok
        } catch is CancellationError {
            entry.text = "not sent"
            entry.ok = false
        } catch {
            entry.text = error.localizedDescription
            entry.ok = false
        }
        update()
    }
}

/// A photo as the picker hands it over: the original bytes, with the place and
/// time the camera wrote, and the name from the library.
private struct PickedPhoto: Transferable {
    let data: Data
    let name: String

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .image) { received in
            PickedPhoto(data: try Data(contentsOf: received.file), name: received.file.lastPathComponent)
        }
    }
}
