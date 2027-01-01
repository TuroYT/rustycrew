import LocalAuthentication
import UIKit

/// Asks who holds the device before the app shows anything. It protects the screens only: the keys
/// work without it, since the connections return while the device is locked.
@MainActor
final class AppLock {
    private static let key = "lock"
    private static let away: TimeInterval = 60

    private var absence = Absence(most: AppLock.away)
    private var isLocked = false
    /// Whether the user is still to be asked since the app came back.
    private var asks = false
    private var isAsking = false
    /// Over everything: the alerts and the keyboard are in windows of their own.
    private var window: UIWindow?
    private let screen = LockController()

    init() {
        isLocked = isOn && isDeviceSecure
        asks = isLocked
        screen.unlock = { [weak self] in self?.ask() }
    }

    var isOn: Bool {
        get { UserDefaults.standard.bool(forKey: Self.key) }
        set { UserDefaults.standard.set(newValue, forKey: Self.key) }
    }

    /// Without a passcode there is nothing to ask for. Whoever removed it had to know it.
    var isDeviceSecure: Bool {
        var problem: NSError?
        if LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem) { return true }
        return problem?.code != LAError.passcodeNotSet.rawValue
    }

    func cover(_ scene: UIWindowScene) {
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 100
        window.rootViewController = screen
        self.window = window
        show()
    }

    /// The app is in front and gets touches.
    func shown() {
        show()
        if isLocked, asks { ask() }
        asks = false
    }

    /// Another thing is in front: the list of apps, a call, or the question of Face ID.
    func covered() {
        // With the lock on, the list of recent apps shows no conversation either.
        if isOn, !isAsking { show(anyway: true) }
    }

    func hidden() { absence.begin(now: Self.now) }

    func returned() {
        let wasAway = absence.end(now: Self.now)
        isLocked = isOn && isDeviceSecure && (isLocked || wasAway)
        asks = isLocked
    }

    /// Turns the lock on or off once the user has shown who it is. Gives what has to be said.
    func set(_ on: Bool) async -> (title: String, detail: String)? {
        if on, !isDeviceSecure {
            return (
                t("This device has no passcode", "Cet appareil n’a pas de code"),
                t(
                    "The app asks for Face ID, Touch ID or the passcode of the device. Set a passcode in Settings, then turn this on.",
                    "L’application demande Face ID, Touch ID ou le code de l’appareil. Définissez un code dans Réglages, puis activez cette option."
                )
            )
        }
        let reason = on
            ? t("Turn on the app lock", "Activer le verrouillage de l’application")
            : t("Turn off the app lock", "Désactiver le verrouillage de l’application")
        // Nobody can be asked any more, and only someone with the passcode could remove it.
        if await authenticate(reason) || (!on && !isDeviceSecure) { isOn = on }
        return nil
    }

    private func ask() {
        Task {
            guard await authenticate(t("Unlock RustyCrew", "Déverrouiller RustyCrew")) else { return }
            isLocked = false
            show()
        }
    }

    private func authenticate(_ reason: String) async -> Bool {
        if isAsking { return false }
        isAsking = true
        defer { isAsking = false }
        let context = LAContext()
        return (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) ?? false
    }

    private func show(anyway: Bool = false) {
        guard let window else { return }
        let isHidden = !(isLocked || anyway)
        screen.isLocked = isLocked
        if window.isHidden, !isHidden {
            // The keyboard would stay above the cover, and go on typing under it.
            window.windowScene?.windows.forEach { $0.endEditing(true) }
        }
        window.isHidden = isHidden
    }

    /// Goes on while the device sleeps, and nobody can set it.
    private static var now: TimeInterval {
        TimeInterval(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)) / 1_000_000_000
    }
}

private final class LockController: UIViewController {
    var unlock = {}
    var isLocked = false { didSet { draw() } }

    private let column = Draw.column(spacing: 16)

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Look.page
        view.accessibilityViewIsModal = true
        column.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(column)
        NSLayoutConstraint.activate([
            column.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            column.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            column.widthAnchor.constraint(lessThanOrEqualTo: view.widthAnchor, constant: -64),
        ])
        draw()
    }

    /// Nothing to press while the app is only out of the way.
    private func draw() {
        guard isViewLoaded else { return }
        column.clear()
        guard isLocked else { return }
        let title = Draw.title(t("RustyCrew is locked", "RustyCrew est verrouillé"))
        title.textAlignment = .center
        column.add(title)
        column.add(Draw.button(t("Unlock", "Déverrouiller"), .primary) { [weak self] in self?.unlock() })
    }
}
