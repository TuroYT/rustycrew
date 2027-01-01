import Foundation

/// The messages between the page and the shell. The object that the page finds is the one of
/// Android, see `crates/web/src/phone/mod.rs`. A web view of Apple passes no bytes, so they cross
/// as base64.
enum Bridge {
    /// The name under which the page reaches the app.
    static let handler = "rustycrew"

    /// Runs before anything of the page.
    static let script = """
    (() => {
      const app = window.webkit.messageHandlers.\(handler);
      const encode = (buffer) => {
        const bytes = new Uint8Array(buffer);
        let text = "";
        for (let at = 0; at < bytes.length; at += 32768) {
          text += String.fromCharCode(...bytes.subarray(at, at + 32768));
        }
        return btoa(text);
      };
      const decode = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0)).buffer;
      const shell = {
        system: "ios",
        onmessage: null,
        postMessage(message) {
          app.postMessage(typeof message === "string" ? { text: message } : { bytes: encode(message) });
        },
        hear(batch) {
          for (const { text, bytes } of batch) {
            const data = bytes === undefined ? text : decode(bytes);
            try {
              shell.onmessage?.(new MessageEvent("message", { data }));
            } catch (error) {
              reportError(error);
            }
          }
        },
      };
      Object.defineProperty(window, "rustycrewShell", { value: shell });
    })();
    """

    /// Gives `batch` to the page, in order.
    static let hear = "rustycrewShell.hear(batch)"
}

/// One message in either direction.
enum Message: Equatable {
    case text(String)
    case bytes(Data)

    /// What the script above posts. Anything else is no message.
    init?(_ body: Any) {
        guard let body = body as? [String: Any] else { return nil }
        if let text = body["text"] as? String {
            self = .text(text)
        } else if let encoded = body["bytes"] as? String, let bytes = Data(base64Encoded: encoded) {
            self = .bytes(bytes)
        } else {
            return nil
        }
    }

    var body: [String: String] {
        switch self {
        case .text(let text): return ["text": text]
        case .bytes(let bytes): return ["bytes": bytes.base64EncodedString()]
        }
    }
}

/// What the page asks of the shell.
enum Wish: Equatable {
    /// Connect, or try again right now.
    case connect
    /// Whether the page has something to close before the screen itself.
    case back(closes: Bool)
    case look(dark: Bool, language: String)
    case machines
    case show(machine: String)
    case lock(on: Bool)
    case paste
    case taken(share: String)

    /// `nil` for what only Android has, and for what a newer page may ask.
    init?(_ text: String) {
        guard let json = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any],
              let type = json["type"] as? String
        else { return nil }
        let id = json["id"] as? String
        switch type {
        case "connect": self = .connect
        case "back": self = .back(closes: json["closes"] as? Bool ?? false)
        case "look":
            self = .look(dark: json["dark"] as? Bool ?? false, language: json["language"] as? String ?? "system")
        case "machines": self = .machines
        case "switch":
            guard let id else { return nil }
            self = .show(machine: id)
        case "lock":
            guard let on = json["on"] as? Bool else { return nil }
            self = .lock(on: on)
        case "paste": self = .paste
        case "taken":
            guard let id else { return nil }
            self = .taken(share: id)
        default: return nil
        }
    }
}

/// A file that the page hands over: the kind of the message, the length of the name as a
/// big-endian `u32`, the name, the bytes. See `crates/web/src/phone/frames.rs`.
struct PageFile: Equatable {
    static let kind: UInt8 = 8
    /// Room for the ending that the system adds to a name that is taken.
    private static let longest = 200

    let name: String
    let bytes: Data

    init?(_ message: Data) {
        guard message.count >= 5, message.first == Self.kind else { return nil }
        let rest = message.dropFirst(5)
        let length = message.dropFirst().prefix(4).reduce(0) { $0 << 8 | Int($1) }
        guard length <= rest.count else { return nil }
        name = Self.safe(String(decoding: rest.prefix(length), as: UTF8.self))
        bytes = Data(rest.dropFirst(length))
    }

    /// The name comes from an agent or another app, and becomes the one of a file here.
    static func safe(_ name: String) -> String {
        let hidden = CharacterSet.controlCharacters.union(.newlines)
        let plain = String(String.UnicodeScalarView(name.unicodeScalars.filter { !hidden.contains($0) }))
        let last = plain.split(whereSeparator: { $0 == "/" || $0 == "\\" || $0 == ":" }).last ?? ""
        var safe = String(last.drop(while: { $0 == "." || $0 == " " }))
        // The end tells the type of the file, so the start goes.
        while safe.utf8.count > longest { safe.removeFirst() }
        safe = safe.trimmingCharacters(in: .whitespaces)
        return safe.isEmpty ? "file" : safe
    }
}

/// For `crates/web/src/phone/`, whose tests read the same words.
enum ToPage {
    static let back = json(["type": "back"])

    static func pasted(_ text: String) -> String { json(["type": "pasted", "text": text]) }

    /// There is no update to offer: this app cannot replace itself.
    static func app(version: String, lock: Bool) -> String {
        json(["type": "app", "version": version, "lock": lock, "update": NSNull(), "step": "idle", "note": ""])
    }

    static func machines(current: String, list: [(id: String, name: String, address: String)]) -> String {
        let list = list.map { ["id": $0.id, "name": $0.name, "address": $0.address] }
        return json(["type": "machines", "current": current, "list": list])
    }

    static func shared(_ share: Share) -> String {
        let files = share.files.map { ["name": $0.name, "mime": $0.mime] }
        return json(["type": "shared", "id": share.id, "text": share.text, "files": files])
    }

    private static func json(_ object: [String: Any]) -> String {
        // Only strings, truth values and lists of them, which cannot fail.
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }
}
