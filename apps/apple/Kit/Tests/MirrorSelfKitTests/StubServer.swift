import Foundation
import Network
@testable import MirrorSelfKit

/// A web server of a few lines on a free loopback port: answers each request
/// with what `answer` says and remembers what it was asked.
final class StubServer: @unchecked Sendable {
    struct Request { let line: String, headers: [String: String], body: Data }
    struct Answer { var status = 200; var headers: [String: String] = [:]; var body = "{}" }

    private let listener: NWListener
    private let queue = DispatchQueue(label: "stub")
    private let answer: @Sendable (Request) -> Answer
    private var seen: [Request] = []
    var requests: [Request] { queue.sync { seen } }
    let home: HomeAddress

    init(_ answer: @escaping @Sendable (Request) -> Answer) throws {
        self.answer = answer
        let p = NWParameters.tcp
        p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: p)
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        // Set below; connections come only after this initializer.
        nonisolated(unsafe) var handle: ((NWConnection) -> Void)?
        listener.newConnectionHandler = { handle?($0) }
        listener.start(queue: queue)
        guard ready.wait(timeout: .now() + 5) == .success, let port = listener.port else { throw URLError(.cannotConnectToHost) }
        home = try HomeAddress("http://127.0.0.1:\(port.rawValue)")
        handle = { [weak self] c in
            guard let self else { return }
            c.start(queue: self.queue)
            self.read(c, Data())
        }
    }

    deinit { listener.cancel() }

    private func read(_ c: NWConnection, _ before: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { [weak self] data, _, done, _ in
            guard let self else { return }
            let all = before + (data ?? Data())
            guard let end = all.range(of: Data("\r\n\r\n".utf8)) else { return done ? c.cancel() : self.read(c, all) }
            let lines = String(decoding: all[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
            let headers = Dictionary(lines.dropFirst().compactMap { l in
                l.firstIndex(of: ":").map { (l[..<$0].lowercased(), l[l.index(after: $0)...].trimmingCharacters(in: .whitespaces)) }
            }, uniquingKeysWith: { a, _ in a })
            let body = all[end.upperBound...]
            if body.count < Int(headers["content-length"] ?? "0") ?? 0, !done { return self.read(c, all) }
            let r = Request(line: lines[0], headers: headers, body: Data(body))
            self.seen.append(r)
            let a = self.answer(r)
            let extra = a.headers.map { "\($0): \($1)\r\n" }.joined()
            let out = "HTTP/1.1 \(a.status) X\r\nContent-Length: \(a.body.utf8.count)\r\nConnection: close\r\n\(extra)\r\n\(a.body)"
            c.send(content: Data(out.utf8), completion: .contentProcessed { _ in c.cancel() })
        }
    }
}
