import UIKit

extension UIViewController {
    /// Asks and waits. Any other way out than `yes` is a no.
    func ask(_ title: String, _ message: String, yes: String) async -> Bool {
        await alert(title, message, yes: yes, no: t("Cancel", "Annuler"), code: false) != nil
    }

    /// Asks for a pairing code. `nil` is a no.
    func askForCode(_ title: String, _ message: String, yes: String) async -> String? {
        await alert(title, message, yes: yes, no: t("Cancel", "Annuler"), code: true)
    }

    func say(_ title: String, _ message: String) async {
        _ = await alert(title, message, yes: okay, no: nil, code: false)
    }

    private func alert(_ title: String, _ message: String, yes: String, no: String?, code: Bool) async -> String? {
        guard let front = await front() else { return nil }
        return await withCheckedContinuation { answer in
            let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
            if code { alert.addTextField { Draw.code($0) } }
            if let no { alert.addAction(UIAlertAction(title: no, style: .cancel) { _ in answer.resume(returning: nil) }) }
            let accept = UIAlertAction(title: yes, style: .default) { [weak alert] _ in
                answer.resume(returning: alert?.textFields?.first?.text ?? "")
            }
            alert.addAction(accept)
            alert.preferredAction = accept
            front.present(alert, animated: true)
        }
    }

    /// The screen over all others, once none of them comes or goes: iOS drops what is presented
    /// over one that does.
    private func front() async -> UIViewController? {
        for _ in 0..<100 {
            guard var front = view.window?.rootViewController ?? Shell.shared.stack else { return nil }
            while let next = front.presentedViewController { front = next }
            if front.viewIfLoaded?.window != nil, !front.isBeingPresented, !front.isBeingDismissed { return front }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        return nil
    }

    /// Runs a call of the core, and says what goes wrong there.
    func act(_ call: @escaping @MainActor () async throws -> Void) {
        Task {
            do {
                try await call()
            } catch {
                await say(failed, words(error))
            }
        }
    }

    /// A word that needs no answer, over the screen for a moment.
    func mention(_ text: String) {
        guard let window = view.window else { return }
        let label = Draw.text(text, size: 14)
        label.textAlignment = .center
        let card = UIView()
        Draw.frame(card)
        label.translatesAutoresizingMaskIntoConstraints = false
        card.translatesAutoresizingMaskIntoConstraints = false
        card.isUserInteractionEnabled = false
        card.addSubview(label)
        window.addSubview(card)
        NSLayoutConstraint.activate([
            label.topAnchor.constraint(equalTo: card.topAnchor, constant: 12),
            label.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -12),
            label.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 16),
            label.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -16),
            card.centerXAnchor.constraint(equalTo: window.centerXAnchor),
            card.bottomAnchor.constraint(equalTo: window.safeAreaLayoutGuide.bottomAnchor, constant: -24),
            card.widthAnchor.constraint(lessThanOrEqualTo: window.widthAnchor, constant: -32),
        ])
        UIAccessibility.post(notification: .announcement, argument: text)
        Task {
            try? await Task.sleep(nanoseconds: 3_500_000_000)
            card.removeFromSuperview()
        }
    }

    /// Opens an address in the app that the system has for it.
    func openOutside(_ url: URL) {
        let refuse = { [weak self] in
            self?.mention(t(
                "No app on this device opens \(url.scheme ?? "") links.",
                "Aucune application de cet appareil n’ouvre les liens \(url.scheme ?? "")."
            ))
        }
        guard ["http", "https", "mailto"].contains(url.scheme?.lowercased()) else {
            refuse()
            return
        }
        UIApplication.shared.open(url) { isOpen in
            if !isOpen { refuse() }
        }
    }
}

/// A scrolling column that stays clear of the bars and the keyboard, and as wide as is read well.
class ColumnController: UIViewController, UITextFieldDelegate {
    let column = Draw.column()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Look.page
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = true
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        column.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        scroll.addSubview(column)
        let content = scroll.contentLayoutGuide
        let wide = column.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -40)
        wide.priority = .defaultHigh
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            // Without a keyboard, this is the bottom of the safe area.
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            column.topAnchor.constraint(equalTo: content.topAnchor, constant: 24),
            column.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -24),
            column.centerXAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerXAnchor),
            content.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
            wide,
            column.widthAnchor.constraint(lessThanOrEqualToConstant: 560),
        ])
    }

    /// The fields in the order of the return key. The last one goes on with `submit`.
    var fields: [UITextField] = [] {
        didSet {
            for field in fields {
                field.delegate = self
                field.returnKeyType = field === fields.last ? .go : .next
            }
        }
    }

    func submit() {}

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
        if let at = fields.firstIndex(of: field), at + 1 < fields.count {
            fields[at + 1].becomeFirstResponder()
        } else {
            submit()
        }
        return false
    }

    func add(_ label: String, _ field: UITextField, to column: UIStackView) {
        field.accessibilityLabel = label
        let name = Draw.text(label, size: 14)
        name.isAccessibilityElement = false
        column.add(name, above: 16)
        column.add(field, above: 6)
    }

    /// Whether every field is filled in. Says what the first empty one is for.
    func check(_ wanted: [(UITextField, String)]) -> Bool {
        let isEmpty = { (field: UITextField) in
            (field.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
        guard let (field, words) = wanted.first(where: { isEmpty($0.0) }) else { return true }
        act { [weak self] in
            await self?.say(failed, words)
            field.becomeFirstResponder()
        }
        return false
    }
}
