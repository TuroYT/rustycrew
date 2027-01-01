import XCTest
@testable import RustyCrewKit

final class DeviceTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDown() {
        Language.now = .english
        try? FileManager.default.removeItem(at: root)
    }

    private var box: ShareBox { ShareBox(root: root.appendingPathComponent("box")) }

    private func file(_ bytes: Int) throws -> URL {
        let file = root.appendingPathComponent("\(bytes)")
        try Data(count: bytes).write(to: file)
        return file
    }

    func testTheAppLocksAfterAWholeMinuteAway() {
        var absence = Absence(most: 60)
        XCTAssertFalse(absence.end(now: 500))
        absence.begin(now: 500)
        XCTAssertFalse(absence.end(now: 559.9))
        absence.begin(now: 600)
        // Twice out of sight is still one absence.
        absence.begin(now: 650)
        XCTAssertTrue(absence.end(now: 660))
        XCTAssertFalse(absence.end(now: 9000))
    }

    func testTheLanguageIsTheChosenOneOrThatOfTheDevice() {
        XCTAssertEqual(Language.of(choice: "english", system: ["fr-FR"]), .english)
        XCTAssertEqual(Language.of(choice: "french", system: []), .french)
        for (system, language) in [(["fr-CA", "en"], Language.french), (["FR"], .french), (["en", "fr"], .english),
                                   (["fry"], .english), ([], .english)] {
            XCTAssertEqual(Language.of(choice: "system", system: system), language, "\(system)")
        }
    }

    func testFrenchCountsZeroAsOne() {
        let count = { plural($0, ("{n} file", "{n} files"), ("{n} fichier", "{n} fichiers")) }
        XCTAssertEqual([0, 1, 2].map(count), ["0 files", "1 file", "2 files"])
        Language.now = .french
        XCTAssertEqual([0, 1, 2].map(count), ["0 fichier", "1 fichier", "2 fichiers"])
    }

    func testATitleIsWrittenOnce() {
        XCTAssertEqual(sharedText("a", "http://x"), "a\nhttp://x")
        XCTAssertEqual(sharedText("a", "a b"), "a b")
        XCTAssertEqual(sharedText("a", ""), "a")
        XCTAssertEqual(sharedText("", "b"), "b")
        XCTAssertEqual(sharedText("", ""), "")
    }

    func testOnlyTheFilesOfTheShareHaveAnAddress() {
        XCTAssertEqual(position("id/0", id: "id", files: 1), 0)
        for path in ["id/1", "id/-1", "id/", "id/0/..", "id", "other/0", "id/../../x", "id/+0", "id/00"] {
            XCTAssertNil(position(path, id: "id", files: 1), path)
        }
        XCTAssertNil(position("id/0", id: "id", files: 0))
    }

    func testAShareArrivesWhole() throws {
        let filling = try ShareBox.Filling(box)
        filling.add(text: "look")
        filling.add(try file(3), name: "../é.png", mime: "image/png")
        XCTAssertEqual(box.waiting(), [], "nobody sees it before it is whole")
        let share = try filling.finish()
        XCTAssertEqual(box.waiting(), [share])
        XCTAssertEqual(share.files, [Share.File(name: "é.png", mime: "image/png")])
        let copy = try XCTUnwrap(box.file("\(share.id)/0", of: share))
        XCTAssertEqual(try Data(contentsOf: copy).count, 3)
        XCTAssertNil(box.file("\(share.id)/1", of: share))
        box.drop("../box")
        XCTAssertEqual(box.waiting().count, 1)
        box.drop(share.id)
        XCTAssertEqual(box.waiting(), [])
    }

    func testAFileIsCopiedUpToTheLimitAndNotOneByteMore() throws {
        let filling = try ShareBox.Filling(box, mostBytes: 100)
        for size in [0, 100, 101] { filling.add(try file(size), name: "\(size)", mime: "") }
        filling.add(nil, name: "gone", mime: "")
        filling.add(root, name: "folder", mime: "")
        let share = try filling.finish()
        XCTAssertEqual(share.files.map(\.name), ["0", "100"])
        XCTAssertEqual(share.left, [.tooLarge(name: "101"), .unreadable(name: "gone"), .unreadable(name: "folder")])
    }

    func testAMessageHoldsTwentyFiles() throws {
        for (count, left) in [(20, []), (21, [Share.LeftOut.tooMany(count: 1)]), (23, [.tooMany(count: 3)])] {
            let filling = try ShareBox.Filling(box)
            let one = try file(1)
            for _ in 0..<count { filling.add(one, name: "a", mime: "") }
            let share = try filling.finish()
            XCTAssertEqual(share.files.count, 20)
            XCTAssertEqual(share.left, left)
        }
    }

    func testNothingLeavesNothingBehind() throws {
        XCTAssertTrue(try ShareBox.Filling(box).finish().isEmpty)
        try ShareBox.Filling(box).cancel()
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: box.root.path), [])
    }

    func testWhatNobodyTookGoesAfterADay() throws {
        let filling = try ShareBox.Filling(box)
        filling.add(text: "a")
        _ = try filling.finish()
        _ = try ShareBox.Filling(box)
        box.tidy(now: Date(timeIntervalSinceNow: ShareBox.longest - 60))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: box.root.path).count, 2)
        box.tidy(now: Date(timeIntervalSinceNow: ShareBox.longest + 60))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: box.root.path), [])
        ShareBox(root: root.appendingPathComponent("missing")).tidy()
    }

    func testWhatWasLeftOutIsSaid() {
        XCTAssertEqual(words(.tooMany(count: 1)), "A message holds 20 files, so 1 was left out.")
        Language.now = .french
        XCTAssertEqual(words(.tooLarge(name: "a")), "a dépasse 20 Mo et a été laissé de côté.")
    }
}
