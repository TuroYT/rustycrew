import Foundation

/// What another app shared.
struct Share: Codable, Equatable {
    struct File: Codable, Equatable {
        let name: String
        let mime: String
    }

    enum LeftOut: Codable, Equatable {
        case tooLarge(name: String)
        case unreadable(name: String)
        case tooMany(count: Int)
    }

    let id: String
    var text = ""
    var files: [File] = []
    var left: [LeftOut] = []

    var isEmpty: Bool { text.isEmpty && files.isEmpty }
}

/// The folder where the share extension leaves things and the app finds them. Each share is a
/// folder: `share.json`, and the files under their position.
struct ShareBox {
    /// Those of `share_limits` in the core, which the extension does not carry. A test of the app
    /// compares them.
    static let mostFiles = 20
    static let mostBytes: UInt64 = 20 * 1024 * 1024
    /// What nobody came for.
    static let longest: TimeInterval = 24 * 60 * 60
    private static let list = "share.json"
    private static let unfinished = ".part"

    let root: URL
    private var files: FileManager { .default }

    init(root: URL) { self.root = root }

    /// Shares that are whole, the oldest first.
    func waiting() -> [Share] {
        let folders = (try? files.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
        return folders
            .filter { $0.pathExtension.isEmpty }
            .sorted { (age($0), $0.path) < (age($1), $1.path) }
            .compactMap { folder in
                guard let data = try? Data(contentsOf: folder.appendingPathComponent(Self.list)),
                      let share = try? JSONDecoder().decode(Share.self, from: data),
                      share.id == folder.lastPathComponent
                else { return nil }
                return share
            }
    }

    /// The file at `id/position` of `share`, and of no other.
    func file(_ path: String, of share: Share) -> URL? {
        guard let at = position(path, id: share.id, files: share.files.count) else { return nil }
        return root.appendingPathComponent(share.id).appendingPathComponent(String(at))
    }

    func drop(_ id: String) {
        guard UUID(uuidString: id) != nil else { return }
        try? files.removeItem(at: root.appendingPathComponent(id))
    }

    /// Deletes what was never taken or never finished.
    func tidy(now: Date = Date()) {
        let folders = (try? files.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
        for folder in folders where now.timeIntervalSince(age(folder)) > Self.longest {
            try? files.removeItem(at: folder)
        }
    }

    private func age(_ folder: URL) -> Date {
        let about = try? files.attributesOfItem(atPath: folder.path)
        return about?[.modificationDate] as? Date ?? .distantPast
    }

    /// One share on its way into the box. Nobody sees it before `finish`.
    final class Filling {
        private(set) var share: Share
        private let box: ShareBox
        private let folder: URL
        private let mostBytes: UInt64
        private var surplus = 0

        init(_ box: ShareBox, mostBytes: UInt64 = ShareBox.mostBytes) throws {
            share = Share(id: UUID().uuidString.lowercased())
            self.box = box
            self.mostBytes = mostBytes
            folder = box.root.appendingPathComponent(share.id + ShareBox.unfinished)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        }

        /// Copies the file, whose owner may take it away right after. `nil` is one that could not
        /// be had.
        func add(_ file: URL?, name: String, mime: String) {
            let name = PageFile.safe(name)
            if share.files.count == ShareBox.mostFiles {
                surplus += 1
                return
            }
            let target = folder.appendingPathComponent(String(share.files.count))
            do {
                guard let file else { throw CocoaError(.fileNoSuchFile) }
                // Through links, as the copy must be the file and not a way to it.
                let source = file.resolvingSymlinksInPath()
                let about = try FileManager.default.attributesOfItem(atPath: source.path)
                guard about[.type] as? FileAttributeType == .typeRegular else { throw CocoaError(.fileReadUnknown) }
                try FileManager.default.copyItem(at: source, to: target)
                // Of the copy: the file may have grown since.
                let size = try FileManager.default.attributesOfItem(atPath: target.path)[.size] as? NSNumber
                if size?.uint64Value ?? .max > mostBytes {
                    try FileManager.default.removeItem(at: target)
                    share.left.append(.tooLarge(name: name))
                    return
                }
                share.files.append(Share.File(name: name, mime: mime))
            } catch {
                try? FileManager.default.removeItem(at: target)
                share.left.append(.unreadable(name: name))
            }
        }

        func add(text: String) {
            share.text = sharedText(share.text, text)
        }

        /// Puts it in the box whole. An empty one stays out.
        func finish() throws -> Share {
            if surplus > 0 { share.left.append(.tooMany(count: surplus)) }
            guard !share.isEmpty else {
                cancel()
                return share
            }
            try JSONEncoder().encode(share).write(to: folder.appendingPathComponent(ShareBox.list))
            try FileManager.default.moveItem(at: folder, to: box.root.appendingPathComponent(share.id))
            return share
        }

        func cancel() {
            try? FileManager.default.removeItem(at: folder)
        }
    }
}

/// A title often comes with a link, and is sometimes the start of the text already.
func sharedText(_ first: String, _ second: String) -> String {
    let isBlank = { (text: String) in text.allSatisfy(\.isWhitespace) }
    if isBlank(first) || second.hasPrefix(first) { return second }
    if isBlank(second) { return first }
    return first + "\n" + second
}

func position(_ path: String, id: String, files: Int) -> Int? {
    guard path.hasPrefix(id + "/") else { return nil }
    let rest = path.dropFirst(id.count + 1)
    guard let at = Int(rest), String(at) == rest, (0..<files).contains(at) else { return nil }
    return at
}

/// What did not come along, in words.
func words(_ left: Share.LeftOut) -> String {
    switch left {
    case .tooLarge(let name):
        return t("\(name) is larger than 20 MB and was left out.", "\(name) dépasse 20 Mo et a été laissé de côté.")
    case .unreadable(let name):
        return t("\(name) could not be read and was left out.", "\(name) est illisible et a été laissé de côté.")
    case .tooMany(let count):
        return plural(
            count,
            ("A message holds 20 files, so {n} was left out.", "A message holds 20 files, so {n} were left out."),
            (
                "Un message contient 20 fichiers : {n} a été laissé de côté.",
                "Un message contient 20 fichiers : {n} ont été laissés de côté."
            )
        )
    }
}
