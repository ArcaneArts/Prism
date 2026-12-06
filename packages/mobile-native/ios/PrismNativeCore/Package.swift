// swift-tools-version:5.9
import PackageDescription

// Pure Swift core of the Prism native plugin (no Capacitor dependency), so the PrismCrypt v1
// decryptor, loopback server, and offline vault can be verified on macOS with `swift test`
// against the Rust-generated cross-language vectors.
let package = Package(
    name: "PrismNativeCore",
    platforms: [.iOS(.v14), .macOS(.v12), .tvOS(.v15)],
    products: [
        .library(name: "PrismNativeCore", targets: ["PrismNativeCore"])
    ],
    targets: [
        .target(name: "PrismNativeCore", path: "Sources/PrismNativeCore"),
        .testTarget(
            name: "PrismNativeCoreTests",
            dependencies: ["PrismNativeCore"],
            path: "Tests/PrismNativeCoreTests"
        ),
    ]
)
