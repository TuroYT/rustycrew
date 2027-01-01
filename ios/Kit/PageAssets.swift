import Foundation

/// The page's origin. Web views let an app answer only for a scheme of its own, never for https.
enum PageAddress {
    static let scheme = "rustycrew-page"
    static let host = "app"
    static let origin = "\(scheme)://\(host)"

    static func isPage(_ url: URL) -> Bool {
        url.scheme == scheme && url.host == host
    }

    /// Where the page shows a thread, or its start.
    static func of(thread: String?) -> URL {
        var parts = URLComponents()
        parts.scheme = scheme
        parts.host = host
        parts.path = thread.map { "/t/" + $0.replacingOccurrences(of: "/", with: "") } ?? "/"
        return parts.url ?? URL(string: origin + "/")!
    }
}

/// What the page gets for one request.
struct PageAnswer: Equatable {
    var status = 200
    var type = "text/plain"
    var headers: [String: String] = [:]
    var body = Data()

    static func refusal(_ status: Int) -> PageAnswer { PageAnswer(status: status) }
}

/// The web client that the app carries, with the headers that its own server gives it.
final class PageAssets {
    private static let shared = "shared/"

    private let folder: URL
    private let html: String
    private let policy: String
    /// The file at `id/position`, only of the share that waits.
    private let open: (String) -> URL?

    /// Fails when the app was built without its page. `hash` is SHA-256.
    init(folder: URL, hash: (Data) -> Data, open: @escaping (String) -> URL?) throws {
        self.folder = folder
        self.open = open
        html = try String(contentsOf: folder.appendingPathComponent("index.html"), encoding: .utf8)
        policy = contentPolicy(html, hash: hash)
    }

    /// Every request of the page ends here. `machine` is the key of the one to show.
    func answer(method: String, url: URL, machine: String) -> PageAnswer {
        guard method == "GET", PageAddress.isPage(url) else { return .refusal(403) }
        let name = String(url.path.drop(while: { $0 == "/" }))
        if name.hasPrefix(Self.shared) {
            guard let file = open(String(name.dropFirst(Self.shared.count))), let bytes = read(file) else {
                return .refusal(404)
            }
            return PageAnswer(type: "application/octet-stream", headers: ["Cache-Control": "no-store"], body: bytes)
        }
        let parts = name.split(separator: "/", omittingEmptySubsequences: false)
        if !name.isEmpty, name != "index.html" {
            if !parts.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }),
               let bytes = read(folder.appendingPathComponent(name))
            {
                return PageAnswer(type: contentType(name), body: bytes)
            }
            // The client owns every other address, except those that look like a missing file.
            if parts.last?.contains(".") == true { return .refusal(404) }
        }
        return PageAnswer(
            type: "text/html",
            headers: ["Content-Security-Policy": policy, "Cache-Control": "no-cache"],
            body: Data(pageOf(machine: machine, html: html).utf8)
        )
    }

    private func read(_ file: URL) -> Data? {
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: file.path, isDirectory: &isFolder), !isFolder.boolValue else {
            return nil
        }
        return try? Data(contentsOf: file, options: .mappedIfSafe)
    }
}

/// Tells the page whose it is before it reads what it kept: every machine has the same origin.
/// The key is hexadecimal, and anything else is left out.
func pageOf(machine: String, html: String) -> String {
    let key = machine.filter { "0123456789abcdef".contains($0) }
    guard let head = html.range(of: "<head>") else { return html }
    let meta = "<head><meta name=\"rustycrew-machine\" content=\"\(key)\" />"
    return html.replacingCharacters(in: head, with: meta)
}

func contentType(_ name: String) -> String {
    switch name.split(separator: ".").last {
    case "js": return "text/javascript"
    case "wasm": return "application/wasm"
    case "css": return "text/css"
    case "json": return "application/json"
    case "woff2": return "font/woff2"
    case "svg": return "image/svg+xml"
    case "png": return "image/png"
    default: return "application/octet-stream"
    }
}

/// The one of `crates/assets`: the page runs its own scripts, and nothing else.
func contentPolicy(_ html: String, hash: (Data) -> Data) -> String {
    // The pattern is fixed and the tests run it.
    let inline = try! NSRegularExpression(
        pattern: "<script(?![^>]*\\ssrc[\\s=])[^>]*>(.*?)</script",
        options: [.dotMatchesLineSeparators]
    )
    let hashes = inline.matches(in: html, range: NSRange(html.startIndex..., in: html)).compactMap { found in
        Range(found.range(at: 1), in: html).map { script in
            " 'sha256-\(hash(Data(html[script].utf8)).base64EncodedString())'"
        }
    }
    // By name too, should a web view not count a scheme of its own as `'self'`.
    let own = "'self' \(PageAddress.origin)"
    return "default-src 'none'; script-src \(own) 'wasm-unsafe-eval'\(hashes.joined()); "
        + "style-src \(own) 'unsafe-inline'; img-src \(own) data: blob:; media-src \(own) blob:; font-src \(own); "
        + "connect-src \(own); manifest-src \(own); worker-src \(own); "
        + "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
}
