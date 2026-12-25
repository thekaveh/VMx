//
// Tracked predicates through the command combinators (phase 4, #2140): a
// `DecoratorCommand` raises once for a change of its extra predicate's input
// and forwards its inner command's raises; `CompositeCommand` and
// `ConfirmationDecoratorCommand` only forward (R10.8); a frame that calls a
// combinator's `canExecute()` follows its raises (R10.7). Ports the cases of
// the prototype's `fix-r2.test.ts` (the decorator case) and
// `attack-r2-commands.test.ts` (CM1 to CM4), and K4 of
// `attack-r1-commands.test.ts`, with an `AsyncResourceVM` that the item makes
// in place of `keyedResource` (#2155); each test names the rules it checks
// and the case it ports. The reports are in ReactiveDiagnosticsTests.
//
import Combine
import XCTest

@testable import VMx

/// A view-model that makes an `AsyncResourceVM` whose loader waits for
/// `release`, and keeps commands over it.
private final class Item: ComponentVM {
    let query: AsyncResourceVM<String>
    let release = AsyncStream<Void>.makeStream()
    var retry: Command!

    init(hub: MessageHubProtocol) {
        let stream = release.stream
        query = AsyncResourceVM(
            name: "query",
            loader: {
                for await _ in stream { break }
                return "data"
            }, hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        super.init(name: "item", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
    }

    /// Loads the query to Ready.
    func load() async {
        release.continuation.yield(())
        await query.load()
    }
}

final class ReactiveCommandCombinatorTests: ReactiveCommandTestCase {
    private let hub = MessageHub()

    func testR10_8_aDecoratorForwardsItsInnerRaiseOnceAndRaisesOnceForItsOwnPredicate() {
        // R10.8; ports fix-r2.test.ts "a decorator forwards its inner
        // command's raise once and raises once for its own predicate"
        let gate = keep(GateVM("gate", hub: hub))
        let other = keep(GateVM("other", hub: hub))
        let item = keep(
            ComponentVM(name: "item", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let save = item.relayCommand({}, canExecute: { gate.open })
        let guarded = wrapWith(save, predicate: { other.open })
        let counter = RaiseCounter(guarded) { _ = guarded.canExecute() }
        XCTAssertTrue(guarded.canExecute())
        XCTAssertEqual(guarded.dependencyCount, 1, "the extra predicate's reads only")

        other.open = false
        XCTAssertEqual(counter.count, 1, "the decorator's own predicate")
        gate.open = false
        XCTAssertEqual(counter.count, 2, "the inner command's raise, forwarded once")
    }

    func testR10_8_aComputedOverADecoratorReadsItsExtraPredicateButNotItsInnerCommand() {
        // R10.7, R10.8: the decorator evaluates its inner command untracked,
        // so a computed over the decorator follows an inner input only
        // through the forwarded raise, and an extra-predicate input directly
        let gate = keep(GateVM("gate", hub: hub))
        let other = keep(GateVM("other", hub: hub))
        let inner = RelayCommand.builder().predicate { gate.open }.build()
        let guarded = wrapWith(inner, predicate: { other.open })
        let vm = ReactiveTestVM("reader", hub: hub)
        let enabled = vm.computed("enabled") { guarded.canExecute() }
        vm.activate()
        let log = vm.names()
        let raises = RaiseCounter(guarded) { log.append("raise") }
        XCTAssertTrue(enabled.peek())
        func take() -> [String] { log.take().filter { $0 == "raise" || $0.hasPrefix("reader.") } }

        other.open = false
        XCTAssertEqual(take(), ["reader.enabled", "raise"], "announced in the write's own settle")
        other.open = true
        _ = take()
        gate.open = false
        XCTAssertEqual(take(), ["raise", "reader.enabled"], "announced after the forwarded raise")
        XCTAssertFalse(enabled.peek())
        XCTAssertEqual(raises.count, 3)
        guarded.dispose()
        inner.dispose()
    }

    func testR10_8_aDecoratorOverALibraryCommandIsRaisedWhenItsPredicatesStateChanges() async {
        // R10.8, R10.10; ports attack-r2-commands.test.ts CM1
        let gate = keep(GateVM(hub: hub))
        let item = keep(Item(hub: hub))
        item.retry = wrapWith(item.query.reloadCommand, predicate: { gate.open })
        await item.load()
        XCTAssertTrue(item.retry.canExecute())
        let counter = RaiseCounter(item.retry)

        gate.open = false
        XCTAssertFalse(item.retry.canExecute())
        XCTAssertEqual(counter.count, 1, "the bound control is told to re-query once")
    }

    func testR10_7_aHelperCommandOverALibraryCommandAndStateIsRaised() async {
        // R10.2, R10.7; ports attack-r2-commands.test.ts CM2
        let gate = keep(GateVM(hub: hub))
        let item = keep(Item(hub: hub))
        let query = item.query
        item.retry = item.asyncRelayCommand(
            { await query.reload() },
            canExecute: { query.reloadCommand.canExecute() && gate.open })
        await item.load()
        XCTAssertTrue(item.retry.canExecute())
        let counter = RaiseCounter(item.retry)

        gate.open = false
        XCTAssertEqual(counter.count, 1)
        XCTAssertFalse(item.retry.canExecute())
    }

    func testR10_7_aPredicateThatDelegatesToABuiltInCommandIsRaisedWhenTheBuiltInRaises() async {
        // R10.7, R10.10; ports attack-r1-commands.test.ts K4, driven with
        // `await query.load()`
        let item = keep(Item(hub: hub))
        let query = item.query
        item.retry = item.relayCommand(
            { Task { await query.reload() } },
            canExecute: { query.reloadCommand.canExecute() })
        let loading = expectation(description: "the Loading raise")
        loading.assertForOverFulfill = false
        let counter = RaiseCounter(item.retry) { loading.fulfill() }
        XCTAssertFalse(item.retry.canExecute(), "Idle: nothing to reload")

        let loaded = Task { await query.load() }
        await fulfillment(of: [loading], timeout: 5)
        XCTAssertEqual(counter.count, 1, "told to re-query when reloadCommand raises")
        // The view re-queries, which re-arms the tracked set (spec/04 §4).
        _ = item.retry.canExecute()
        item.release.continuation.yield(())
        await loaded.value
        XCTAssertEqual(counter.count, 2, "and again when the load completes")
        XCTAssertTrue(item.retry.canExecute())
    }

    func testR10_8_succeedWithForwardsEachTrackedRaiseOfItsHelperCommands() {
        // R10.8; ports attack-r2-commands.test.ts CM3
        let first = keep(GateVM("first", hub: hub))
        let second = keep(GateVM("second", hub: hub))
        let toolbar = keep(
            ComponentVM(name: "toolbar", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let a = toolbar.relayCommand({}, canExecute: { first.open })
        let b = toolbar.relayCommand({}, canExecute: { second.open })
        let both = succeedWith(a, b)
        let counter = RaiseCounter(both) { _ = both.canExecute() }
        XCTAssertTrue(both.canExecute())

        first.open = false
        second.open = false
        XCTAssertEqual(counter.count, 2)
    }

    func testR10_2_aPredicateOverAComputedOfAViewModelActivatedLaterKeepsRaising() {
        // R3.10, R4.4, R10.2; ports attack-r2-commands.test.ts CM4
        final class Source: ComponentVM {
            @Observed var n = 0
            @Computed(\Source.positiveValue) var positive: Bool
            private var positiveValue: Bool { n > 0 }
        }
        let source = keep(
            Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let consumer = keep(
            ComponentVM(name: "consumer", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let go = consumer.relayCommand({}, canExecute: { source.positive })
        let counter = RaiseCounter(go) { _ = go.canExecute() }
        XCTAssertFalse(go.canExecute(), "a plain call: the frame reads n")

        Reactive.activate(source)
        source.n = 1
        XCTAssertEqual(counter.count, 1)
        source.n = 2
        source.n = 0
        XCTAssertEqual(counter.count, 2, "positive stayed true at 2")
        XCTAssertFalse(go.canExecute())
    }

    func testR10_8_aConfirmationDecoratorForwardsTheTrackedAndTheImperativeRaise() {
        // R10.8: no frame of its own, so one raise for a change of the inner
        // predicate's input and one for the inner imperative raise
        final class Holder: ComponentVM {
            @Observed var x = 0
            lazy var inner = relayCommand({}, canExecute: { [unowned self] in x >= 0 })
        }
        let holder = keep(
            Holder(name: "holder", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let confirmed = ConfirmationDecoratorCommand(holder.inner, confirm: { true })
        let counter = RaiseCounter(confirmed)
        XCTAssertTrue(confirmed.canExecute())

        holder.x = 1
        XCTAssertEqual(counter.count, 1)
        holder.inner.raiseCanExecuteChanged()
        XCTAssertEqual(counter.count, 2)
        confirmed.dispose()
    }

    func testR10_7_aComputedOverAWrapperFollowsItsForwardedRaises() {
        // R10.7, R10.8: a frame that calls a wrapper's canExecute() records
        // the wrapper's raise node, which each forwarded send commits
        var ready = false
        let inner = RelayCommand.builder().predicate { ready }.build()
        let wrappers: [Command] = [
            wrapWith(inner), succeedWith(inner, RelayCommand.builder().predicate { false }.build()),
            ConfirmationDecoratorCommand(inner, confirm: { true }),
        ]
        let vm = ReactiveTestVM("reader")
        let enabled = wrappers.enumerated().map { index, wrapper in
            vm.computed("w\(index)") { wrapper.canExecute() }
        }
        vm.activate()
        XCTAssertEqual(enabled.map { $0.peek() }, [false, false, false])

        ready = true
        inner.raiseCanExecuteChanged()
        XCTAssertEqual(enabled.map { $0.peek() }, [true, true, true])
    }

    func testR10_9_aDisposedDecoratorRaisesNothingMoreAndKeepsNoEdge() {
        // R10.8, R10.9: the decorator's frame is released with it; the inner
        // command stays with its creator
        let gate = keep(GateVM(hub: hub))
        let inner = RelayCommand.builder().build()
        let guarded = wrapWith(inner, predicate: { gate.open })
        let counter = RaiseCounter(guarded)
        XCTAssertTrue(guarded.canExecute())
        XCTAssertEqual(gate.openNode.observerCount, 1)

        guarded.dispose()
        XCTAssertEqual(counter.count, 1, "the final notification")
        XCTAssertEqual(gate.openNode.observerCount, 0)
        gate.open = false
        inner.raiseCanExecuteChanged()
        XCTAssertEqual(counter.count, 1)
        XCTAssertTrue(inner.canExecute())
    }
}
