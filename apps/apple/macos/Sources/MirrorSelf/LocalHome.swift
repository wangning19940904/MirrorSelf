import Foundation
import MirrorSelfKit
import MirrorSelfUI
import Observation

/// A home on this Mac: finds or starts `mirrorself serve` on the registry
/// port and uses the home's own API token.
@MainActor
@Observable
final class LocalHome {
    enum State: Equatable {
        case connecting
        case ready
        case noHome
        case failed(String)
    }

    /// MirrorSelf's REST port in the service registry (12500–12599 block).
    /// `MIRRORSELF_PORT` names another one, for development.
    let port = ProcessInfo.processInfo.environment["MIRRORSELF_PORT"].flatMap(Int.init) ?? 12500
    private var address: HomeAddress { try! HomeAddress("http://127.0.0.1:\(port)") }

    private(set) var state: State = .connecting
    private(set) var homePath: String
    /// True when this app started the server and stops it on quit.
    private(set) var ownsServer = false
    private(set) var serverLog: [String] = []

    private let hub: Hub
    @ObservationIgnored private var process: Process?
    @ObservationIgnored private var connecting = false
    /// Bumped when another home is opened, so that the answer for the one
    /// before is dropped.
    @ObservationIgnored private var attempt = 0

    init(hub: Hub) {
        self.hub = hub
        homePath = LocalHome.initialHome()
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
        attempt += 1
        let mine = attempt
        defer { if mine == attempt { connecting = false } }
        state = .connecting

        let tokenURL = URL(fileURLWithPath: homePath).appendingPathComponent("api.token")
        guard let raw = try? String(contentsOf: tokenURL, encoding: .utf8), let token = Credential.apiToken(raw) else {
            state = .noHome
            return
        }
        let client = APIClient(home: address, token: token)

        // A server already listening: use it if it serves this home.
        let listening = await healthy()
        guard mine == attempt else { return }
        if listening {
            let ours = await accepts(client)
            guard mine == attempt else { return }
            if ours {
                ownsServer = false
                ready(client)
            } else {
                state = .failed("Port \(port) is held by a MirrorSelf server for a different home. Stop that server (Ctrl-C in its terminal) and try again.")
            }
            return
        }

        guard let binary = LocalHome.serverBinary() else {
            state = .failed("Could not find the mirrorself binary. Build the app with apps/apple/macos/build.sh, or set MIRRORSELF_BIN.")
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
            guard mine == attempt else { return }
            if let p = process, !p.isRunning {
                state = .failed("mirrorself serve stopped.\n\(serverLog.suffix(4).joined(separator: "\n"))")
                process = nil
                return
            }
            let listening = await healthy()
            guard mine == attempt else { return }
            if listening {
                let ours = await accepts(client)
                guard mine == attempt else { return }
                if ours {
                    ownsServer = true
                    ready(client)
                } else {
                    state = .failed("The server did not accept this home's API token.")
                }
                return
            }
        }
        state = .failed("mirrorself serve did not answer on port \(port).\n\(serverLog.suffix(4).joined(separator: "\n"))")
    }

    private func ready(_ client: APIClient) {
        hub.onSignInRequired = { [weak self] in self?.lost() }
        hub.open(client)
        state = .ready
    }

    /// The server no longer takes this home's token: it is another server now.
    private func lost() {
        hub.close()
        state = .failed("Lost the connection to the MirrorSelf server.")
    }

    /// Switches to another home, stopping a server this app started.
    func useHome(_ path: String) async {
        close()
        UserDefaults.standard.set(path, forKey: "homePath")
        homePath = path
        await connect()
    }

    /// Lets go of this home, for instance to open one at an address.
    func close() {
        attempt += 1
        connecting = false
        let server = process
        stop()
        // The next server needs the port.
        server?.waitUntilExit(atMost: 3)
        hub.close()
        state = .connecting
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
        pipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard !data.isEmpty else { return handle.readabilityHandler = nil }
            let lines = String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
            Task { @MainActor in self?.log(lines) }
        }
        serverLog = []
        try p.run()
        process = p
    }

    private func log(_ lines: [String]) {
        serverLog.append(contentsOf: lines)
        if serverLog.count > 200 { serverLog.removeFirst(serverLog.count - 200) }
    }

    private func healthy() async -> Bool {
        let json = try? await APIClient(home: address, token: nil).get("health")
        return json?["ok"].bool == true
    }

    private func accepts(_ client: APIClient) async -> Bool {
        do { try await client.verify(); return true } catch { return false }
    }
}

private extension Process {
    func waitUntilExit(atMost seconds: TimeInterval) {
        let end = Date.now.addingTimeInterval(seconds)
        while isRunning, Date.now < end { usleep(20_000) }
    }
}
