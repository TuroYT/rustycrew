import Network
import UIKit

/// What is known of the Connect server. `machines` is missing until it has answered.
private struct Behind: Equatable {
    var account: ConnectAccount?
    var machines: [ConnectMachine]?
    var problem: String?
}

/// The approved machines, those of the Connect server, and the way to add one.
final class MachinesController: ColumnController {
    private var shell: Shell { .shared }

    private let heading = Draw.title("Machines")
    private let list = Draw.column(spacing: 8)
    private let connectList = Draw.column()
    private let form = Draw.column()

    private let address = Draw.field("192.168.1.4:4577")
    private let code = Draw.codeField()
    private var scan: UIButton?
    private var pair: UIButton?

    /// The approved machines, each with the line that says where it is.
    private var rows: [(machine: Machine, place: UILabel)] = []
    private var connect = Behind()
    private var drawnIn = Language.now

    /// Looking where the machines answer.
    private var looking: Task<Void, Never>?
    /// Listening to the Connect server.
    private var following: Task<Void, Never>?
    private var network: NWPathMonitor?
    private var isPairing = false

    override func viewDidLoad() {
        super.viewDidLoad()
        column.add(heading)
        column.add(list, above: 8)
        column.add(connectList)
        column.add(form)
        draw()
        let center = NotificationCenter.default
        let scene = (UIScene.willEnterForegroundNotification, UIScene.didEnterBackgroundNotification)
        center.addObserver(self, selector: #selector(start), name: scene.0, object: nil)
        center.addObserver(self, selector: #selector(stop), name: scene.1, object: nil)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        // The preferences of the page may have changed it.
        if drawnIn != Language.now { draw() }
        start()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        stop()
    }

    @objc private func start() {
        // Coming back to the app does not bring this screen to the front.
        guard navigationController?.topViewController === self else { return }
        act { [weak self] in
            let machines = try await Shell.shared.core().machines()
            self?.show(machines)
        }
        network?.cancel()
        let network = NWPathMonitor()
        self.network = network
        // Called once at the start too, for the network that is there.
        network.pathUpdateHandler = { [weak self] path in
            guard path.status == .satisfied else { return }
            DispatchQueue.main.async { [weak self] in
                self?.follow()
                self?.look()
            }
        }
        network.start(queue: .main)
        follow()
    }

    @objc private func stop() {
        network?.cancel()
        network = nil
        looking?.cancel()
        following?.cancel()
    }

    /// At the start, the app goes on where it was. The list is behind it.
    func openLast() {
        guard let last = shell.lastMachine else { return }
        act {
            let machines = try await Shell.shared.core().machines()
            guard let stack = Shell.shared.stack, stack.page == nil else { return }
            if machines.contains(where: { $0.id == last }) { stack.open(last) }
        }
    }

    private func draw() {
        drawnIn = Language.now
        let typed = (address.text, code.text)
        form.clear()
        buildForm()
        (address.text, code.text) = typed
        if !connectList.arrangedSubviews.isEmpty {
            connectList.clear()
            showConnect(connect)
        }
        show(rows.map(\.machine))
    }

    private func buildForm() {
        form.add(Draw.title(t("Add a machine", "Ajouter une machine")), above: 0)
        form.add(Draw.note(t(
            "Run this on the computer where RustyCrew is installed, then scan the code it shows. You can also paste its link, or type the address and the code here.",
            "Lancez cette commande sur l’ordinateur où RustyCrew est installé, puis scannez le code affiché. Vous pouvez aussi coller son lien, ou saisir ici l’adresse et le code."
        )), above: 12)
        form.add(command(), above: 12)
        let scan = Draw.button(t("Scan a code", "Scanner un code"), .primary) { [weak self] in self?.openScanner() }
        form.add(scan, above: 16)
        self.scan = scan
        let paste = Draw.button(t("Paste a link", "Coller un lien"), .outline) { [weak self] in self?.pasteLink() }
        form.add(paste, above: 12)
        address.keyboardType = .URL
        add(t("Address", "Adresse"), address, to: form)
        add(t("Pairing code", "Code d’association"), code, to: form)
        fields = [address, code]
        let pair = Draw.button(pairWord, .outline) { [weak self] in self?.submit() }
        form.add(pair, above: 16)
        self.pair = pair
        form.isLayoutMarginsRelativeArrangement = true
        form.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 28, leading: 0, bottom: 0, trailing: 0)
    }

    private var pairWord: String { t("Pair", "Associer") }

    private func command() -> UIView {
        let text = Draw.text("rustycrew pair", size: 14)
        text.font = Look.mono(14)
        let card = UIView()
        Draw.frame(card)
        let inside = Draw.column([text])
        inside.isLayoutMarginsRelativeArrangement = true
        inside.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 10, leading: 12, bottom: 10, trailing: 12)
        card.fill(inside)
        return card
    }

