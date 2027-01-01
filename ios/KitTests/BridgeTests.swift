import XCTest
@testable import RustyCrewKit

final class BridgeTests: XCTestCase {
    func testMessagesCrossBothWays() {
        for message in [Message.text(""), .text("é\u{2028}"), .bytes(Data()), .bytes(Data([0, 255, 10]))] {
            XCTAssertEqual(Message(message.body), message)
        }
        for body: Any in ["text", ["bytes": "%"], ["text": 1], [String: String]()] {
            XCTAssertNil(Message(body))
        }
    }

    func testTheWordsOfThePageAreRead() {
        XCTAssertEqual(Wish(#"{"type":"connect"}"#), .connect)
        XCTAssertEqual(Wish(#"{"type":"back","closes":true}"#), .back(closes: true))
        XCTAssertEqual(Wish(#"{"type":"look","dark":true,"language":"french"}"#), .look(dark: true, language: "french"))
        XCTAssertEqual(Wish(#"{"type":"switch","id":"a"}"#), .show(machine: "a"))
        XCTAssertEqual(Wish(#"{"type":"lock","on":false}"#), .lock(on: false))
        XCTAssertEqual(Wish(#"{"type":"taken","id":"a"}"#), .taken(share: "a"))
        for text in ["", "[]", "{}", #"{"type":"lock"}"#, #"{"type":"switch"}"#, #"{"type":"battery"}"#] {
            XCTAssertNil(Wish(text), text)
        }
    }

    func testThePageReadsTheseWords() {
        // The same as in crates/web/src/phone/settings.rs.
        XCTAssertEqual(
            ToPage.app(version: "0.4.5", lock: true),
            #"{"lock":true,"note":"","step":"idle","type":"app","update":null,"version":"0.4.5"}"#
        )
        XCTAssertEqual(ToPage.back, #"{"type":"back"}"#)
        XCTAssertEqual(ToPage.pasted("a\"b"), #"{"text":"a\"b","type":"pasted"}"#)
        XCTAssertEqual(
            ToPage.machines(current: "a", list: [("a", "é", "x")]),
            #"{"current":"a","list":[{"address":"x","id":"a","name":"é"}],"type":"machines"}"#
        )
        let share = Share(id: "a", files: [Share.File(name: "é.png", mime: "image")])
        XCTAssertEqual(
            ToPage.shared(share),
            #"{"files":[{"mime":"image","name":"é.png"}],"id":"a","text":"","type":"shared"}"#
        )
    }

    private func message(_ length: UInt8, _ rest: String) -> Data {
        Data([PageFile.kind, 0, 0, 0, length]) + Data(rest.utf8)
    }

    func testAFileComesWithItsName() {
        let file = PageFile(message(2, "é!"))
        XCTAssertEqual(file?.name, "é")
        XCTAssertEqual(file?.bytes, Data("!".utf8))
        XCTAssertEqual(PageFile(message(0, ""))?.name, "file")
        XCTAssertEqual(PageFile(message(1, "a"))?.bytes, Data())
        // A part of a larger buffer does not start at 0.
        let part = (Data([1, 2]) + message(1, "ab")).dropFirst(2)
        XCTAssertEqual(PageFile(part)?.bytes, Data("b".utf8))
    }

    func testAMessageCutShortIsNotAFile() {
        XCTAssertNil(PageFile(Data()))
        XCTAssertNil(PageFile(message(2, "a")))
        XCTAssertNil(PageFile(Data([PageFile.kind, 0, 0, 0])))
        XCTAssertNil(PageFile(Data([PageFile.kind, 255, 255, 255, 255])))
        XCTAssertNil(PageFile(Data([1, 0, 0, 0, 0])))
    }

    func testANameStaysInItsFolder() {
        for (name, safe) in [
            ("../../a.txt", "a.txt"), ("..", "file"), (".hidden", "hidden"), ("a/", "a"), ("C:\\b.txt", "b.txt"),
            ("a\n\0b", "ab"), ("  ", "file"), ("été 1.png", "été 1.png"),
        ] {
            XCTAssertEqual(PageFile.safe(name), safe)
        }
        XCTAssertEqual(PageFile.safe(String(repeating: "a", count: 200)).utf8.count, 200)
        let long = PageFile.safe(String(repeating: "é", count: 99) + "a.png")
        XCTAssertEqual(long.utf8.count, 199)
        XCTAssertTrue(long.hasSuffix("éa.png"))
    }
}
