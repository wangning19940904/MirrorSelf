import Foundation
import MirrorSelfKit
import Observation

/// What the sections share: the connection to the open home and where in the
/// app the person is. Who opens the home (a server on this Mac, a sign-in
/// elsewhere) is not its concern.
@MainActor
@Observable
public final class Hub {
    public private(set) var client: APIClient?
    /// Bumped by Reload; views load again when it changes.
    public private(set) var generation = 0
    public private(set) var pendingReview = 0
    /// What became of the files sent since the app was opened, newest first.
    public internal(set) var sent: [SentFile] = []

    public var section: AppSection = .overview
    var metrics = MetricSelection()
    var original: OriginalRequest?

    /// Called when the home no longer accepts the credential.
    @ObservationIgnored public var onSignInRequired: (() -> Void)?

    public init() {}

    /// Opens a home. Nothing of the one before stays.
    public func open(_ client: APIClient) {
        self.client = client
        section = .overview
        metrics = MetricSelection()
        original = nil
        sent = []
        pendingReview = 0
        reload()
    }

    public func close() {
        client = nil
        original = nil
        sent = []
        pendingReview = 0
    }

    public func reload() {
        generation += 1
        Task { await refreshReviewCount() }
    }

    func refreshReviewCount() async {
        if let r = try? await get("review") { pendingReview = r["count"].int ?? 0 }
    }

    // MARK: API

    func get(_ path: String, query: [String: String] = [:]) async throws -> JSON {
        try await call { try await $0.get(path, query: query) }
    }

    /// Runs `f` with the open home, and notices when it asks to sign in again.
    func call<T: Sendable>(_ f: (APIClient) async throws -> T) async throws -> T {
        guard let client else { throw CancellationError() }
        do {
            return try await f(client)
        } catch APIError.signInRequired {
            // An answer to an earlier credential says nothing about this one.
            if client === self.client { onSignInRequired?() }
            throw CancellationError()
        }
    }

    // MARK: going places

    public func show(_ section: AppSection) { self.section = section }

    func showMetric(_ code: String) {
        metrics = MetricSelection(code: code, extra: [], range: metrics.range, bucket: .day)
        section = .metrics
    }

    func showOriginal(_ rawId: String?, name: String?) {
        guard let rawId else { return }
        original = OriginalRequest(rawId: rawId, name: name)
    }
}

struct OriginalRequest: Identifiable, Equatable {
    let id = UUID()
    let rawId: String
    let name: String?
}

public struct SentFile: Identifiable, Equatable {
    public let id = UUID()
    var name: String
    var text = "sending…"
    var ok: Bool?
}

/// The sections, in the order and with the wording of the web console, and
/// the account.
public enum AppSection: String, CaseIterable, Identifiable {
    case overview, timeline, metrics, money, labs, review, files, search, audit, account

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .overview: "Overview"
        case .timeline: "Timeline"
        case .metrics: "Metrics"
        case .money: "Money"
        case .labs: "Labs"
        case .review: "Review"
        case .files: "Files"
        case .search: "Search"
        case .audit: "Audit log"
        case .account: "Account"
        }
    }

    public var icon: String {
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
        case .account: "person.crop.circle"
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

    static let usual = "ms:resting_hr"

    var code = MetricSelection.usual
    var extra: [String] = []
    var range: Range = .d90
    var bucket: Bucket = .day

    var all: [String] { [code] + extra.filter { $0 != code } }
}