    // The machines

    private func show(_ machines: [Machine]) {
        heading.isHidden = machines.isEmpty
        list.isHidden = machines.isEmpty
        list.clear()
        rows = machines.map { machine in
            let place = Draw.note(t("Looking for it…", "Recherche…"))
            list.add(row(machine, place))
            return (machine, place)
        }
        look()
    }

    private func row(_ machine: Machine, _ place: UILabel) -> UIView {
        let open = Row(machine.name, place) { Shell.shared.stack?.open(machine.id) }
        let forget = Draw.button(t("Forget", "Oublier"), .quiet) { [weak self] in self?.askToForget(machine) }
        forget.accessibilityLabel = forgetQuestion(machine)
        forget.setContentHuggingPriority(.required, for: .horizontal)
        forget.setContentCompressionResistancePriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [open, forget])
        row.spacing = 8
        return row
    }

    /// Says where each machine answers now, or that it does not.
    private func look() {
        looking?.cancel()
        let rows = rows
        looking = Task { [weak self] in
            await withTaskGroup(of: Void.self) { group in
                for (machine, place) in rows {
                    group.addTask { @MainActor in
                        guard let words = await self?.whereabouts(machine), !Task.isCancelled else { return }
                        place.text = words
                    }
                }
            }
        }
    }

    private func whereabouts(_ machine: Machine) async -> String {
        let silent = t("Does not answer", "Ne répond pas")
        do {
            let route = try await shell.core().route(machine: machine.id)
            return route.kind == .connect ? words(route.kind) : "\(words(route.kind)), \(route.address)"
        } catch let error as CoreError {
            switch error {
            case .Unreachable, .Offline, .ConnectUnreachable, .SignedOut:
                let behind = connect.machines?.first { $0.approved == machine.id }
                return behind.map { $0.online ? silent : offline($0) } ?? silent
            case .NotConnect where connect.problem != nil:
                // Said once, below, and not for every machine.
                return silent
            default:
                return words(error)
            }
        } catch {
            return error.localizedDescription
        }
    }

    private func offline(_ machine: ConnectMachine) -> String {
        guard let seen = machine.lastSeenAt else { return t("Not online yet", "Pas encore en ligne") }
        let date = Date(timeIntervalSince1970: TimeInterval(seen) / 1000)
        // Also when the clock of the device is behind the one of the server.
        if -date.timeIntervalSinceNow < 60 {
            return t("Offline, last seen a moment ago", "Hors ligne, vue il y a un instant")
        }
        let format = RelativeDateTimeFormatter()
        format.locale = Locale(identifier: Language.now.rawValue)
        let ago = format.localizedString(for: date, relativeTo: Date())
        return t("Offline, last seen \(ago)", "Hors ligne, vue pour la dernière fois \(ago)")
    }

    private func forgetQuestion(_ machine: Machine) -> String {
        t("Forget \(machine.name)?", "Oublier \(machine.name) ?")
    }

    private func askToForget(_ machine: Machine) {
        act { [weak self] in
            guard let self else { return }
            let warning = t(
                "This device loses its access and the key for it. To use the machine again, pair with a new code.",
                "Cet appareil perd son accès et la clé qui va avec. Pour réutiliser la machine, associez-la avec un nouveau code."
            )
            guard await ask(forgetQuestion(machine), warning, yes: t("Forget", "Oublier")) else { return }
            let core = try await shell.core()
            let forgotten = try await core.forget(machine: machine.id)
            show(await core.machines())
            follow()
            if forgotten == .onlyHere {
                await say(t("The machine did not answer", "La machine n’a pas répondu"), t(
                    "The key is gone from this device, but \(machine.name) still lists it. Remove it there in Settings, Sharing & access.",
                    "La clé a été effacée de cet appareil, mais \(machine.name) le liste toujours. Supprimez-le sur la machine, dans Réglages, Partage et accès."
                ))
            }
        }
    }

    // The Connect server

    /// Shows the machines there and what changes, until the screen goes.
    private func follow() {
        following?.cancel()
        following = Task { [weak self] in
            var tag = ""
            while !Task.isCancelled {
                guard let core = try? await Shell.shared.core() else { return }
                let account = await core.connectAccount()
                if Task.isCancelled { return }
                guard let account, account.signedIn else {
                    self?.showConnect(Behind(account: account))
                    return
                }
                if self?.connect.account != account { self?.showConnect(Behind(account: account)) }
                do {
                    let next = try await core.connectMachines(known: tag)
                    if Task.isCancelled { return }
                    tag = next.tag
                    self?.showConnect(Behind(account: account, machines: next.machines))
                } catch CoreError.SignedOut {
                    // The next round says that the session has ended.
                    continue
                } catch {
                    guard !Task.isCancelled, let self else { return }
                    tag = ""
                    var next = connect
                    next.problem = words(error, addresses: [account.address])
                    showConnect(next)
                    try? await Task.sleep(nanoseconds: 5_000_000_000)
                }
            }
        }
    }

    private func showConnect(_ next: Behind) {
        if next == connect, !connectList.arrangedSubviews.isEmpty { return }
        let isNews = next.machines != connect.machines || (next.problem == nil) != (connect.problem == nil)
        connect = next
        connectList.clear()
        connectList.isLayoutMarginsRelativeArrangement = true
        connectList.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 28, leading: 0, bottom: 0, trailing: 0)
        connectList.add(Draw.title("Connect"))
        if let account = next.account, account.signedIn {
            show(account, next)
        } else if let account = next.account, account.ended {
            connectList.add(Draw.note(t(
                "Your session at \(account.address) has ended. Your machines keep their approvals.",
                "Votre session sur \(account.address) est terminée. Vos machines gardent leurs autorisations."
            )), above: 12)
            let again = t("Sign in again", "Se reconnecter")
            connectList.add(Draw.button(again, .primary) { [weak self] in self?.signIn(account.address) }, above: 12)
        } else {
            connectList.add(Draw.note(connectAbout), above: 12)
            let signIn = t("Sign in to a server", "Se connecter à un serveur")
            let address = next.account?.address ?? ""
            connectList.add(Draw.button(signIn, .outline) { [weak self] in self?.signIn(address) }, above: 12)
        }
        if isNews { look() }
    }

    private func show(_ account: ConnectAccount, _ behind: Behind) {
        connectList.add(Draw.note(signedInAs(account)), above: 12)
        if let problem = behind.problem { connectList.add(Draw.note(problem), above: 8) }
        let others = behind.machines?.filter { $0.approved == nil } ?? []
        if !others.isEmpty {
            connectList.add(Draw.note(t(
                "These machines have not approved this device yet:",
                "Ces machines n’ont pas encore autorisé cet appareil :"
            )), above: 12)
        }
        for machine in others {
            let place = Draw.note(
                machine.online
                    ? t("Online, not paired with this device", "En ligne, non associée à cet appareil")
                    : offline(machine)
            )
            connectList.add(Row(machine.title, place) { [weak self] in self?.pairBehind(machine) }, above: 8)
        }
        if behind.machines?.isEmpty == true {
            connectList.add(Draw.note(t(
                "No machine is linked to this account. On the computer, run rustycrew connect link \(account.address).",
                "Aucune machine n’est liée à ce compte. Sur l’ordinateur, lancez rustycrew connect link \(account.address)."
            )), above: 12)
        }
        let open = t("Account", "Compte")
        connectList.add(Draw.button(open, .quiet) { [weak self] in self?.signIn(account.address) }, above: 12)
    }

    private func signIn(_ address: String) {
        present(ConnectController(address) { [weak self] _ in self?.follow() }, animated: true)
    }

    /// A machine of the account that has not approved this device.
    private func pairBehind(_ machine: ConnectMachine) {
        guard let server = connect.account?.address else { return }
        act { [weak self] in
            guard let self else { return }
            let detail = t(
                "Run rustycrew pair on that computer and type the code it shows. This device gets the access that the code carries: normally full control of the agents there, and through them of the computer.",
                "Lancez rustycrew pair sur cet ordinateur et saisissez le code affiché. Cet appareil reçoit l’accès que porte le code : en général le contrôle total des agents de la machine, et à travers eux de l’ordinateur."
            )
            let question = t("Pair with \(machine.title)?", "Associer \(machine.title) ?")
            guard let code = await askForCode(question, detail, yes: pairWord) else { return }
            if code.allSatisfy(\.isWhitespace) { return await say(failed, missingCode) }
            try await pair(with: PairingLink(address: server, code: code, machine: machine.id), isAsked: true)
        }
    }

    // Pairing

    private var missingCode: String { t("Type the pairing code.", "Saisissez le code d’association.") }

    private func openScanner() {
        present(ScanController { [weak self] link in self?.take(link: link) }, animated: true)
    }

    private func pasteLink() {
        // iOS asks the user first when the text comes from another app.
        let text = UIPasteboard.general.string ?? ""
        take(link: text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// A link is shown before anything is sent: any app or page can make one.
    func take(link text: String) {
        act { [weak self] in
            guard let self else { return }
            // Its sentences need the core, which knows the language.
            _ = try await shell.core()
            let link = try readPairingLink(text: text)
            #if !DEBUG
            // No machine runs here, but another app can listen here for a password.
            if isThisPhone(address: link.address) {
                return await say(failed, t(
                    "This code leads to \(link.address), which is this device itself. Another app could answer there. Make a new code on the computer.",
                    "Ce code mène à \(link.address), c’est-à-dire à cet appareil. Une autre application pourrait y répondre. Créez un nouveau code sur l’ordinateur."
                ))
            }
            #endif
            try await pair(with: link)
        }
    }

    override func submit() {
        let missing = t("Type the address of the machine.", "Saisissez l’adresse de la machine.")
        guard check([(address, missing), (code, missingCode)]) else { return }
        view.endEditing(true)
        let typed = (address.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let link = PairingLink(address: typed, code: code.text ?? "", machine: nil)
        act { [weak self] in try await self?.pair(with: link) }
    }

    private func pair(with link: PairingLink, isAsked: Bool = false) async throws {
        if isPairing { return }
        isPairing = true
        showPairing()
        defer {
            isPairing = false
            showPairing()
        }
        let warning = t(
            "\(link.address)\n\nContinue only if you have just made this code yourself. This device gets the access that the code carries: normally full control of the agents there, and through them of the computer.",
            "\(link.address)\n\nContinuez seulement si vous venez de créer ce code vous-même. Cet appareil reçoit l’accès que porte le code : en général le contrôle total des agents de la machine, et à travers eux de l’ordinateur."
        )
        let question = t("Pair with this machine?", "Associer cette machine ?")
        if !isAsked { guard await ask(question, warning, yes: pairWord) else { return } }
        do {
            guard let machine = try await pairSignedIn(link) else { return }
            address.text = ""
            code.text = ""
            mention(t("\(machine.name) is paired", "\(machine.name) est associée"))
            shell.stack?.open(machine.id)
            shell.takeShare()
        } catch {
            await say(failed, words(error, addresses: [link.address]))
        }
    }

    private func showPairing() {
        scan?.isEnabled = !isPairing
        pair?.isEnabled = !isPairing
        pair?.configuration?.title = isPairing ? t("Pairing…", "Association…") : pairWord
    }

    /// A machine behind a Connect server needs a session there first.
    private func pairSignedIn(_ link: PairingLink) async throws -> Machine? {
        do {
            return try await pairOrReplace(link)
        } catch let error as CoreError {
            switch error {
            case .NeedsConnect, .SignedOut: break
            default: throw error
            }
            let isSignedIn = await withCheckedContinuation { answer in
                present(ConnectController(link.address, isNamed: true) { answer.resume(returning: $0) }, animated: true)
            }
            return isSignedIn ? try await pairOrReplace(link) : nil
        }
    }

    private func pairOrReplace(_ link: PairingLink) async throws -> Machine? {
        let core = try await shell.core()
        do {
            return try await core.pair(link: link, replace: false)
        } catch CoreError.AlreadyPaired(let message) {
            let warning = t(
                "\(message)\n\nReplacing it makes a new key for this device. The machine keeps the old entry in its device list until you remove it there.",
                "\(message)\n\nLe remplacement crée une nouvelle clé pour cet appareil. La machine garde l’ancienne entrée dans sa liste d’appareils jusqu’à ce que vous l’y supprimiez."
            )
            let question = t("Replace the approval?", "Remplacer l’autorisation ?")
            guard await ask(question, warning, yes: t("Replace", "Remplacer")) else { return nil }
            return try await core.pair(link: link, replace: true)
        }
    }
}
