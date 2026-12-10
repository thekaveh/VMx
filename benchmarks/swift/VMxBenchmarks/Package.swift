// swift-tools-version: 5.9
//
// VMx Swift benchmark harness. Method and report format:
// docs/content/performance-methodology.md. Run from the repository root:
//   swift run -c release --package-path benchmarks/swift/VMxBenchmarks VMxBenchmarks --out report.json
//
// The package sits one folder below benchmarks/swift because SwiftPM names a
// path dependency after its folder: a root package in a folder named `swift`
// would share the identity `swift` with langs/swift and could not depend on it.
//
import PackageDescription

let package = Package(
    name: "VMxBenchmarks",
    platforms: [.macOS(.v13)],
    dependencies: [
        .package(path: "../../../langs/swift"),
    ],
    targets: [
        .executableTarget(
            name: "VMxBenchmarks",
            dependencies: [.product(name: "VMx", package: "swift")],
            path: "Sources/VMxBenchmarks"
        ),
    ]
)
