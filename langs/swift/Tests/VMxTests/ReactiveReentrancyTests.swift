//
// Re-entrancy of reactions (phase 6, #2150): a start or a run is never
// re-entered by its own write (R12.9), the skip rule (R9.2), writes that
// observers and equalities make while the graph propagates (R6.10, R9.3),
// level-triggered reactions (R12.11), reactions registered from inside a
// reaction (R12.10), and a command listener that writes its predicate's input
// (R9.3, phase 4). Ports the cases of the prototype's
// `attack-r1-reentrancy.test.ts` and `attack-r2-reentrancy.test.ts`; each
// test names the rules it checks and the case it ports.
//
import Combine
import XCTest

@testable import VMx

/// A view-model with the state `n` and a log; `setup` runs at the end of
/// the initializer.
private class Host: ComponentVM {
    @Observed var n = 0
    var log: [String] = []

    init(_ name: String = "host", hub: MessageHubProtocol, setup: (Host) -> Void = { _ in }) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        setup(self)
    }
}

/// An effect that sets `flag` on its first run and otherwise reads `other`.
private final class Normalizer: ComponentVM {
    @Observed var flag = false
    @Observed var other = 0
    var log: [String] = []

    init(hub: MessageHubProtocol, register: Bool = true) {
        super.init(name: "normalizer", hub: hub, dispatcher: ImmediateDispatcher.shared)
        if register { track() }
    }

    func track() {
        effect { [unowned self] in
            let flag = self.flag
            log.append("enter:\(flag)")
            if !flag {
                self.flag = true
                log.append("exit:\(flag)")
                return
            }
            log.append("other:\(other)")
            log.append("exit:\(flag)")
        }
    }
}

private let sequential = ["enter:false", "exit:false", "enter:true", "other:0", "exit:true"]

