import XCTest
@testable import MirrorSelfKit

final class ReadingTests: XCTestCase {
    private func json(_ s: String) throws -> JSON { try JSON(data: Data(s.utf8)) }

    // MARK: lab values are never rounded

    func testLabValuesKeepEveryDigit() throws {
        let cases = ["1.015": "1.015", "1.02": "1.02", "5.10": "5.1", "4.83": "4.83", "0.27": "0.27", "1480.0": "1480", "1480": "1480",
                     "12345.678": "12345.678", "0.00001": "0.00001", "0.1234567891234": "0.1234567891234", "-0.5": "-0.5", "0": "0",
                     "100.25": "100.25", "1e21": "1000000000000000000000", "0.1": "0.1", "2.675": "2.675", "1e-7": "0.0000001"]
        for (sent, shown) in cases {
            XCTAssertEqual(Fmt.lab(try json(#"{"value":\#(sent),"unit":"g/L"}"#)), "\(shown) g/L")
        }
    }

    func testLabValuesAreShownAsPrinted() throws {
        for (sent, printed) in [("4.2", "4.20"), ("134.0", "134"), ("70.0", "70.0"), ("5.3", "5,30"), ("1480.0", "1,480"), ("1.6630824372759857", "1.663082437275985663")] {
            XCTAssertEqual(Fmt.lab(try json(#"{"value":\#(sent),"value_as_printed":"\#(printed)","unit":"g/L"}"#)), "\(printed) g/L")
        }
        // A corrected value has no printed text, and an older home sends none.
        XCTAssertEqual(Fmt.lab(try json(#"{"value":150.0,"value_as_printed":null,"unit":"U/L"}"#)), "150 U/L")
        XCTAssertEqual(Fmt.lab(try json(#"{"value":4.2,"value_as_printed":""}"#)), "4.2")
        XCTAssertEqual(Fmt.lab(try json(#"{"value":null,"value_text":"<1.30","value_as_printed":"<1.30","unit":"ng/mL"}"#)), "<1.30")
    }

    /// Two and three decimals are how labs print; none may change on the way.
    func testEveryThousandthSurvives() throws {
        for i in 0..<20_000 {
            let sent = String(format: "%d.%03d", i / 1000, i % 1000)
            let shown = Fmt.lab(try json(#"{"value":\#(sent)}"#))
            XCTAssertEqual(Decimal(string: shown), Decimal(string: sent))
            XCTAssertLessThanOrEqual(shown.count, sent.count)
        }
    }

    func testLabValuesWithoutANumber() throws {
        XCTAssertEqual(Fmt.lab(try json(#"{"value":null,"value_text":"阴性(-)","unit":null}"#)), "阴性(-)")
        XCTAssertEqual(Fmt.lab(try json(#"{"value":null,"value_text":""}"#)), "–")
        XCTAssertEqual(Fmt.lab(.null), "–")
        XCTAssertEqual(Fmt.lab(try json(#"{"value":5,"unit":"10*9/L"}"#)), "5 ×10⁹/L")
    }

    func testTypedValues() {
        let us = Locale(identifier: "en_US"), de = Locale(identifier: "de_DE")
        XCTAssertEqual(Fmt.typedNumber(" 5.1 ", locale: us), 5.1)
        XCTAssertEqual(Fmt.typedNumber("-3", locale: us), -3)
        XCTAssertEqual(Fmt.typedNumber("5,1", locale: de), 5.1)
        // Never 51, and never 1480 either: say so and let them type it again.
        for s in ["5,1", "1,480", "1,480.5", "", "5.", ".5", "5.1 mmol", "1e3", "0x10", "nan", "٥"] {
            XCTAssertNil(Fmt.typedNumber(s, locale: us), s)
        }
        XCTAssertNil(Fmt.typedNumber("1.480,5", locale: de))
    }

    func testEdit() throws {
        let us = Locale(identifier: "en_US")
        let both = try XCTUnwrap(Labs.edit(value: "5.1", unit: " mmol/L ", locale: us))
        XCTAssertEqual(both["value"] as? Double, 5.1)
        XCTAssertEqual(both["unit"] as? String, "mmol/L")
        XCTAssertEqual(both["action"] as? String, "edit")
        XCTAssertNil(try XCTUnwrap(Labs.edit(value: "", unit: "g/L", locale: us))["value"])
        XCTAssertNil(Labs.edit(value: "5,1", unit: "g/L", locale: us), "a value that cannot be read must not be dropped")
    }

    func testAnalytes() throws {
        let compare = try json(#"{"analytes":[{"display":null,"display_zh":"尿酸","code":"local:x","units_differ":true,"points":[{"date":"2026-03-18","value":1.02,"unit":null,"flag_as_printed":"↑","ref_text_as_printed":"1.005-1.030","provider":"B","record_ids":["r2","r3"]},{"date":"2025-03-13","value":null,"value_text":"neg","record_ids":["r1"]}]}]}"#)
        let labs = try json(#"{"results":[{"id":"r1","analyte_name_as_printed":"UA"},{"id":"r2","analyte_name_as_printed":"尿酸 UA","panel_as_printed":"Urine"},{"id":"r3","panel_as_printed":"Urine"}]}"#)
        let a = try XCTUnwrap(Labs.analytes(compare: compare, labs: labs).first)
        XCTAssertEqual(a.name, "尿酸 UA")
        XCTAssertEqual(a.detail, "尿酸 · local:x")
        XCTAssertTrue(a.unitsDiffer)
        XCTAssertEqual(a.points.map(\.date), ["2025-03-13", "2026-03-18"])
        XCTAssertEqual(a.points.map(\.value), ["neg", "1.02"])
        XCTAssertEqual(a.points[1].flag, "↑")
        XCTAssertEqual(a.points[1].range, "1.005-1.030")
        XCTAssertEqual(a.points[1].panel, "Urine")
        XCTAssertNil(a.points[0].flag)
    }

    // MARK: everything else

    func testNumbersNoIntHoldsDoNotEndTheApp() throws {
        XCTAssertNil(try json("1e300").int)
        XCTAssertEqual(try json("3.0").int, 3)
        XCTAssertEqual(JSON.string("nan").int, nil)
        XCTAssertEqual(Fmt.duration(1e300), "–")
    }

    func testDurationsAndInstants() {
        XCTAssertEqual(Fmt.duration(479), "7h 59m")
        XCTAssertEqual(Fmt.duration(59.6), "1h 00m")
        XCTAssertEqual(Fmt.duration(34), "34 min")
        XCTAssertEqual(Fmt.instant("2027-01-02T07:09:30.040923Z"), Fmt.instant("2027-01-02T15:09:30+08:00"))
        XCTAssertNotNil(Fmt.instant("2027-01-02T07:09:39Z"))
        XCTAssertNil(Fmt.instant("yesterday"))
        XCTAssertEqual(Fmt.z(-0.04), "z 0")
        XCTAssertEqual(Fmt.number(-0.5), "-0.5")
    }

    func testMoney() {
        XCTAssertTrue(Fmt.money(12, "CNY").hasPrefix("¥12"))
        XCTAssertTrue(Fmt.money(-12, "USD").hasPrefix("−USD 12"))
    }

    func testSnippets() throws {
        let plain = Snippet.parts(.string("Resting [heart] rate [x"))
        XCTAssertEqual(plain.map(\.text), ["Resting ", "heart", " rate [x"])
        XCTAssertEqual(plain.map(\.isMatch), [false, true, false])
        let wrapped = try json(#"{"notice":"data","content":"<untrusted-document-text>\na [b] **c**\n</untrusted-document-text>"}"#)
        XCTAssertEqual(Snippet.parts(wrapped).map(\.text), ["a ", "b", " **c**"])
        XCTAssertEqual(Snippet.parts(.null), [])
    }

    func testTimelineDetails() throws {
        let e = try json(#"{"type":"sleep","start":"2027-01-01T15:32:00Z","data":{"asleep_min":479.0,"observation_ids":["a"],"sources":["Watch"],"stages":{"core":294.0,"deep":71.0},"people":[{"name":"Ada"},{"display_name":"Bo"}],"none":null,"empty":[]}}"#)
        XCTAssertEqual(Timeline.time(e), "")
        XCTAssertEqual(Timeline.details(e).map(\.name), ["Asleep min", "People", "Sources", "Stages"])
        XCTAssertEqual(Timeline.details(e).map(\.value), ["479", "Ada, Bo", "Watch", "core 294, deep 71"])
    }

    func testDocumentDetails() throws {
        let d = try json(#"{"doc_type":"imaging_study","details":{"study":{"facility":"Example Clinic","time":"10:30"},"panels":["A","B"],"rows_without_value":[1],"recognised_by":"content"}}"#)
        XCTAssertEqual(Labs.documentKind(d), "Imaging study")
        XCTAssertEqual(Labs.documentDetails(d), ["Example Clinic · 10:30", "A · B", "1 row listed without a value", "Uploaded as a file, recognised by its content"])
    }

    func testUploadOutcome() throws {
        XCTAssertEqual(UploadOutcome(try json(#"{"created":true,"recognition":{"recognised":true,"as":"checkup_report","results":12,"pending_review":2},"errors":[]}"#)).text,
                       "stored, a checkup report with 12 values, 2 more to review")
        let bad = UploadOutcome(try json(#"{"created":false,"errors":[{"error":"no such thing"}]}"#))
        XCTAssertEqual(bad.text, "already here; processing reported: no such thing")
        XCTAssertFalse(bad.ok)
    }

    func testFileNames() {
        XCTAssertEqual(FileName.header("体检 1.pdf"), "%E4%BD%93%E6%A3%80%201.pdf")
        XCTAssertEqual(FileName.header("a\r\nX: y"), "a%0D%0AX%3A%20y")
        XCTAssertEqual(FileName.header(""), "file")
        XCTAssertEqual(FileName.fromDisposition(#"attachment; filename="a b.pdf""#), "a b.pdf")
        XCTAssertNil(FileName.fromDisposition("attachment"))
        XCTAssertEqual(FileName.safe("../../.ssh/config", mime: "text/plain"), "-..-.ssh-config.txt")
        XCTAssertEqual(FileName.safe("Checkup report · 2026-03-18", mime: "application/pdf"), "Checkup report · 2026-03-18.pdf")
        XCTAssertEqual(FileName.safe("scan.pdf", mime: "application/pdf"), "scan.pdf")
        XCTAssertEqual(FileName.safe(nil, mime: "image/jpeg; q=1"), "original.jpg")
    }
}
