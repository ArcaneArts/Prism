// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "PrismTVCore",
    platforms: [.tvOS(.v17), .macOS(.v13), .iOS(.v16)],
    products: [
        .library(name: "PrismTVCore", targets: ["PrismTVCore"])
    ],
    dependencies: [
        .package(path: "../../../packages/mobile-native/ios/PrismNativeCore")
    ],
    targets: [
        .target(
            name: "PrismTVCore",
            dependencies: ["PrismNativeCore"],
            path: "Sources/PrismTVCore"
        ),
        .testTarget(
            name: "PrismTVCoreTests",
            dependencies: ["PrismTVCore", "PrismNativeCore"],
            path: "Tests/PrismTVCoreTests"
        ),
    ]
)
