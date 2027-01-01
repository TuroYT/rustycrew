import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        configurationForConnecting session: UISceneSession,
        options: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        let scene = UISceneConfiguration(name: nil, sessionRole: session.role)
        scene.delegateClass = SceneDelegate.self
        return scene
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private var shell: Shell { .shared }

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let stack = Stack()
        shell.stack = stack
        let window = UIWindow(windowScene: scene)
        window.rootViewController = stack
        window.tintColor = Look.turn
        window.makeKeyAndVisible()
        self.window = window
        shell.lock.cover(scene)
        if let link = options.urlContexts.first?.url {
            stack.takeLink(link)
        } else {
            stack.machines.openLast()
        }
    }

    func scene(_ scene: UIScene, openURLContexts contexts: Set<UIOpenURLContext>) {
        if let link = contexts.first?.url { shell.stack?.takeLink(link) }
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        shell.lock.shown()
        shell.takeShare()
    }

    func sceneWillResignActive(_ scene: UIScene) { shell.lock.covered() }

    func sceneDidEnterBackground(_ scene: UIScene) { shell.lock.hidden() }

    func sceneWillEnterForeground(_ scene: UIScene) { shell.lock.returned() }
}
