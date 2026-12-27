# VMx Swift Examples

Demos for the [VMx Swift flavor](../../langs/swift/README.md).

Prerequisite: Swift 6.0 or later on macOS 13 or later. The manifest declares
tools version 5.9, but CI tests only Swift 6.0 and later. The console demo builds
with the Command Line Tools; it needs no XCTest, which comes with full Xcode.

## 1. Example 1 — `console/hello-vmx`

SwiftPM console demo. Demonstrates:

1. Constructing modeled `ComponentVMOf` rows with explicit VMx services.
1. Owning those rows in a `CompositeVM` with an initial `current` selector.
1. Projecting a live search result through `FilteredCompositeVM`.
1. Executing a `RelayCommand`.
1. Running the lifecycle through `construct()` and `dispose()`.

Run from the example folder:

```bash
cd examples/swift/console/hello-vmx
swift run
```

Expected output:

```text
Hello from VMx Swift
notes constructed with 3 notes
current: rust-roadmap
rust search matches: 1
```

## 2. Example 2 — `notes-showcase`

The SwiftUI flagship of the Notes Workspace scenario, with its own tests and
CI checks. See the [SwiftUI Integration](../../docs/content/integration/swiftui.md)
recipe for the view-model wiring.
