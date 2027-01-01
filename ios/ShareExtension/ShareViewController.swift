import UIKit
import UniformTypeIdentifiers

/// Takes text and files from another app and leaves them where RustyCrew finds them. An extension
/// has no keys and no connection, and iOS does not let it open its app.
final class ShareViewController: UIViewController {
    private let headline = UILabel()
    private let detail = UILabel()
    private let close = UIButton(configuration: .borderedProminent())
    private var filling: ShareBox.Filling?

    override func viewDidLoad() {
        super.viewDidLoad()
        let name = Bundle.main.object(forInfoDictionaryKey: "RustyCrewGroup") as? String ?? ""
        let choice = UserDefaults(suiteName: name)?.string(forKey: "language") ?? "system"
        Language.now = Language.of(choice: choice, system: Locale.preferredLanguages)
        draw()
        let folder = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: name)
        Task { await take(folder) }
    }

    private func draw() {
        view.backgroundColor = .systemBackground
        headline.font = .preferredFont(forTextStyle: .title3)
        detail.font = .preferredFont(forTextStyle: .body)
        detail.textColor = .secondaryLabel
        for label in [headline, detail] {
            label.numberOfLines = 0
            label.textAlignment = .center
            label.adjustsFontForContentSizeCategory = true
        }
        headline.text = t("Copying…", "Copie…")
        close.configuration?.baseBackgroundColor = UIColor(red: 0.961, green: 0.416, blue: 0.173, alpha: 1)
        close.configuration?.baseForegroundColor = UIColor(red: 0.114, green: 0.043, blue: 0.012, alpha: 1)
        close.configuration?.title = t("Cancel", "Annuler")
        close.addAction(UIAction { [weak self] _ in self?.leave() }, for: .primaryActionTriggered)
        let column = UIStackView(arrangedSubviews: [headline, detail, close])
        column.axis = .vertical
        column.spacing = 16
        column.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(column)
        NSLayoutConstraint.activate([
            column.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            column.leadingAnchor.constraint(equalTo: view.layoutMarginsGuide.leadingAnchor, constant: 16),
            column.trailingAnchor.constraint(equalTo: view.layoutMarginsGuide.trailingAnchor, constant: -16),
        ])
    }

    private func leave() {
        filling?.cancel()
        filling = nil
        extensionContext?.completeRequest(returningItems: nil)
    }

    private func take(_ folder: URL?) async {
        do {
            // Missing when the app was signed without its group.
            guard let folder else { throw CocoaError(.fileNoSuchFile) }
            let filling = try ShareBox.Filling(ShareBox(root: folder.appendingPathComponent("shared")))
            self.filling = filling
            for item in extensionContext?.inputItems as? [NSExtensionItem] ?? [] {
                for provider in item.attachments ?? [] { await add(provider, to: filling) }
            }
            // The user has left meanwhile.
            guard self.filling != nil else { return }
            self.filling = nil
            show(try filling.finish())
        } catch {
            filling?.cancel()
            filling = nil
            show(t("That did not work", "Ça n’a pas marché"), t(
                "What was shared could not be copied: \(error.localizedDescription)",
                "Impossible de copier ce qui a été partagé : \(error.localizedDescription)"
            ))
        }
    }

    private func show(_ share: Share) {
        if share.isEmpty {
            let nothing = t(
                "That app shared no text and no file that RustyCrew can read.",
                "Cette application n’a partagé ni texte ni fichier lisible par RustyCrew."
            )
            return show(nothing, share.left.map { words($0) }.joined(separator: "\n"))
        }
        let next = t(
            "It asks there which machine and which thread this is for.",
            "L’application demande alors pour quelle machine et pour quel fil."
        )
        show(
            t("Now open RustyCrew", "Ouvrez maintenant RustyCrew"),
            ([next] + share.left.map { words($0) }).joined(separator: "\n")
        )
    }

    private func show(_ title: String, _ text: String) {
        headline.text = title
        detail.text = text
        close.configuration?.title = "OK"
        UIAccessibility.post(notification: .screenChanged, argument: headline)
    }

    /// A file, or else a link or a text. Files first: a picture often comes with its address.
    private func add(_ provider: NSItemProvider, to filling: ShareBox.Filling) async {
        let types = provider.registeredTypeIdentifiers.compactMap { UTType($0) }
        let isLink = { (type: UTType) in type.conforms(to: .url) && !type.conforms(to: .fileURL) }
        if let type = types.first(where: { $0.conforms(to: .data) && !isLink($0) && !isPlain($0) }) {
            return await addFile(provider, type, to: filling)
        }
        if types.contains(where: { $0.conforms(to: .fileURL) }), let url = await load(provider, .fileURL) as? URL {
            return add(url, to: filling)
        }
        if types.contains(where: isLink), let url = await load(provider, .url) as? URL {
            return filling.add(text: url.absoluteString)
        }
        if let type = types.first(where: isPlain) {
            switch await load(provider, type) {
            case let text as String: filling.add(text: text)
            // A file of text, such as a log, comes as its address.
            case let url as URL: add(url, to: filling)
            case let data as Data: filling.add(text: String(decoding: data, as: UTF8.self))
            default: break
            }
        }
    }

    private func isPlain(_ type: UTType) -> Bool { type.conforms(to: .plainText) }

    private func load(_ provider: NSItemProvider, _ type: UTType) async -> Any? {
        await withCheckedContinuation { answer in
            provider.loadItem(forTypeIdentifier: type.identifier) { item, _ in answer.resume(returning: item) }
        }
    }

    private func add(_ url: URL, to filling: ShareBox.Filling) {
        let isOpen = url.startAccessingSecurityScopedResource()
        defer { if isOpen { url.stopAccessingSecurityScopedResource() } }
        let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType
        filling.add(url, name: url.lastPathComponent, mime: mime ?? "application/octet-stream")
    }

    /// The file is only there while the answer runs, so it is copied right then.
    private func addFile(_ provider: NSItemProvider, _ type: UTType, to filling: ShareBox.Filling) async {
        await withCheckedContinuation { (answer: CheckedContinuation<Void, Never>) in
            _ = provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { file, _ in
                let ending = file.flatMap { UTType(filenameExtension: $0.pathExtension) }
                let mime = ending?.preferredMIMEType ?? type.preferredMIMEType ?? "application/octet-stream"
                let suggested = provider.suggestedName ?? "file"
                // The suggestion often lacks the ending.
                let name = file?.lastPathComponent ?? suggested
                DispatchQueue.main.sync { filling.add(file, name: name, mime: mime) }
                answer.resume()
            }
        }
    }
}
