import CryptoKit
import UIKit

/// Holds what the screens share: the one core of the process, the lock, what was shared.
@MainActor
final class Shell {
    static let shared = Shell()

    private static let last = "last"
    private static let language = "language"

    let preferences = UserDefaults.standard
    let lock = AppLock()
    let shares: ShareBox
    /// What was shared, once its machine is known. The page then asks for the thread.
    private(set) var given: (share: Share, machine: String)?
    /// Holds the screens. Missing only before the scene is there.
    weak var stack: Stack?

    private let group: UserDefaults?
    private var starting: Task<Core, Error>?

    private init() {
        let name = Bundle.main.object(forInfoDictionaryKey: "RustyCrewGroup") as? String ?? ""
        let folder = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: name)
        group = folder == nil ? nil : UserDefaults(suiteName: name)
        // Without the group, which a signature can lack, the extension reaches nothing here.
        let root = folder ?? FileManager.default.temporaryDirectory
        shares = ShareBox(root: root.appendingPathComponent("shared"))
        speak(preferences.string(forKey: Self.language) ?? "system")
    }

    /// Starting reads the keychain and a file, so it does not run on the main thread. It is tried
    /// again after a failure: nothing can be read before the first unlock of the device.
    func core() async throws -> Core {
        if let starting { return try await starting.value }
        let name = "RustyCrew on \(UIDevice.current.name)"
        let start = Task.detached(priority: .userInitiated) {
            let support = try FileManager.default.url(
                for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true
            )
            let vault = try PhoneVault(folder: support.appendingPathComponent("core"))
            return try Core(deviceName: name, keys: PhoneKeys(), vault: vault)
        }
        starting = start
        do {
            return try await start.value
        } catch {
            starting = nil
            throw error
        }
    }

    /// The language of this app, of its share extension and of the sentences of the core.
    func speak(_ choice: String) {
        preferences.set(choice, forKey: Self.language)
        group?.set(choice, forKey: Self.language)
        Language.now = Language.of(choice: choice, system: Locale.preferredLanguages)
        setLanguage(tag: Language.now.rawValue)
    }

    /// The machine to open first the next time.
    var lastMachine: String? {
        get { preferences.string(forKey: Self.last) }
        set { preferences.set(newValue, forKey: Self.last) }
    }

    let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"

    func pageAssets(machine: @escaping () -> String) throws -> (URL, String) -> PageAnswer {
        let folder = Bundle.main.bundleURL.appendingPathComponent("web")
        let assets = try PageAssets(folder: folder, hash: { Data(SHA256.hash(data: $0)) }) { [weak self] path in
            MainActor.assumeIsolated {
                guard let self, let share = self.given?.share else { return nil }
                return self.shares.file(path, of: share)
            }
        }
        return { url, method in assets.answer(method: method, url: url, machine: machine()) }
    }

    // What was shared

    func give(_ share: Share, to machine: String) {
        given = (share, machine)
        stack?.open(machine)
    }

    /// The page has it in a message, or the user wants it no more.
    func taken(_ id: String) {
        shares.drop(id)
        if given?.share.id == id { given = nil }
    }

    /// Asks where the oldest share goes, unless one is on its way already.
    func takeShare() {
        shares.tidy()
        guard given == nil, let share = shares.waiting().first, let stack else { return }
        stack.ask(about: share)
    }
}

/// The screens: the list of machines, with the page of one over it.
final class Stack: UINavigationController {
    let machines = MachinesController()

    init() {
        super.init(nibName: nil, bundle: nil)
        setNavigationBarHidden(true, animated: false)
        viewControllers = [machines]
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var childForStatusBarStyle: UIViewController? { topViewController }

    var page: MachineController? { topViewController as? MachineController }

    /// Shows the machine, over the list or in the page that is open.
    func open(_ machine: String) {
        if let page {
            page.open(machine)
        } else {
            popToRootViewController(animated: false)
            pushViewController(MachineController(machine: machine), animated: true)
        }
    }

    func takeLink(_ url: URL) {
        if let sheet = presentedViewController, !(sheet is UIAlertController) { sheet.dismiss(animated: false) }
        popToRootViewController(animated: false)
        machines.take(link: url.absoluteString)
    }

    func ask(about share: Share) {
        if let sheet = presentedViewController {
            // One that is being read or filled in goes first. The next return to the app asks again.
            guard let asking = sheet as? ShareController else { return }
            if asking.share.id == share.id { return }
            asking.dismiss(animated: false)
        }
        present(ShareController(share), animated: true)
    }
}
