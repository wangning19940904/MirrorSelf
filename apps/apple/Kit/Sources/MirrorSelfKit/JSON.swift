import Foundation

/// A parsed API response. The REST API is the contract; the app reads the
/// fields it shows and ignores the rest, so new fields never break it.
public enum JSON: Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSON])
    case object([String: JSON])

    public init(data: Data) throws {
        self = JSON.from(try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]))
    }

    static func from(_ any: Any) -> JSON {
        switch any {
        case let s as String:
            return .string(s)
        case let n as NSNumber:
            return CFGetTypeID(n) == CFBooleanGetTypeID() ? .bool(n.boolValue) : .number(n.doubleValue)
        case let a as [Any]:
            return .array(a.map(JSON.from))
        case let d as [String: Any]:
            return .object(d.mapValues(JSON.from))
        default:
            return .null
        }
    }

    public subscript(key: String) -> JSON {
        if case .object(let o) = self { return o[key] ?? .null }
        return .null
    }

    public subscript(index: Int) -> JSON {
        if case .array(let a) = self, a.indices.contains(index) { return a[index] }
        return .null
    }

    public var string: String? {
        switch self {
        case .string(let s): return s
        case .number(let n): return Fmt.exact(n)
        case .bool(let b): return b ? "true" : "false"
        default: return nil
        }
    }

    /// Numbers, and amounts the API sends as decimal strings ("12.00").
    public var double: Double? {
        switch self {
        case .number(let n): return n
        case .string(let s): return Double(s)
        default: return nil
        }
    }

    /// Nil for a number no `Int` holds: converting one would end the app.
    public var int: Int? { double.flatMap { Int(exactly: $0.rounded()) } }

    public var bool: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    public var array: [JSON] {
        if case .array(let a) = self { return a }
        return []
    }

    public var object: [String: JSON] {
        if case .object(let o) = self { return o }
        return [:]
    }

    public var isNull: Bool { self == .null }

    public var strings: [String] { array.compactMap(\.string) }

    /// The objects of a list by the text in one of their fields; the first wins.
    public func keyed(by field: String) -> [String: JSON] {
        Dictionary(array.compactMap { o in o[field].string.map { ($0, o) } }, uniquingKeysWith: { first, _ in first })
    }
}
