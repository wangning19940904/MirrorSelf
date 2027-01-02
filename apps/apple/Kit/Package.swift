// swift-tools-version: 5.10
// What the MirrorSelf apps for Mac, iPhone and iPad share.
//
// MirrorSelfKit: addresses, sign-in, the REST client, the Keychain, JSON and
// formatting. No user interface, so `swift test` covers it.
// MirrorSelfUI: the sections and the sign-in and account screens.
//
// Nothing here depends on code from anybody else.
import PackageDescription

let package = Package(
    name: "MirrorSelfKit",
    platforms: [.macOS(.v14), .iOS(.v17)],
    products: [
        .library(name: "MirrorSelfUI", targets: ["MirrorSelfUI"]),
    ],
    targets: [
        .target(name: "MirrorSelfKit"),
        .target(name: "MirrorSelfUI", dependencies: ["MirrorSelfKit"]),
        .testTarget(name: "MirrorSelfKitTests", dependencies: ["MirrorSelfKit"]),
    ]
)
