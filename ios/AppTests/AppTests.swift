import CoreImage
import CryptoKit
import WebKit
import XCTest
@testable import RustyCrew

/// What only a device or its simulator can tell. The rules are tested in `KitTests`.
@MainActor
final class AppTests: XCTestCase {
    private final class Host: PageHost {
        var heard: [Message] = []
        var left: ((URL) -> Void)?
        var arrived: ((Message) -> Void)?

        func heard(_ message: Message) {
            heard.append(message)
            arrived?(message)
        }

        func openOutside(_ url: URL) { left?(url) }
        func moved(_ url: URL) {}
        func gone() { XCTFail("the page crashed") }
    }

    private func page(_ host: Host) throws -> PageView {
        let answer = try Shell.shared.pageAssets { "0af" }
        let page = PageView(host: host, answer: answer)
        page.web.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
        // A web view that is in no window may be put to sleep.
        try XCTUnwrap(Shell.shared.stack?.view.window).addSubview(page.web)
        return page
    }

    private func run(_ page: PageView, _ script: String) async throws -> Any? {
        try await page.web.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page)
    }

    func testThePageStartsAndAsksToConnect() async throws {
        let host = Host()
        let page = try page(host)
        defer { page.web.removeFromSuperview() }
        let connects = expectation(description: "the page asks to connect")
        connects.assertForOverFulfill = false
        host.arrived = { if $0 == .text(#"{"type":"connect"}"#) { connects.fulfill() } }
        page.load(PageAddress.of(thread: nil))
        await fulfillment(of: [connects], timeout: 60)
        // Needed for the microphone and for the clipboard.
        let isSecure = try await run(page, "return window.isSecureContext && !!navigator.mediaDevices") as? Bool
        XCTAssertEqual(isSecure, true)
        let key = try await run(page, "return document.querySelector('meta[name=rustycrew-machine]').content")
        XCTAssertEqual(key as? String, "0af")
    }

    func testBytesCrossTheBridgeBothWays() async throws {
        let host = Host()
        let page = try page(host)
        defer { page.web.removeFromSuperview() }
        let ready = expectation(description: "the page is there")
        ready.assertForOverFulfill = false
        host.arrived = { _ in ready.fulfill() }
        page.load(PageAddress.of(thread: nil))
        await fulfillment(of: [ready], timeout: 60)
        // In the place of the client, which would not send these back.
        _ = try await run(page, "rustycrewShell.onmessage = (event) => rustycrewShell.postMessage(event.data)")
        let sent: [Message] = [.bytes(Data([0, 255, 10])), .text("é\u{2028}\""), .bytes(Data(count: 3_000_000)), .text("")]
        let back = expectation(description: "all came back")
        host.heard = []
        // The client may still say something of its own.
        host.arrived = { _ in if host.heard.filter(sent.contains).count == sent.count { back.fulfill() } }
        for message in sent { page.post(message) }
        await fulfillment(of: [back], timeout: 30)
        XCTAssertEqual(host.heard.filter(sent.contains), sent)
    }

    func testALinkOpensOutsideAndThePageStays() async throws {
        let host = Host()
        let page = try page(host)
        defer { page.web.removeFromSuperview() }
        let ready = expectation(description: "the page is there")
        ready.assertForOverFulfill = false
        host.arrived = { _ in ready.fulfill() }
        page.load(PageAddress.of(thread: "thr_1"))
        await fulfillment(of: [ready], timeout: 60)
        let leaves = expectation(description: "the link leaves the page")
        host.left = { url in
            XCTAssertEqual(url.absoluteString, "https://example.invalid/a")
            leaves.fulfill()
        }
        // After the answer, which would otherwise be lost with the page.
        _ = try await run(page, "setTimeout(() => { location.href = 'https://example.invalid/a' })")
        await fulfillment(of: [leaves], timeout: 30)
        XCTAssertEqual(page.web.url?.host, PageAddress.host)
    }

    func testAQrCodeIsReadAlsoInTheNegative() throws {
        let link = "http://192.168.1.4:4577/pair#code=7K2M-9QXD-0HTR"
        let filter = try XCTUnwrap(CIFilter(name: "CIQRCodeGenerator", parameters: ["inputMessage": Data(link.utf8)]))
        let small = try XCTUnwrap(filter.outputImage)
        let code = small.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        let edge = code.extent.insetBy(dx: -60, dy: -60)
        let light = code.composited(over: CIImage(color: .white).cropped(to: edge))
        XCTAssertEqual(QrReader().read(light), link)
        XCTAssertEqual(QrReader().read(light.applyingFilter("CIColorInvert")), link)
        XCTAssertNil(QrReader().read(CIImage(color: .white).cropped(to: edge)))
    }

    func testAKeySignsUntilItIsDeleted() throws {
        let keys = PhoneKeys()
        let alias = UUID().uuidString
        let key = try P256.Signing.PublicKey(x963Representation: keys.create(alias: alias))
        let message = Data("é".utf8)
        let signature = try P256.Signing.ECDSASignature(derRepresentation: keys.sign(alias: alias, message: message))
        XCTAssertTrue(key.isValidSignature(signature, for: message))
        try keys.delete(alias: alias)
        try keys.delete(alias: alias)
        XCTAssertThrowsError(try keys.sign(alias: alias, message: message))
    }

    func testFontsAreInTheApp() {
        XCTAssertEqual(Look.sans(16).familyName.hasPrefix("Atkinson"), true)
        XCTAssertEqual(Look.mono(14).familyName.hasPrefix("Atkinson"), true)
    }

    func testTheExtensionKnowsTheLimitsOfTheCore() {
        XCTAssertEqual(shareLimits().files, UInt32(ShareBox.mostFiles))
        XCTAssertEqual(shareLimits().bytes, ShareBox.mostBytes)
    }

    func testTheGroupIsThere() {
        let name = Bundle.main.object(forInfoDictionaryKey: "RustyCrewGroup") as? String ?? ""
        XCTAssertNotNil(FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: name), name)
    }

    func testTheCoreStartsWithoutAMachine() async throws {
        let machines = try await Shell.shared.core().machines()
        XCTAssertEqual(machines.count, 0)
    }
}
