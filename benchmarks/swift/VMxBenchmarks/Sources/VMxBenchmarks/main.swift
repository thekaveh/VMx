// VMx Swift benchmark harness. Method and report format:
// docs/content/performance-methodology.md. Run from the repository root:
//   swift run -c release --package-path benchmarks/swift/VMxBenchmarks VMxBenchmarks --out report.json
//
// The harness uses no benchmark library: DispatchTime times each round and
// malloc_zone_statistics measures retained memory.

import Foundation

exit(Harness.main(Array(CommandLine.arguments.dropFirst())))
