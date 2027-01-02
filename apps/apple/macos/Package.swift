// swift-tools-version: 5.10
// The MirrorSelf app for Mac: a native window onto a MirrorSelf home, on this
// Mac (it runs `mirrorself serve` for it) or at an address. Everything is read
// through the REST API, so its reads are audited like any other client's.
// Build the .app with ./build.sh.
import PackageDescription

let package = Package(
    name: "MirrorSelfMac",
    platforms: [.macOS(.v14)],
    dependencies: [.package(name: "MirrorSelfKit", path: "../Kit")],
    targets: [
        .executableTarget(name: "MirrorSelf",
                          dependencies: [.product(name: "MirrorSelfUI", package: "MirrorSelfKit")],
                          path: "Sources/MirrorSelf"),
    ]
)
