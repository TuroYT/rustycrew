import Network
import UIKit

/// What the core says about one connection, from its own threads.
private final class Listener: Page, @unchecked Sendable {
    private weak var controller: MachineController?

    // Only used on the main thread.
    var ended = false
    var name: String?
    var route: RouteKind?

    init(_ controller: MachineController) { self.controller = controller }

    func receive(frame: Data) {
        DispatchQueue.main.async { self.controller?.received(frame, self) }
    }

    func state(state: SessionState) {
        DispatchQueue.main.async {
            self.ended = false
            switch state {
            case .open(let name, _, let route):
                self.name = name
                self.route = route
            case .moved(_, let route):
                self.route = route
            case .ended:
                self.ended = true
                return
            case .connecting, .waiting:
                return
            }
            self.controller?.tellMachines()
        }
    }
}

/// One machine, in the web client that the app carries.
final class MachineController: UIViewController, PageHost {
    /// A short look at another app does not cost a new connection. iOS gives about half a minute.
    private static let background: UInt64 = 20_000_000_000
    /// A page that dies this soon would do it again.
    private static let crash: TimeInterval = 5

    private var shell: Shell { .shared }
    private(set) var machine: String
    private var page: PageView?
    private var url = PageAddress.of(thread: nil)
    private var loadedAt = Date()
    /// Whether the page listens: it has spoken.
    private var hasSpoken = false
    private var closes = false
    private var isDark: Bool?

    private var session: Session?
    private var listener: Listener?
    /// The listener of the session that is being opened.
    private var opening: Listener?
    private var farewell: Task<Void, Never>?
    private var leave = UIBackgroundTaskIdentifier.invalid
    private var network: NWPathMonitor?

    /// Files on their way to the place that the user chooses.
    private var saving: [UIDocumentPickerViewController: URL] = [:]

