import AppKit
import Foundation
import Observation

/// The connection to one MirrorSelf home: finds or starts `mirrorself serve`
/// on the registry port and talks to its REST API with the home's API token.
@MainActor
@Observable
final class Hub {
    static let shared = Hub()

    enum State: Equatable {
        case connecting
        case ready
        case noHome
        case failed(String)
    }

    /// MirrorSelf's REST port in the service registry (12500–12599 block).
    let port = 12500
    var baseURL: URL { URL(string: "http://127.0.0.1:\(port)")! }

    private(set) var state: State = .connecting
    private(set) var homePath: String
    /// True when this app started the server and stops it on quit.
    private(set) var ownsServer = false
    private(set) var serverLog: [String] = []
    var pendingReview = 0
    /// Bumped by Reload; views reload when it changes.
    private(set) var generation = 0

    var section: AppSection = .overview
    var metrics = MetricSelection()

    @ObservationIgnored private var token = ""
    @ObservationIgnored private var process: Process?
    @ObservationIgnored private var connecting = false

    private init() {
        homePath = Hub.initialHome()
    }

    /// A folder chosen in the app, else `$MIRRORSELF_HOME`, else ~/.mirrorself.
    static func initialHome() -> String {
        if let saved = UserDefaults.standard.string(forKey: "homePath"), !saved.isEmpty { return saved }
        if let env = ProcessInfo.processInfo.environment["MIRRORSELF_HOME"], !env.isEmpty { return env }
        return NSHomeDirectory() + "/.mirrorself"
    }

    var homeDisplay: String {
        homePath.replacingOccurrences(of: NSHomeDirectory(), with: "~", options: .anchored)
    }

    // MARK: connecting

    func connect() async {
        guard !connecting, state != .ready else { return }
        connecting = true
        defer { connecting = false }
        state = .connecting

        let tokenURL = URL(fileURLWithPath: homePath).appendingPathComponent("api.token")
        guard let raw = try? String(contentsOf: tokenURL, encoding: .utf8) else {
            state = .noHome
            return
        }
        token = raw.trimmingCharacters(in: .whitespacesAndNewlines)

        // A server already listening: use it if it serves this home.
        if await healthy() {
            if await authorized() {
                ownsServer = false
                await ready()
            } else {
                state = .failed("Port \(port) is held by a MirrorSelf server for a different home. Stop that server (Ctrl-C in its terminal) and try again.")
            }
            return
        }

        guard let binary = Hub.serverBinary() else {
            state = .failed("Could not find the mirrorself binary. Build the app with apps/macos/build.sh, or set MIRRORSELF_BIN.")
            return
        }
        do {
            try startServer(binary)
        } catch {
            state = .failed("Could not start \(binary.path): \(error.localizedDescription)")
            return
        }
        for _ in 0..<60 {
            try? await Task.sleep(for: .milliseconds(250))
            if let p = process, !p.isRunning {
                let tail = serverLog.suffix(4).joined(separator: "\n")
                state = .failed("mirrorself serve stopped.\n\(tail)")
                process = nil
                return
            }
            if await healthy() {
                if await authorized() {
                    ownsServer = true
                    await ready()
                } else {
                    state = .failed("The server did not accept this home's API token.")
                }
                return
            }
        }
        state = .failed("mirrorself serve did not answer on port \(port).\n\(serverLog.suffix(4).joined(separator: "\n"))")
    }

    private func ready() async {
        state = .ready
        await refreshReviewCount()
    }

    func reload() {
        generation += 1
        Task { await refreshReviewCount() }
    }

    /// Switches to another home, stopping a server this app started.
    func useHome(_ path: String) async {
        stop()
        UserDefaults.standard.set(path, forKey: "homePath")
        homePath = path
        state = .connecting
        generation += 1
        await connect()
    }

    func retry() async {
        state = .connecting
        await connect()
    }

    /// Stops the server if this app started it. SIGINT lets it shut down cleanly.
    func stop() {
        if let p = process, p.isRunning { p.interrupt() }
        process = nil
        ownsServer = false
    }

