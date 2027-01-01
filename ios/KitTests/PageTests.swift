import XCTest
@testable import RustyCrewKit

final class PageTests: XCTestCase {
    private var folder = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(
            at: folder.appendingPathComponent("web/fonts"), withIntermediateDirectories: true
        )
        for (name, text) in [
            ("web/index.html", "<head></head><script>go()</script>"),
            ("web/a.js", "js"), ("web/fonts/é.woff2", "font"), ("secret.txt", "secret"), ("shared", "file"),
        ] {
            try Data(text.utf8).write(to: folder.appendingPathComponent(name))
        }
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: folder)
    }

    private func assets() throws -> PageAssets {
        let file = folder.appendingPathComponent("shared")
        return try PageAssets(folder: folder.appendingPathComponent("web"), hash: { $0 }) { path in
            path == "id/0" ? file : path == "id/1" ? file.appendingPathExtension("gone") : nil
        }
    }

    private func get(_ path: String, method: String = "GET") throws -> PageAnswer {
        let url = try XCTUnwrap(URL(string: path.hasPrefix("/") ? PageAddress.origin + path : path))
        return try assets().answer(method: method, url: url, machine: "0af")
    }

    func testOnlyScriptsWrittenInThePageGetAHash() {
        let none = { (data: Data) in data }
        let policy = contentPolicy("<script src=\"/a.js\"></script><script type=\"module\">é\n</script>", hash: none)
        XCTAssertEqual(policy.components(separatedBy: "'sha256-").count, 2)
        XCTAssertTrue(policy.contains("'sha256-\(Data("é\n".utf8).base64EncodedString())'"))
        XCTAssertTrue(policy.contains("connect-src 'self'"))
        for page in ["", "<script src=/a.js></script>", "<script>unclosed"] {
            XCTAssertFalse(contentPolicy(page, hash: none).contains("sha256"), page)
        }
    }

    func testThePageSaysWhoseItIs() {
        let meta = { (key: String) in "<head><meta name=\"rustycrew-machine\" content=\"\(key)\" />" }
        let page = "<html><head><title>é</title></head><pre><head></pre>"
        XCTAssertEqual(
            pageOf(machine: "0af9", html: page),
            "<html>\(meta("0af9"))<title>é</title></head><pre><head></pre>"
        )
        XCTAssertEqual(pageOf(machine: "a\">b", html: "<head>"), meta("ab"))
        XCTAssertEqual(pageOf(machine: "a", html: ""), "")
    }

    func testFilesAreServedWithTheirType() throws {
        XCTAssertEqual(try get("/a.js"), PageAnswer(type: "text/javascript", body: Data("js".utf8)))
        XCTAssertEqual(try get("/fonts/%C3%A9.woff2").type, "font/woff2")
        XCTAssertEqual(contentType("a_bg.wasm"), "application/wasm")
        XCTAssertEqual(contentType(""), "application/octet-stream")
    }

    func testEveryOtherAddressIsThePage() throws {
        for path in ["", "/", "/index.html", "/t/thr_1", "/fonts", "/?a=b.c"] {
            let answer = try get(PageAddress.origin + path)
            XCTAssertEqual(answer.status, 200, path)
            XCTAssertEqual(answer.type, "text/html", path)
            XCTAssertNotNil(answer.headers["Content-Security-Policy"])
            XCTAssertTrue(String(decoding: answer.body, as: UTF8.self).contains("content=\"0af\""))
        }
    }

    func testNothingElseIsGiven() throws {
        for path in ["/missing.js", "/../secret.txt", "/fonts/../../secret.txt", "/%2e%2e/secret.txt", "/..%2Fsecret.txt"] {
            let answer = try get(path)
            XCTAssertFalse(String(decoding: answer.body, as: UTF8.self).contains("secret"), path)
            XCTAssertEqual(answer.status, 404, path)
        }
        for address in ["https://app/a.js", "rustycrew-page://other/a.js", "file:///etc/passwd"] {
            XCTAssertEqual(try get(address).status, 403, address)
        }
        XCTAssertEqual(try get("/a.js", method: "POST").status, 403)
    }

    func testAShareIsServedWhileItWaits() throws {
        XCTAssertEqual(try get("/shared/id/0").body, Data("file".utf8))
        XCTAssertEqual(try get("/shared/id/0").headers["Cache-Control"], "no-store")
        for path in ["/shared/id/1", "/shared/id/2", "/shared/id", "/shared/other/0"] {
            XCTAssertEqual(try get(path).status, 404, path)
        }
    }

    func testAnAppWithoutItsPageSaysSo() {
        XCTAssertThrowsError(try PageAssets(folder: folder, hash: { $0 }, open: { _ in nil }))
    }

    func testTheAddressOfAThreadCannotLeaveItsPlace() {
        XCTAssertEqual(PageAddress.of(thread: nil).absoluteString, "rustycrew-page://app/")
        XCTAssertEqual(PageAddress.of(thread: "thr_1").path, "/t/thr_1")
        XCTAssertEqual(PageAddress.of(thread: "../?#é").path, "/t/..?#é")
    }
}
