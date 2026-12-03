// swift-tools-version:5.9
import PackageDescription

// Capacitor SPM entry point for `@prism/mobile-native` (Capacitor derives the package/product
// name `PrismMobileNative` from the npm name). The Capacitor-free core lives in
// `ios/PrismNativeCore` so it can be unit-tested on macOS with `swift test`.
let package = Package(
    name: "PrismMobileNative",
    platforms: [.iOS(.v14)],
    products: [
        .library(name: "PrismMobileNative", targets: ["PrismNativePlugin"])
    ],
    dependencies: [
        .package(url: "https://github.com/ionic-team/capacitor-swift-pm.git", from: "7.0.0"),
        .package(path: "ios/PrismNativeCore"),
    ],
    targets: [
        .target(
            name: "PrismNativePlugin",
            dependencies: [
                .product(name: "Capacitor", package: "capacitor-swift-pm"),
                .product(name: "Cordova", package: "capacitor-swift-pm"),
                .product(name: "PrismNativeCore", package: "PrismNativeCore"),
            ],
            path: "ios/Sources/PrismNativePlugin"
        )
    ]
)
