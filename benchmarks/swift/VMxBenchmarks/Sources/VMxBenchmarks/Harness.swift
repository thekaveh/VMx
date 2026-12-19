import Foundation

/// A usage or configuration error: the harness prints it and exits 2.
struct UsageError: Error, CustomStringConvertible {
    let description: String
}

/// A workload that did not do what it measures: the harness prints it and exits 1.
struct HarnessError: Error, CustomStringConvertible {
    let description: String
}

// ── Options ──────────────────────────────────────────────────────────────

struct Options {
    static let usage =
        "usage: VMxBenchmarks [--out PATH] [--rounds N] [--warmup N] [--seed N] [--only PREFIX] [--quick]"

    var out: String?
    var rounds = 9
    var warmup = 2
    var seed = 1
    var only: String?
    var quick = false

    static func parse(_ arguments: [String]) throws -> Options {
        var options = Options()
        var index = 0
        func value(_ flag: String) throws -> String {
            index += 1
            guard index < arguments.count else {
                throw UsageError(description: "\(flag) needs a value\n\(usage)")
            }
            return arguments[index]
        }
        while index < arguments.count {
            let flag = arguments[index]
            switch flag {
            case "--out": options.out = try value(flag)
            case "--rounds": options.rounds = try count(flag, value(flag), minimum: 1)
            case "--warmup": options.warmup = try count(flag, value(flag), minimum: 0)
            case "--seed": options.seed = try count(flag, value(flag), minimum: 0)
            case "--only": options.only = try value(flag)
            case "--quick": options.quick = true
            default: throw UsageError(description: "unknown argument \(flag)\n\(usage)")
            }
            index += 1
        }
        if options.quick {
            options.rounds = 3
            options.warmup = 1
        }
        return options
    }

    private static func count(_ flag: String, _ text: String, minimum: Int) throws -> Int {
        guard !text.isEmpty, text.allSatisfy({ $0.isASCII && $0.isNumber }),
            let value = Int(text), value >= minimum
        else {
            throw UsageError(
                description: "\(flag) needs an integer of at least \(minimum), not \(text)")
        }
        return value
    }
}

/// VMX_BENCH_SLOWDOWN="case-id=iterations" adds a fixed spin per operation to
/// one case, to show that the comparison flags a known regression. Case ids
/// contain "=" themselves, so the count follows the last one.
func parseSlowdown(_ setting: String?) throws -> [String: Int] {
    var slowdown: [String: Int] = [:]
    for entry in (setting ?? "").split(separator: ",") {
        guard let split = entry.lastIndex(of: "="), split > entry.startIndex,
            let iterations = Int(entry[entry.index(after: split)...]), iterations >= 0
        else {
            throw UsageError(
                description: "VMX_BENCH_SLOWDOWN entry \(entry) is not case-id=iterations")
        }
        slowdown[String(entry[..<split])] = iterations
    }
    return slowdown
}

/// Written by the slowdown spin so the optimizer keeps the loop; read once at exit.
var spinSink: UInt64 = 0

@inline(__always)
func spin(_ iterations: Int) {
    if iterations != 0 { spinLoop(iterations) }
}

@inline(never)
func spinLoop(_ iterations: Int) {
    var total: UInt64 = 0
    for index in 0..<UInt64(iterations) { total = (total &+ index) % 1_000_003 }
    spinSink &+= total
}

func printError(_ text: String) {
    FileHandle.standardError.write(Data((text + "\n").utf8))
}

// ── Method ───────────────────────────────────────────────────────────────

/// One sample: the round's elapsed time divided by its operation count, in
/// nanoseconds per operation. Setup and teardown run outside the clock.
func measure(_ entry: Case, spin iterations: Int) throws -> Double {
    try autoreleasepool {
        let round = try entry.prepare(iterations)
        let start = DispatchTime.now().uptimeNanoseconds
        try round.run()
        let elapsed = DispatchTime.now().uptimeNanoseconds - start
        round.teardown()
        return Double(elapsed) / Double(entry.ops)
    }
}

struct Stats {
    let median: Double
    let mad: Double
    let relMad: Double
    let min: Double
    let max: Double

    init(_ samples: [Double]) {
        func middle(_ values: [Double]) -> Double {
            let half = values.count / 2
            return values.count % 2 == 1 ? values[half] : (values[half - 1] + values[half]) / 2
        }
        let sorted = samples.sorted()
        median = middle(sorted)
        let center = median
        mad = middle(sorted.map { abs($0 - center) }.sorted())
        relMad = median == 0 ? 0 : mad / median
        min = sorted[0]
        max = sorted[sorted.count - 1]
    }
}

// ── Run ──────────────────────────────────────────────────────────────────

