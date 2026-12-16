// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "HelloVMx",
    platforms: [.macOS(.v13)],
    dependencies: [.package(name: "VMx", path: "../../../..")],
    targets: [
        .executableTarget(
            name: "HelloVMx",
            dependencies: [.product(name: "VMx", package: "VMx")],
            path: "Sources/HelloVMx"
        )
    ]
)
