import XCTest

/// Text from the API is data. `Text("… \(x)")` makes a localized string, and
/// those read Markdown, links included; `Text(x)`, `Text(verbatim:)` and
/// `Text("… \(x)" as String)` do not.
final class SourceRulesTests: XCTestCase {
    func testNoInterpolationInLocalizedText() throws {
        let apple = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../..").standardizedFileURL
        let calls = #"(Text|Button|Label|Toggle|Picker|LabeledContent|ContentUnavailableView|Section|confirmationDialog|alert|help|navigationTitle|accessibilityLabel|accessibilityValue|accessibilityHint)\("([^"\\]|\\[^(])*\\\("#
        var seen = 0
        for folder in ["Kit/Sources", "ios/MirrorSelf", "macos/Sources"] {
            let files = try XCTUnwrap(FileManager.default.enumerator(at: apple.appendingPathComponent(folder), includingPropertiesForKeys: nil))
            for case let file as URL in files where file.pathExtension == "swift" {
                seen += 1
                for (n, line) in try String(contentsOf: file, encoding: .utf8).components(separatedBy: "\n").enumerated()
                where line.range(of: calls, options: .regularExpression) != nil && !line.contains("as String") {
                    XCTFail("\(file.lastPathComponent):\(n + 1): \(line.trimmingCharacters(in: .whitespaces))")
                }
            }
        }
        XCTAssertGreaterThan(seen, 15)
    }
}
