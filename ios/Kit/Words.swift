import Foundation

/// A text in both languages, written where it is shown, as in the Rust crates.
enum Language: String {
    case english = "en"
    case french = "fr"

    /// The one of every text from now on. Only changed on the main thread.
    nonisolated(unsafe) static var now = Language.english

    /// `choice` is what the preferences of the page say: `system`, `english` or `french`.
    /// `system` are the languages of the device, the preferred one first.
    static func of(choice: String, system: [String]) -> Language {
        switch choice {
        case "english": return .english
        case "french": return .french
        default:
            let first = system.first?.split(whereSeparator: { $0 == "-" || $0 == "_" }).first
            return first?.lowercased() == "fr" ? .french : .english
        }
    }
}

func t(_ english: String, _ french: String) -> String {
    Language.now == .french ? french : english
}

/// French counts zero as one.
func plural(_ count: Int, _ english: (one: String, many: String), _ french: (one: String, many: String)) -> String {
    let words = Language.now == .french
        ? (count < 2 ? french.one : french.many)
        : (count == 1 ? english.one : english.many)
    return words.replacingOccurrences(of: "{n}", with: String(count))
}