enum Harness {
    static func main(_ arguments: [String]) -> Int32 {
        let options: Options
        let slowdown: [String: Int]
        do {
            options = try Options.parse(arguments)
            slowdown = try parseSlowdown(ProcessInfo.processInfo.environment["VMX_BENCH_SLOWDOWN"])
        } catch {
            printError("error: \(error)")
            return 2
        }

        let scale = options.quick ? 0.05 : 1.0
        func size(_ count: Int) -> Int {
            Swift.max(1, Int((Double(count) * scale).rounded(.toNearestOrAwayFromZero)))
        }

        let allCases = [
            sendCase(subscribers: 0, messages: size(150_000)),
            sendCase(subscribers: 1, messages: size(150_000)),
            sendCase(subscribers: 100, messages: size(15_000)),
            filteredSendCase(senders: 1_000, messages: size(15_000)),
            observerCase(mode: "plain", messages: size(150_000)),
            batchCase(batchSize: 100, messages: size(100_000)),
            batchCase(batchSize: 1000, messages: size(100_000)),
            propertyCase(assignments: size(100_000), seed: options.seed),
            propertyCase(assignments: size(100_000), seed: options.seed, idleComponents: 1_000),
            collectionCase(operation: "push", length: 1_000, totalOps: size(100_000)),
            collectionCase(operation: "push", length: 10_000, totalOps: size(100_000)),
            collectionCase(operation: "push", length: 100_000, totalOps: size(100_000)),
            collectionCase(operation: "insert0", length: 1_000, totalOps: size(20_000)),
            collectionCase(operation: "insert0", length: 10_000, totalOps: size(20_000)),
            lifecycleCase(cycles: size(20_000)),
            viewModelBatchCase(subscribers: 1, batches: size(10)),
            viewModelBatchCase(subscribers: 100, batches: size(10)),
            hierarchicalBuildCase(nodes: 10_000, chains: 100),
            hierarchicalAttachManyCase(order: "parents_first", nodes: 10_000, chains: 100),
            hierarchicalAttachManyCase(order: "children_first", nodes: 10_000, chains: 100),
            compositeAddCase(children: 1_000),
            compositeAddCase(children: 5_000),
            compositeSetCurrentCase(children: 1_000, selections: size(500), seed: options.seed),
            compositeSetCurrentCase(children: 5_000, selections: size(500), seed: options.seed),
            derivedDiamondCase(updates: size(100_000)),
            rtsPlainCopyCase(units: 2_000, ticks: size(100)),
            rtsPlainCopyCase(units: 10_000, ticks: size(100)),
            rtsViewModelCase(
                family: "vm_per_entity", units: 2_000, ticks: size(3),
                visibleUnits: 2_000, visibleStructures: rtsStructures),
            rtsViewModelCase(
                family: "vm_per_entity", units: 10_000, ticks: size(3),
                visibleUnits: 10_000, visibleStructures: rtsStructures),
            rtsViewModelCase(
                family: "visible_vms", units: 2_000, ticks: size(100), visibleUnits: 200,
                visibleStructures: 20),
            rtsViewModelCase(
                family: "visible_vms", units: 10_000, ticks: size(100), visibleUnits: 200,
                visibleStructures: 20),
            rtsStoreChangeSetCase(units: 2_000, ticks: size(100)),
            rtsStoreChangeSetCase(units: 10_000, ticks: size(100)),
        ]
        let unknownSlowdown = slowdown.keys.filter { id in !allCases.contains { $0.id == id } }
            .sorted()
        if !unknownSlowdown.isEmpty {
            printError(
                "error: VMX_BENCH_SLOWDOWN names unknown cases: \(unknownSlowdown.joined(separator: ", "))"
            )
            return 2
        }
        let cases = allCases.filter { entry in
            guard let prefix = options.only else { return true }
            return prefix.isEmpty || entry.id.hasPrefix(prefix)
        }

        let probe: [(String, JSON)]
        let diamondRatio: Double?
        do {
            // Round r starts at case r mod n and continues through the list.
            for round in 0..<(options.warmup + options.rounds) {
                for offset in 0..<cases.count {
                    let entry = cases[(round + offset) % cases.count]
                    let value = try measure(entry, spin: slowdown[entry.id] ?? 0)
                    if round >= options.warmup { entry.samples.append(value) }
                }
            }
            probe =
                options.only == nil
                ? try lifecycleMemoryProbe(
                    batches: 6, cyclesPerBatch: options.quick ? 1_000 : 20_000)
                : [("skipped", .string("--only"))]
            // Printed after the case lines; the value never changes the exit status.
            diamondRatio =
                cases.contains { $0.id == "derived.diamond" }
                ? try diamondEvaluationsPerUpdate(100) : nil
        } catch {
            printError("error: \(error)")
            return 1
        }
        let bounded = !probe.contains { key, value in
            if key == "bounded", case .bool(false) = value { return true }
            return false
        }

        let text =
            report(options: options, slowdown: slowdown, cases: cases, probe: probe).encoded()
            + "\n"
        if let out = options.out {
            do {
                try text.write(toFile: out, atomically: true, encoding: .utf8)
            } catch {
                printError("error: cannot write \(out): \(error)")
                return 1
            }
        } else {
            FileHandle.standardOutput.write(Data(text.utf8))
        }
        for entry in cases {
            let stats = Stats(entry.samples)
            let padded = entry.id.padding(
                toLength: Swift.max(36, entry.id.count), withPad: " ", startingAt: 0)
            printError(
                String(format: "%@ %10.1f ns/op  ±%.1f%%", padded, stats.median, stats.relMad * 100)
            )
        }
        if let diamondRatio {
            printError(
                String(
                    format: "derived.diamond: %.2f evaluations of D per update (glitch-free is 1)",
                    diamondRatio))
        }
        if !bounded {
            printError("lifecycle.memory probe exceeded its bound")
            return 1
        }
        if spinSink == UInt64.max { printError("") }
        return 0
    }
}
