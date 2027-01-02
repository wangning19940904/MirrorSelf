import MirrorSelfKit
import PDFKit
import SwiftUI
import UniformTypeIdentifiers

/// A file from the vault on its way to a place the person chooses. That is
/// the only way anything from the API is written to disk.
struct ExportedFile: FileDocument {
    static let readableContentTypes: [UTType] = [.data]
    let data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

extension View {
    /// Fetches the original somebody asked for. A phone shows it, with a way
    /// to save it; a Mac asks where to save it.
    public func originals(_ hub: Hub) -> some View { modifier(Originals(hub: hub)) }
}

private struct Originals: ViewModifier {
    @Bindable var hub: Hub
    @State private var file: APIClient.Original?
    @State private var saving = false
    @State private var error: String?

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .task(id: hub.original?.id) {
                guard let wanted = hub.original else { return }
                do {
                    file = try await hub.call { try await $0.original(wanted.rawId, suggestedName: wanted.name) }
                    saving = true
                } catch is CancellationError {
                } catch {
                    self.error = error.localizedDescription
                }
            }
            .fileExporter(isPresented: $saving, document: file.map { ExportedFile(data: $0.data) }, contentTypes: [file?.type ?? .data],
                          defaultFilename: file?.name) { done(failed: $0) } onCancellation: { file = nil }
            .fileDialogMessage(Text("Save the original file from the vault (decrypted)."))
            .alert("Couldn’t save the original", isPresented: Binding(get: { error != nil }, set: { if !$0 { error = nil } })) {} message: {
                Text(error ?? "")
            }
        #else
        content.sheet(item: $hub.original) { OriginalView(wanted: $0).environment(hub) }
        #endif
    }

    private func done(failed result: Result<URL, any Error>) {
        file = nil
        if case .failure(let e) = result { error = e.localizedDescription }
    }
}

extension APIClient.Original {
    var type: UTType {
        UTType(filenameExtension: (name as NSString).pathExtension) ?? UTType(mimeType: mime.components(separatedBy: ";")[0]) ?? .data
    }
}

#if os(iOS)
/// Shows an original from memory.
struct OriginalView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.dismiss) private var dismiss
    let wanted: OriginalRequest
    @State private var file: APIClient.Original?
    @State private var error: String?
    @State private var saving = false

    var body: some View {
        NavigationStack {
            Group {
                if let file {
                    Preview(file: file)
                } else if let error {
                    ContentUnavailableView("Couldn’t load", systemImage: "exclamationmark.triangle", description: Text(error))
                } else {
                    ProgressView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle(file?.name ?? "Original")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    Button { saving = true } label: { Label("Save to Files", systemImage: "square.and.arrow.down") }
                        .disabled(file == nil)
                }
            }
        }
        .task {
            do {
                file = try await hub.call { try await $0.original(wanted.rawId, suggestedName: wanted.name) }
            } catch is CancellationError {
            } catch {
                self.error = error.localizedDescription
            }
        }
        .fileExporter(isPresented: $saving, document: file.map { ExportedFile(data: $0.data) }, contentType: file?.type ?? .data,
                      defaultFilename: file?.name) { result in
            if case .failure(let e) = result { error = e.localizedDescription }
        }
    }

    private struct Preview: View {
        let file: APIClient.Original

        var body: some View {
            if let pdf = PDFDocument(data: file.data) {
                PDFPages(document: pdf).ignoresSafeArea(edges: .bottom)
            } else if let image = UIImage(data: file.data) {
                ScrollView([.horizontal, .vertical]) {
                    Image(uiImage: image).resizable().scaledToFit()
                        .containerRelativeFrame([.horizontal])
                        .accessibilityLabel(Text(file.name))
                }
            } else if file.data.count < 1_000_000, let text = String(data: file.data, encoding: .utf8) {
                ScrollView {
                    Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading).padding()
                }
            } else {
                ContentUnavailableView("No preview for this kind of file", systemImage: "doc",
                                       description: Text("You can save it and open it in another app."))
            }
        }
    }
}

private struct PDFPages: UIViewRepresentable {
    let document: PDFDocument

    func makeUIView(context: Context) -> PDFView {
        let v = PDFView()
        v.autoScales = true
        v.delegate = context.coordinator
        v.document = document
        return v
    }

    func updateUIView(_ v: PDFView, context: Context) {}
    func makeCoordinator() -> NoLinks { NoLinks() }

    /// A link in an imported file goes nowhere.
    final class NoLinks: NSObject, PDFViewDelegate {
        func pdfViewWillClick(onLink sender: PDFView, with url: URL) {}
    }
}
#endif