final class ReactiveReentrancyTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    /// The property-change messages of `sender`, in delivery order.
    private func names(of sender: ComponentVMBase, into names: ReactiveLog<String>) {
        names.keep(
            hub.messages.compactMap { $0 as? PropertyChangedMessage }
                .filter { $0.sender === sender }
                .sink { names.append($0.propertyName) })
    }

    // ── A first run that writes what it read (attack-r1) ────────────────

    func testR12_9_atConstructTheFirstRunCompletesBeforeTheRunItCausedStarts() throws {
        // R9.2, R12.9; ports attack-r1-reentrancy.test.ts R1a
        let vm = Normalizer(hub: hub)
        try vm.construct()
        XCTAssertEqual(vm.log, sequential)
    }

    func testR12_9_registeredWhileConstructedTheFirstRunCompletesBeforeTheRunItCausedStarts()
        throws
    {
        // R9.2, R12.2, R12.9; ports attack-r1-reentrancy.test.ts R1b
        let vm = Normalizer(hub: hub, register: false)
        try vm.construct()
        vm.track()
        XCTAssertEqual(vm.log, sequential)
    }

    func testR5_2_theEffectKeepsTheDependenciesOfItsLatestRun() throws {
        // R5.2, R9.2; ports attack-r1-reentrancy.test.ts R2
        let vm = Normalizer(hub: hub)
        try vm.construct()
        vm.log = []
        vm.other = 1
        XCTAssertEqual(vm.log, ["enter:true", "other:1", "exit:true"])
    }

    func testR12_3_everyCleanupThatARunReturnedRunsExactlyOnce() throws {
        // R12.3, R12.9; ports attack-r1-reentrancy.test.ts R3
        var opened: [Int] = []
        var closed: [Int] = []
        let vm = Host(hub: hub) { vm in
            vm.effect { [unowned vm] () -> (() -> Void)? in
                let n = vm.n
                if n == 0 { vm.n = 1 }
                opened.append(n)
                return { closed.append(n) }
            }
        }
        try vm.construct()
        try vm.destruct()
        XCTAssertEqual(opened.sorted(), [0, 1])
        XCTAssertEqual(closed.sorted(), [0, 1], "opened \(opened); closed \(closed)")
    }

    func testR12_9_anImmediateHandlerThatWritesWhatItsSelectReadsIsNotReentered() throws {
        // R12.4, R12.9; ports attack-r1-reentrancy.test.ts R4
        var log: [String] = []
        let vm = Host(hub: hub) { vm in
            vm.reaction(
                { [unowned vm] in vm.n },
                { [unowned vm] value, _ in
                    log.append("enter:\(value)")
                    if value == 0 { vm.n = 1 }
                    log.append("exit:\(value)")
                }, immediate: true)
        }
        try vm.construct()
        XCTAssertEqual(log, ["enter:0", "exit:0", "enter:1", "exit:1"])
    }

    func testR12_9_aStartInsideADrainRunsAtItsCallSiteAndIsNeverQueued() throws {
        // R12.9: a start is one drain entry that runs synchronously, also
        // while a drain is active
        let vm = Host(hub: hub)
        try vm.construct()
        let trigger = Host("trigger", hub: hub)
        var log: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === trigger }
            .sink { _ in
                log.append("before")
                vm.effect { log.append("run") }
                log.append("after")
            }
        trigger.n = 1
        XCTAssertEqual(log, ["before", "run", "after"])
        observer.cancel()
    }

    func testR13_1_aStartThatOverflowsLeavesTheReactionRegisteredAndTheConstructCompletes()
        throws
    {
        // R9.6, R12.9, R13.1 step 5: Swift reports the overflow and does not
        // throw it (§4.5), so the construct completes, and the reaction stays
        // registered and active
        Reactive.developmentDiagnostics = true
        var runs = 0
        let vm = Host("runaway", hub: hub) { vm in
            vm.effect { [unowned vm] in
                runs += 1
                if vm.n < 20_000 { vm.n += 1 }
            }
        }
        try vm.construct()
        XCTAssertEqual(vm.status, .constructed)
        XCTAssertEqual(overflows.all.count, 1)
        let entries = try XCTUnwrap(overflows.all.first?.messageTypes)
        XCTAssertTrue(
            entries.contains { $0.hasPrefix("Host(runaway):effect#") }, "\(entries)")
        XCTAssertEqual(runs, 10_001, "the start and 10,000 runs")
        vm.n = 19_999
        XCTAssertEqual(runs, 10_003, "the effect runs again at its next input change")
        XCTAssertEqual(overflows.all.count, 1)
    }

    // ── Writes during the drain (attack-r1) ─────────────────────────────

    func testR9_3_aHubObserverThatWritesDuringADeliveryKeepsTheDrainFifoAndLossless() throws {
        // R9.3, R9.4; ports attack-r1-reentrancy.test.ts R5
        final class Doubler: ComponentVM {
            @Observed var a = 0
            @Computed(\Doubler.doubleValue) var double: Int
            private var doubleValue: Int { a * 2 }
        }
        let vm = Doubler(name: "doubler", hub: hub, dispatcher: ImmediateDispatcher.shared)
        Reactive.activate(vm)
        var seen: [String] = []
        // One subscription plays both observers, in a fixed order: the first
        // writes, the second reads.
        let observers = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === vm }
            .sink {
                if $0.propertyName == "a" && vm.a == 1 { vm.a = 2 }
                seen.append("\($0.propertyName)=\(vm.a)/\(vm.double)")
            }
        vm.a = 1
        XCTAssertEqual(seen, ["a=2/4", "double=2/4", "a=2/4", "double=2/4"])
        observers.cancel()
    }

    /// The events of a source write through an effect that writes `mirror`
    /// and then reads a computed over it.
    private func mirrorRun() throws -> [String] {
        final class Mirror: ComponentVM {
            @Observed var source = 0
            @Observed var mirror = 0
            @Computed(\Mirror.mirrorTextValue) var mirrorText: String
            var events: [String] = []
            private var mirrorTextValue: String { "m\(mirror)" }
        }
        let vm = Mirror(name: "mirror", hub: hub, dispatcher: ImmediateDispatcher.shared)
        vm.effect { [unowned vm] in
            vm.mirror = vm.source * 2
            // Read after the write: the run sees the settled value.
            vm.events.append("effect:\(vm.mirrorText)")
        }
        try vm.construct()
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === vm }
            .sink { vm.events.append("hub:\($0.propertyName)") }
        vm.events = []
        vm.source = 3
        observer.cancel()
        return vm.events
    }

    func testR12_9_insideARunAWriteSettlesAtOnceAndIsAnnouncedAfterTheRun() throws {
        // R9.3, R12.9; ports attack-r1-reentrancy.test.ts R6a
        XCTAssertEqual(
            Array(try mirrorRun().prefix(4)),
            ["hub:source", "effect:m6", "hub:mirror", "hub:mirrorText"])
    }

    func testR9_2_anEffectThatWritesAndThenReadsTheFreshValueRunsOncePerCause() throws {
        // R9.2; ports attack-r1-reentrancy.test.ts R6b
        XCTAssertEqual(
            try mirrorRun(), ["hub:source", "effect:m6", "hub:mirror", "hub:mirrorText"])
    }

    func testR9_3_aCanExecuteChangedListenerThatWritesWhatThePredicateReadsConverges() {
        // R9.3, R10.2, R10.3 (phase 4, #2140); ports
        // attack-r1-reentrancy.test.ts R7: each raise is a drain entry, so
        // the listener's write appends the next raise and the raises run at
        // one stack depth
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        let vm = Host(hub: hub)
        let step = vm.relayCommand({}, canExecute: { [unowned vm] in vm.n < 3 })
        var depths: [Int] = []
        let listener = step.canExecuteChanged.sink { [unowned vm] in
            depths.append(Thread.callStackSymbols.count)
            if step.canExecute() { vm.n += 1 }
        }
        XCTAssertTrue(step.canExecute())

        vm.n = 1
        XCTAssertEqual(vm.n, 3)
        XCTAssertEqual(depths.count, 3)
        XCTAssertEqual(Set(depths).count, 1, "stack depths \(depths)")
        listener.cancel()
    }

    // ── Custom equalities (attack-r2) ───────────────────────────────────

    func testR6_10_aCustomEqualityThatWritesAnotherViewModelsStateDoesNotReenterTheSettle()
        throws
    {
        // R6.10, R16.7; ports attack-r2-reentrancy.test.ts RR1. A setter
        // write inside an equality traps in Swift (§4.5), so the equality
        // uses the throwing form, which the equality context refuses.
        final class Audit: ComponentVM {
            @Observed var comparisons = 0
            var refusals = 0
            func count() {
                do {
                    try Reactive.set(\Audit._comparisons, on: self, to: comparisons + 1)
                } catch {
                    refusals += 1
                }
            }
        }
        final class Source: ComponentVM {
            @Observed var level = 1.0
            @Computed var rounded: Int

            init(audit: Audit, hub: MessageHubProtocol) {
                _rounded = Computed(\Source.roundedValue) { a, b in
                    audit.count()
                    return a == b
                }
                super.init(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared)
            }

            private var roundedValue: Int { Int(level.rounded()) }
        }
        let audit = Audit(name: "audit", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let source = Source(audit: audit, hub: hub)
        Reactive.activate(source)
        let names = reactiveHubLog(hub)
        source.level = 2
        XCTAssertEqual(names.items, ["source.level", "source.rounded"], "each change once")
        XCTAssertGreaterThan(audit.refusals, 0)
        XCTAssertEqual(audit.comparisons, 0)
    }

    func testR6_10_aStateEqualitysReadsAreNoDependenciesOfTheEffectThatWritesTheState() throws {
        // R5.5, R6.10; ports attack-r2-reentrancy.test.ts RR2
        final class Settings: ComponentVM {
            @Observed var tolerance = 0.5
        }
        final class Display: ComponentVM {
            @Observed var shown: Double
            var runs = 0

            init(settings: Settings, sensor: Host, hub: MessageHubProtocol) {
                _shown = Observed(wrappedValue: 0) { abs($0 - $1) < settings.tolerance }
                super.init(name: "display", hub: hub, dispatcher: ImmediateDispatcher.shared)
                effect { [unowned self] in
                    runs += 1
                    // The equality runs inside this write.
                    shown = Double(sensor.n)
                }
            }
        }
        let settings = Settings(name: "settings", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let sensor = Host("sensor", hub: hub)
        sensor.n = 1
        let display = Display(settings: settings, sensor: sensor, hub: hub)
        try display.construct()
        XCTAssertEqual(display.runs, 1)
        settings.tolerance = 0.1
        XCTAssertEqual(display.runs, 1, "the tolerance ran an effect that reads only sensor.n")
        sensor.n = 3
        XCTAssertEqual(display.runs, 2)
    }

    // ── Writes made during a drain (attack-r2) ──────────────────────────

    func testR12_11_aReactionDeliversEachWriteAtTopLevelAndSamplesTwoWritesDuringADrainOnce()
        throws
    {
        // R9.4, R12.11; ports attack-r2-reentrancy.test.ts RR3
        func toggle(_ name: String) -> Host {
            Host(name, hub: hub) { vm in
                vm.reaction({ [unowned vm] in vm.n }) { [unowned vm] value, previous in
                    vm.log.append("\(previous)->\(value)")
                }
            }
        }
        let top = toggle("top")
        try top.construct()
        top.n = 1
        top.n = 0
        let nested = toggle("nested")
        try nested.construct()
        let trigger = Host("trigger", hub: hub)
        let writer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === trigger }
            .sink { _ in
                nested.n = 1
                nested.n = 0
            }
        let nestedNames = ReactiveLog<String>()
        names(of: nested, into: nestedNames)
        trigger.n = 1
        XCTAssertEqual(top.log, ["0->1", "1->0"])
        XCTAssertEqual(nested.log, [], "the reaction sampled the final value once")
        XCTAssertEqual(nestedNames.items, ["n", "n"], "the announcements are lossless")
        writer.cancel()
    }

    func testR9_3_aHubObserverThatWritesDuringADrainReadsAnotherViewModelsComputedFresh() throws {
        // R6.4, R9.3; ports attack-r2-reentrancy.test.ts RR4
        final class View: ComponentVM {
            let source: Host
            @Computed(\View.textValue) var text: String
            init(source: Host, hub: MessageHubProtocol) {
                self.source = source
                super.init(name: "view", hub: hub, dispatcher: ImmediateDispatcher.shared)
            }
            private var textValue: String { "n=\(source.n)" }
        }
        let source = Host("source", hub: hub)
        let view = View(source: source, hub: hub)
        Reactive.activate(view)
        let trigger = Host("trigger", hub: hub)
        var reads: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === trigger }
            .sink { _ in
                source.n = 5
                reads.append(view.text)
            }
        trigger.n = 1
        XCTAssertEqual(reads, ["n=5"])
        observer.cancel()
    }

    // ── Reactions registered from inside a reaction (attack-r2) ─────────

    func testR12_10_anEffectThatRegistersAnEffectOnEachRunKeepsOnlyTheInnerEffectOfItsLatestRun()
        throws
    {
        // R12.10; ports attack-r2-reentrancy.test.ts RR5
        final class Moded: Host {
            @Observed var mode = "a"
            var inner: [String] = []
        }
        let host = Moded(hub: hub)
        host.effect { [unowned host] in
            let mode = host.mode
            host.effect { [unowned host] in
                _ = host.n
                host.inner.append(mode)
            }
        }
        try host.construct()
        host.mode = "b"
        host.mode = "c"
        host.inner = []
        host.n = 1
        XCTAssertEqual(host.inner, ["c"], "the inner effects of earlier runs were removed")
    }
}
