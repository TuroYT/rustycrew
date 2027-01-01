import UIKit

/// Asks for which machine the text and the files of another app are.
final class ShareController: ColumnController {
    /// How many files are named before they are only counted.
    private static let named = 5
    private static let excerpt = 300

    let share: Share
    private var isGiven = false

    init(_ share: Share) {
        self.share = share
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .formSheet
        // Sweeping it away would leave it open whether the share still waits.
        isModalInPresentation = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        column.add(Draw.title(t("Share with RustyCrew", "Partager avec RustyCrew")))
        act { [weak self] in
            let machines = try await Shell.shared.core().machines()
            self?.show(machines)
        }
    }

    private func show(_ machines: [Machine]) {
        for line in lines { column.add(Draw.text(line), above: 6) }
        for left in share.left { column.add(Draw.note(words(left)), above: 6) }
        if machines.isEmpty {
            column.add(Draw.text(t(
                "This device has no machine yet. Add one, and this is asked again.",
                "Cet appareil n’a pas encore de machine. Ajoutez-en une, et la question reviendra."
            )), above: 20)
            column.add(Draw.button(t("Add a machine", "Ajouter une machine"), .primary) { [weak self] in
                self?.dismiss(animated: true)
            }, above: 12)
        } else {
            column.add(Draw.title(t("Which machine?", "Quelle machine ?")), above: 20)
            for machine in machines {
                // Two machines may have one name.
                let place = Draw.note(machine.addresses.first ?? words(.connect))
                column.add(Row(machine.name, place) { [weak self] in self?.give(machine) }, above: 8)
            }
        }
        column.add(Draw.button(t("Delete it", "Supprimer"), .quiet) { [weak self] in
            guard let self else { return }
            Shell.shared.taken(share.id)
            dismiss(animated: true)
        }, above: 20)
    }

    private var lines: [String] {
        let text = share.text.trimmingCharacters(in: .whitespacesAndNewlines)
        let names = share.files.prefix(Self.named).map(\.name)
        let more = share.files.count - names.count
        let rest = plural(
            more,
            ("and {n} more file", "and {n} more files"),
            ("et {n} fichier de plus", "et {n} fichiers de plus")
        )
        return (text.isEmpty ? [] : [String(text.prefix(Self.excerpt))]) + names + (more > 0 ? [rest] : [])
    }

    /// The page then asks for the thread. Nothing has left the device yet.
    private func give(_ machine: Machine) {
        guard !isGiven else { return }
        isGiven = true
        dismiss(animated: true) { [share] in Shell.shared.give(share, to: machine.id) }
    }
}
