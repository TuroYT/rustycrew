import UIKit

/// The user's own Connect server: signing in to it and out of it.
final class ConnectController: ColumnController {
    private let wanted: String
    /// A link, a code or a typed address leads here, and not the account of this device.
    private let isNamed: Bool
    private var done: ((Bool) -> Void)?
    private var isSignedIn = false

    /// The server that somebody else may have chosen. It cannot be changed here.
    private var named: String?
    private let address = Draw.field("https://connect.example.com")
    private let name = Draw.field(t("The name of your account", "Le nom de votre compte"))
    private let password = Draw.field("")
    private var enter: UIButton?

    private var server: String {
        named ?? (address.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// `done` hears whether the user has signed in.
    init(_ wanted: String = "", isNamed: Bool = false, done: @escaping (Bool) -> Void = { _ in }) {
        self.wanted = wanted
        self.isNamed = isNamed
        self.done = done
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .formSheet
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        address.keyboardType = .URL
        address.textContentType = .URL
        password.isSecureTextEntry = true
        act { [weak self] in
            let account = try await Shell.shared.core().connectAccount()
            self?.show(account)
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        // The only place that tells it, also when the screen is swept away.
        guard isBeingDismissed, let done else { return }
        self.done = nil
        // Once it is gone: what comes next may show a screen too.
        DispatchQueue.main.async { [isSignedIn] in done(isSignedIn) }
    }

    private func leave(_ isSignedIn: Bool) {
        self.isSignedIn = isSignedIn
        dismiss(animated: true)
    }

    /// `account` is also there after its session has ended, to sign in again.
    private func show(_ account: ConnectAccount?) {
        let wanted = wanted.isEmpty ? account?.address ?? "" : wanted
        column.clear()
        column.add(Draw.title("Connect"))
        if let account, account.signedIn, account.address == wanted {
            show(signedIn: account)
        } else {
            named = isNamed && account?.address != wanted ? wanted : nil
            showForm(wanted, account)
        }
        column.add(Draw.button(t("Close", "Fermer"), .quiet) { [weak self] in self?.leave(false) }, above: 12)
    }

    private func show(signedIn account: ConnectAccount) {
        column.add(Draw.text(signedInAs(account)), above: 12)
        column.add(Draw.note(t(
            "Devices, password and members are on the pages of the server.",
            "Les appareils, le mot de passe et les membres se gèrent sur les pages du serveur."
        )), above: 8)
        column.add(Draw.button(openServer, .outline) { [weak self] in self?.open(account.address) }, above: 20)
        column.add(Draw.button(signOut, .quiet) { [weak self] in self?.askToSignOut(account) }, above: 12)
    }

    private var openServer: String { t("Open the server", "Ouvrir le serveur") }
    private var signOut: String { t("Sign out", "Se déconnecter") }
    private var signIn: String { t("Sign in", "Se connecter") }
    private var forgotten: String { t("Forgot the password?", "Mot de passe oublié ?") }

    private func showForm(_ wanted: String, _ account: ConnectAccount?) {
        column.add(Draw.note(connectAbout), above: 12)
        address.text = wanted
        let label = t("Address of the server", "Adresse du serveur")
        if named == nil {
            add(label, address, to: column)
            name.text = account?.name ?? ""
            name.textContentType = .username
            password.textContentType = .password
        } else {
            showStranger(label, wanted, account)
            // A password manager knows this app, not the server: it would offer the wrong one.
            name.textContentType = nil
            password.textContentType = nil
        }
        add(t("Name", "Nom"), name, to: column)
        add(t("Password", "Mot de passe"), password, to: column)
        fields = named == nil ? [address, name, password] : [name, password]
        let enter = Draw.button(signIn, .primary) { [weak self] in self?.submit() }
        self.enter = enter
        column.add(enter, above: 20)
        column.add(Draw.button(forgotten, .quiet) { [weak self] in self?.explainReset() }, above: 12)
    }

    /// Says whose server it is not, before a password is typed for it.
    private func showStranger(_ label: String, _ wanted: String, _ account: ConnectAccount?) {
        column.add(Draw.text(label, size: 14), above: 16)
        let address = Draw.text(wanted, size: 18)
        address.semanticContentAttribute = .forceLeftToRight
        column.add(address, above: 6)
        let warning = account.map {
            t(
                "This is not your server \($0.address). Your password there does not belong here.",
                "Ce n’est pas votre serveur \($0.address). Le mot de passe que vous y utilisez n’a rien à faire ici."
            )
        }
        column.add(Draw.text(warning ?? t(
            "Sign in only if this server is yours or you trust who runs it. It gets the password that you type here.",
            "Connectez-vous seulement si ce serveur est le vôtre ou si vous faites confiance à la personne qui le gère. Il reçoit le mot de passe saisi ici."
        )), above: 8)
    }

    override func submit() {
        let isComplete = check([
            (address, t("Type the address of the server.", "Saisissez l’adresse du serveur.")),
            (name, t("Type the name of your account.", "Saisissez le nom de votre compte.")),
            (password, t("Type the password.", "Saisissez le mot de passe.")),
        ])
        guard isComplete, let enter, enter.isEnabled else { return }
        enter.isEnabled = false
        enter.configuration?.title = t("Signing in…", "Connexion…")
        let server = server
        Task {
            do {
                if let signedIn = try await signInOrReplace(server) {
                    if let other = signedIn.stillListedAt {
                        await say(notTold, t(
                            "This device has left \(other), but that server still lists its session. End it there on the page of your account.",
                            "Cet appareil a quitté \(other), mais ce serveur liste encore sa session. Fermez-la sur la page de votre compte."
                        ))
                    }
                    leave(true)
                }
            } catch {
                await say(failed, words(error, addresses: [server]))
            }
            enter.isEnabled = true
            enter.configuration?.title = signIn
        }
    }

    private var notTold: String { t("The server did not answer", "Le serveur n’a pas répondu") }

    /// Nothing is sent to the new server before the user agrees to leave the other one.
    private func signInOrReplace(_ server: String) async throws -> SignedIn? {
        let (name, secret) = (name.text ?? "", password.text ?? "")
        let core = try await Shell.shared.core()
        do {
            return try await core.signIn(address: server, name: name, password: secret, replace: false)
        } catch CoreError.OtherConnect(let message) {
            let detail = t(
                "\(message)\n\nSigning in at \(server) takes its place, and \(server) gets the password that you typed.",
                "\(message)\n\nLa connexion à \(server) prend sa place, et \(server) reçoit le mot de passe que vous avez saisi."
            )
            guard await ask(t("Leave your other server?", "Quitter votre autre serveur ?"), detail, yes: signIn) else {
                return nil
            }
            return try await core.signIn(address: server, name: name, password: secret, replace: true)
        }
    }

    /// The server sends no mail, so a person has to help.
    private func explainReset() {
        let server = server
        let detail = t(
            "Ask the owner of the server for a link to choose a new one.\n\nIf you are the owner, run rustycrew-connect reset-owner on the server. It gives you a code for the page /reset there.",
            "Demandez au propriétaire du serveur un lien pour en choisir un nouveau.\n\nSi vous êtes le propriétaire, lancez rustycrew-connect reset-owner sur le serveur. La commande donne un code à saisir sur sa page /reset."
        )
        act { [weak self] in
            guard let self else { return }
            if server.isEmpty {
                await say(forgotten, detail)
            } else if await ask(forgotten, detail, yes: openServer) {
                open(server)
            }
        }
    }

    private func open(_ server: String) {
        if let url = URL(string: server.contains("://") ? server : "https://" + server) { openOutside(url) }
    }

    private func askToSignOut(_ account: ConnectAccount) {
        act { [weak self] in
            guard let self else { return }
            let question = t("Sign out of \(account.address)?", "Se déconnecter de \(account.address) ?")
            let detail = t(
                "Your machines keep their approvals. Until you sign in again, this device reaches only those that are on its own network or on Tailscale.",
                "Vos machines gardent leurs autorisations. Tant que vous n’êtes pas reconnecté, cet appareil ne joint que celles de son réseau ou de Tailscale."
            )
            guard await ask(question, detail, yes: signOut) else { return }
            if try await !Shell.shared.core().signOut() {
                await say(notTold, t(
                    "This device is signed out, but the server still lists its session. End it there on the page of your account.",
                    "Cet appareil est déconnecté, mais le serveur liste encore sa session. Fermez-la sur la page de votre compte."
                ))
            }
            leave(false)
        }
    }
}

var connectAbout: String {
    t(
        "With a Connect server of your own, this device reaches your machines from anywhere. The server passes the messages on and cannot read them.",
        "Avec votre propre serveur Connect, cet appareil joint vos machines de partout. Le serveur transmet les messages sans pouvoir les lire."
    )
}

func signedInAs(_ account: ConnectAccount) -> String {
    t(
        "Signed in as \(account.name) at \(account.address)",
        "Connecté en tant que \(account.name) sur \(account.address)"
    )
}
