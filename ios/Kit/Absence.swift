import Foundation

/// How long the app was out of sight. Choosing a file or a short look at another app does not
/// cost another Face ID.
struct Absence {
    /// In seconds.
    let most: TimeInterval
    private var since: TimeInterval?

    init(most: TimeInterval) { self.most = most }

    /// `now` is from a clock that goes on while the device sleeps and that nobody can set.
    mutating func begin(now: TimeInterval) {
        if since == nil { since = now }
    }

    /// Whether it was too long.
    mutating func end(now: TimeInterval) -> Bool {
        defer { since = nil }
        guard let since else { return false }
        return now - since >= most
    }
}