    static func serverBinary() -> URL? {
        var candidates: [URL] = []
        if let env = ProcessInfo.processInfo.environment["MIRRORSELF_BIN"] { candidates.append(URL(fileURLWithPath: env)) }
        candidates.append(Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/mirrorself"))
        candidates.append(URL(fileURLWithPath: NSHomeDirectory() + "/.cargo/bin/mirrorself"))
        candidates.append(URL(fileURLWithPath: "/opt/homebrew/bin/mirrorself"))
        candidates.append(URL(fileURLWithPath: "/usr/local/bin/mirrorself"))
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0.path) }
    }

    private func startServer(_ binary: URL) throws {
        let p = Process()
        p.executableURL = binary
        // An explicit address: fail on a conflict rather than pick another port.
        p.arguments = ["--home", homePath, "serve", "--addr", "127.0.0.1:\(port)"]
        let pipe = Pipe()
        p.standardError = pipe
        p.standardOutput = pipe
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            guard !data.isEmpty, let text = String(data: data, encoding: .utf8) else { return }
            let lines = text.split(separator: "\n").map(String.init)
            Task { @MainActor in
                Hub.shared.serverLog.append(contentsOf: lines)
                if Hub.shared.serverLog.count > 200 { Hub.shared.serverLog.removeFirst(Hub.shared.serverLog.count - 200) }
            }
        }
        serverLog = []
        try p.run()
        process = p
    }

    private func healthy() async -> Bool {
        var req = URLRequest(url: baseURL.appendingPathComponent("v1/health"))
        req.timeoutInterval = 1
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              (resp as? HTTPURLResponse)?.statusCode == 200,
              let json = try? JSON(data: data) else { return false }
        return json["ok"].bool == true
    }

    private func authorized() async -> Bool {
        var req = URLRequest(url: baseURL.appendingPathComponent("v1/metrics"))
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 5
        guard let (_, resp) = try? await URLSession.shared.data(for: req) else { return false }
        return (resp as? HTTPURLResponse)?.statusCode == 200
    }

    // MARK: API

    struct APIError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    func get(_ path: String, _ query: [String: String?] = [:]) async throws -> JSON {
        var comps = URLComponents(url: baseURL.appendingPathComponent("v1/" + path), resolvingAgainstBaseURL: false)!
        let items = query.compactMap { k, v in v.map { URLQueryItem(name: k, value: $0) } }
        if !items.isEmpty { comps.queryItems = items.sorted { $0.name < $1.name } }
        var req = URLRequest(url: comps.url!)
        return try await send(&req)
    }

    func post(_ path: String, body: [String: Any]) async throws -> JSON {
        var req = URLRequest(url: baseURL.appendingPathComponent("v1/" + path))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        return try await send(&req)
    }

    private func send(_ req: inout URLRequest) async throws -> JSON {
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 30
        let (data, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        let json = (try? JSON(data: data)) ?? .null
        guard (200..<300).contains(status) else {
            if status == 0 || status == 401 { state = .failed("Lost the connection to the MirrorSelf server.") }
            throw APIError(message: json["error"].string ?? "HTTP \(status)")
        }
        return json
    }

    /// The original file from the vault, saved where the user chooses.
    func saveOriginal(rawId: String, suggestedName: String?) async {
        var req = URLRequest(url: baseURL.appendingPathComponent("v1/raw/\(rawId)"))
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse, http.statusCode == 200 else {
            NSSound.beep()
            return
        }
        var name = suggestedName ?? "original"
        if let disposition = http.value(forHTTPHeaderField: "Content-Disposition"),
           let start = disposition.range(of: "filename=\"") {
            let rest = disposition[start.upperBound...]
            if let end = rest.firstIndex(of: "\"") { name = String(rest[..<end]) }
        }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.message = "Save the original file from the vault (decrypted)."
        if panel.runModal() == .OK, let url = panel.url {
            try? data.write(to: url)
        }
    }

    func refreshReviewCount() async {
        if let r = try? await get("review") { pendingReview = r["count"].int ?? 0 }
    }

    func showMetric(_ code: String) {
        metrics = MetricSelection(code: code, extra: [], range: metrics.range, bucket: .day)
        section = .metrics
    }
}

enum AppSection: String, CaseIterable, Identifiable {
    case overview, timeline, metrics, money, labs, review, files, search, audit

    var id: String { rawValue }

    var title: String {
        switch self {
        case .overview: "Overview"
        case .timeline: "Timeline"
        case .metrics: "Metrics"
        case .money: "Money"
        case .labs: "Labs"
        case .review: "Review"
        case .files: "Files"
        case .search: "Search"
        case .audit: "Audit Log"
        }
    }

    var icon: String {
        switch self {
        case .overview: "square.grid.2x2"
        case .timeline: "calendar.day.timeline.left"
        case .metrics: "chart.xyaxis.line"
        case .money: "yensign.circle"
        case .labs: "testtube.2"
        case .review: "checkmark.seal"
        case .files: "doc.on.doc"
        case .search: "magnifyingglass"
        case .audit: "list.bullet.clipboard"
        }
    }
}

struct MetricSelection: Equatable {
    enum Range: String, CaseIterable, Identifiable {
        case d30 = "30d", d90 = "90d", y1 = "1y", all
        var id: String { rawValue }
        var title: String {
            switch self {
            case .d30: "30 days"
            case .d90: "90 days"
            case .y1: "Year"
            case .all: "All"
            }
        }
        var from: String { self == .all ? "1900-01-01" : rawValue }
    }

    enum Bucket: String, CaseIterable, Identifiable {
        case day, week, month
        var id: String { rawValue }
        var title: String { rawValue.capitalized }
    }

    var code = "ms:resting_hr"
    var extra: [String] = []
    var range: Range = .d90
    var bucket: Bucket = .day

    var all: [String] { [code] + extra.filter { $0 != code } }
}
