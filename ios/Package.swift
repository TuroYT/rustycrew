// swift-tools-version: 5.9
// Only for the tests of `Kit`, which need no Apple system: `swift test --package-path ios`.
// The app and the share extension compile the same files themselves, see project.yml.
import PackageDescription

let package = Package(
    name: "RustyCrewKit",
    platforms: [.macOS(.v14), .iOS("18.0")],
    targets: [
        .target(name: "RustyCrewKit", path: "Kit"),
        .testTarget(name: "RustyCrewKitTests", dependencies: ["RustyCrewKit"], path: "KitTests"),
    ]
)
