// swift-tools-version: 5.10
// The MirrorSelf macOS app: a native window onto a MirrorSelf home. It runs
// `mirrorself serve` for the home and reads everything through the REST API,
// so its reads are audited like any other client's. Build the .app with
// ./build.sh.
import PackageDescription

let package = Package(
    name: "MirrorSelfMac",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "MirrorSelf", path: "Sources/MirrorSelf"),
    ]
)