    init(machine: String) {
        self.machine = machine
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var preferredStatusBarStyle: UIStatusBarStyle {
        isDark.map { $0 ? .lightContent : .darkContent } ?? .default
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Look.page
        let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(pulled))
        edge.edges = .left
        view.addGestureRecognizer(edge)
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(hidden), name: UIScene.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(returned), name: UIScene.willEnterForegroundNotification, object: nil)
        load()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard network == nil else { return }
        let network = NWPathMonitor()
        self.network = network
        network.pathUpdateHandler = { [weak self] path in
            guard path.status == .satisfied else { return }
            DispatchQueue.main.async { [weak self] in self?.session?.wake() }
        }
        network.start(queue: .main)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        // A sheet over it does not end it.
        guard isMovingFromParent else { return }
        network?.cancel()
        farewell?.cancel()
        endLeave()
        disconnect()
        unload()
    }

    /// Something was shared, or another machine was chosen.
    func open(_ next: String) {
        if next == machine { tellShare() } else { show(next) }
    }

    // Back

    @objc private func pulled(_ edge: UIScreenEdgePanGestureRecognizer) {
        if edge.state == .began { goBack() }
    }

    /// The gesture of VoiceOver.
    override func accessibilityPerformEscape() -> Bool {
        goBack()
        return true
    }

    private func goBack() {
        if closes { tell(ToPage.back) } else { close() }
    }

    private func close() {
        navigationController?.popToRootViewController(animated: true)
    }

    // The page

    private func load() {
        unload()
        loadedAt = Date()
        do {
            let answer = try shell.pageAssets { [weak self] in self?.machine ?? "" }
            let page = PageView(host: self, answer: answer)
            view.fill(page.web)
            page.load(url)
            self.page = page
        } catch {
            act { throw error }
        }
    }

    private func unload() {
        hasSpoken = false
        closes = false
        page?.web.stopLoading()
        page?.web.removeFromSuperview()
        page = nil
    }

    func gone() {
        if Date().timeIntervalSince(loadedAt) > Self.crash { return load() }
        unload()
        act { [weak self] in
            await self?.say(t("The screen stopped twice", "L’écran s’est arrêté deux fois"), t(
                "Your agents go on working. Close other apps, then open the machine again.",
                "Vos agents continuent de travailler. Fermez d’autres applications, puis rouvrez la machine."
            ))
            self?.close()
        }
    }

    func moved(_ url: URL) { self.url = url }

    func heard(_ message: Message) {
        switch message {
        case .bytes(let bytes):
            if bytes.first == PageFile.kind {
                if let file = PageFile(bytes) { save(file) }
            } else {
                session?.send(frame: bytes)
            }
        case .text(let text):
            if let wish = Wish(text) { fulfil(wish) }
        }
    }

    private func fulfil(_ wish: Wish) {
        switch wish {
        case .connect:
            hasSpoken = true
            tellMachines()
            tellApp()
            tellShare()
            // A hidden page asks again too, after the farewell. It is connected on the return.
            if session != nil || UIApplication.shared.applicationState != .background { connect() }
        case .back(let closes):
            self.closes = closes
        case .look(let dark, let language):
            look(dark)
            shell.speak(language)
        case .machines:
            close()
        case .show(let machine):
            show(machine)
        case .lock(let on):
            act { [weak self] in
                if let problem = await self?.shell.lock.set(on) { await self?.say(problem.title, problem.detail) }
                // The page shows the switch as the user left it, so it hears in any case what holds.
                self?.tellApp()
            }
        case .paste:
            // iOS asks the user first when the text comes from another app.
            tell(ToPage.pasted(UIPasteboard.general.string ?? ""))
        case .taken(let share):
            shell.taken(share)
        }
    }

    private func tell(_ text: String) {
        if hasSpoken { page?.post(.text(text)) }
    }

    private func tellApp() { tell(ToPage.app(version: shell.version, lock: shell.lock.isOn)) }

    private func tellShare() {
        if let given = shell.given, given.machine == machine { tell(ToPage.shared(given.share)) }
    }

    fileprivate func tellMachines() {
        Task {
            guard let known = try? await shell.core().machines() else { return }
            let list = known.map { known in
                // The one that is open has just said how it is called now.
                let now = known.id == machine ? listener : nil
                let address = now?.route.map { words($0) } ?? known.addresses.first ?? words(.connect)
                return (id: known.id, name: now?.name ?? known.name, address: address)
            }
            tell(ToPage.machines(current: machine, list: list))
        }
    }

    /// The page has a theme of its own, which may not be the one of the system.
    private func look(_ dark: Bool) {
        isDark = dark
        let color = dark ? Look.dark : Look.light
        view.backgroundColor = color
        page?.web.backgroundColor = color
        page?.web.scrollView.backgroundColor = color
        setNeedsStatusBarAppearanceUpdate()
    }

    private func show(_ next: String) {
        act { [weak self] in
            let machines = try await Shell.shared.core().machines()
            guard let self else { return }
            guard machines.contains(where: { $0.id == next }) else { return tellMachines() }
            disconnect()
            machine = next
            url = PageAddress.of(thread: nil)
            // A new one, as the addresses of the machine before this one mean nothing here.
            load()
        }
    }

    // The machine

    /// The page wants a connection: a new one, a fresh start on this one, or a try right now.
    private func connect() {
        if let session, listener?.ended == false { return session.reload() }
        guard opening == nil else { return }
        disconnect()
        let next = Listener(self)
        opening = next
        let machine = machine
        Task {
            do {
                let session = try await shell.core().open(machine: machine, page: next)
                // Another machine was chosen since, or the screen has gone.
                guard opening === next else { return session.end() }
                opening = nil
                self.session = session
                listener = next
                shell.lastMachine = machine
            } catch {
                guard opening === next else { return }
                opening = nil
                await say(failed, words(error))
                close()
            }
        }
    }

    private func disconnect() {
        opening = nil
        listener = nil
        session?.end()
        session = nil
    }

    fileprivate func received(_ frame: Data, _ from: Listener) {
        // The first ones may come before the session itself.
        if from === listener || from === opening { page?.post(.bytes(frame)) }
    }

    @objc private func hidden() {
        endLeave()
        leave = UIApplication.shared.beginBackgroundTask { [weak self] in
            // No time is left.
            self?.disconnect()
            self?.endLeave()
        }
        farewell = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.background)
            guard !Task.isCancelled else { return }
            self?.disconnect()
            self?.endLeave()
        }
    }

    @objc private func returned() {
        farewell?.cancel()
        endLeave()
        if let session { session.wake() } else if hasSpoken { connect() }
    }

    private func endLeave() {
        guard leave != .invalid else { return }
        UIApplication.shared.endBackgroundTask(leave)
        leave = .invalid
    }

    // Files

    /// Asks where the file goes: an app of iOS has no folder of downloads of its own.
    private func save(_ file: PageFile) {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let place = folder.appendingPathComponent(file.name)
            try file.bytes.write(to: place)
            let picker = UIDocumentPickerViewController(forExporting: [place], asCopy: true)
            picker.delegate = self
            saving[picker] = folder
            present(picker, animated: true)
        } catch {
            try? FileManager.default.removeItem(at: folder)
            mention(t(
                "\(file.name) could not be saved: \(error.localizedDescription)",
                "Impossible d’enregistrer \(file.name) : \(error.localizedDescription)"
            ))
        }
    }

    private func saved(_ picker: UIDocumentPickerViewController) {
        if let folder = saving.removeValue(forKey: picker) { try? FileManager.default.removeItem(at: folder) }
    }
}

extension MachineController: UIDocumentPickerDelegate {
    func documentPicker(_ picker: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        saved(picker)
        if let name = urls.first?.lastPathComponent { mention(t("\(name) is saved", "\(name) est enregistré")) }
    }

    func documentPickerWasCancelled(_ picker: UIDocumentPickerViewController) { saved(picker) }
}
