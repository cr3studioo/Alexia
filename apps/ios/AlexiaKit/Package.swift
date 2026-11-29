// swift-tools-version:5.10
import PackageDescription

let package = Package(
    name: "AlexiaKit",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "AlexiaKit", targets: ["AlexiaKit"])],
    targets: [
        .target(name: "AlexiaKit"),
        .testTarget(name: "AlexiaKitTests", dependencies: ["AlexiaKit"]),
    ]
)
