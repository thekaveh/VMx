//
// Library operations and sends of the library classes that are not
// view-models (phase 3b, #2135): a mutation runs untracked and is refused
// inside an evaluation frame before it changes anything (R5.7, R16.7); its
// deliveries run untracked (R5.8); and the sends of `FormVM`, the serviced
// collections and `ObservableDictionary` keep the queue order of other
// view-models' announcements (R9.8). Native tracking is on in each test
// (`ReactiveNativeTestCase`).
//
// A mutation that cannot throw traps inside an evaluation frame (§4.5), so
// XCTest cannot run it there; `Reactive.writeRefusal(_:)`, which every such
// mutation consults through `ReactiveLibrary.trap(_:)`, stands for them
// (ReactiveLibraryOperationTests).
//
import Combine
import Foundation
import XCTest

@testable import VMx

final class ReactiveObjectOperationTests: ReactiveNativeTestCase {
    private let hub = MessageHub()
    private var subscriptions: [AnyCancellable] = []

    override func tearDown() {
        subscriptions.removeAll()
        super.tearDown()
    }

    // ── Refusals (R5.7, R16.7) ──────────────────────────────────────────

    func testEveryThrowingMutationInsideAComputedThrowsAndChangesNothing() throws {
        // R5.7, R16.7
        let projections = ReactiveLog<String>()
        let keyed = KeyedServicedObservableCollection<String, String>(
            keyOf: { item in
                projections.append(item)
                return String(item.prefix(1))
            }, hub: hub)
        try keyed.append("a1")
        try keyed.append("b1")
        let serviced = ServicedObservableCollection<Int>(hub: hub)
        serviced.append(1)
        serviced.append(2)
        let dictionary = ObservableDictionary<String, Int, String>(hub: hub)
        let writes = ReactiveLog<Int>()
        let derived = DerivedProperty<Int>.from(
            Just(1).eraseToAnyPublisher(), { $0 },
            canSet: { _ in
                writes.append(-1)
                return true
            },
            setAction: { writes.append($0) })
        _ = projections.take()
        let operations: [(String, () throws -> Void)] = [
            ("keyed append", { try keyed.append("c1") }),
            ("keyed replace", { try keyed.replace(at: 0, with: "a2") }),
            ("keyed setAt", { try keyed.setAt(0, "a3") }),
            ("keyed replaceAll", { try keyed.replaceAll(["z1"]) }),
            ("keyed upsert", { try keyed.upsert("a9") }),
            ("keyed move", { try keyed.move(from: 0, to: 1) }),
            ("serviced move", { try serviced.move(from: 0, to: 1) }),
            ("dictionary add", { try dictionary.add("x", 1, "v") }),
            ("derived setValue", { try derived.setValue(5) }),
        ]
        let outcomes = ReactiveLog<String>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            for (name, operation) in operations {
                do {
                    try operation()
                    outcomes.append("\(name): ran")
                } catch ReactiveError.write {
                    outcomes.append("\(name): refused")
                } catch {
                    outcomes.append("\(name): \(error)")
                }
            }
            return 0
        }
        let log = reactiveMessageLog(hub)
        let local = ReactiveLog<String>()
        subscriptions.append(keyed.collectionChanged.sink { _ in local.append("keyed") })
        subscriptions.append(serviced.collectionChanged.sink { _ in local.append("serviced") })

        watcher.activate()
        XCTAssertEqual(outcomes.take(), operations.map { "\($0.0): refused" })
        XCTAssertThrowsError(try probe.readThrowing(), "the computed is in error state")
        XCTAssertEqual(log.take(), [], "nothing was published")
        XCTAssertEqual(local.take(), [])
        XCTAssertEqual(projections.take(), [], "no key was projected")
        XCTAssertEqual(writes.take(), [], "neither the validator nor the write-back ran")
        XCTAssertEqual(keyed.toArray(), ["a1", "b1"])
        XCTAssertEqual(serviced.toArray(), [1, 2])
        XCTAssertEqual(dictionary.size, 0)
        derived.dispose()
    }

    func testTheNonThrowingMutationsConsultTheRefusalCheck() throws {
        // R5.7, R16.7: outside every frame no operation is refused, inside a
        // computed the check that the trapping mutations make fails it.
        let changes = ChangeSet<String>()
        changes.markAdded("a")
        XCTAssertEqual(changes.count, 1, "outside a frame the mark runs")
        let refusals = ReactiveLog<String>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            if let refusal = Reactive.writeRefusal("markAdded(_:)") {
                refusals.append(refusal.description)
            }
            return 0
        }
        watcher.activate()

        XCTAssertEqual(
            refusals.take().map { $0.hasPrefix("markAdded(_:) inside an evaluation frame") }, [true]
        )
        XCTAssertThrowsError(try probe.readThrowing())
    }

    func testWithTheSwitchOffAMutationInsideAComputedRuns() throws {
        // R5.7, proposal §7.1: the switch keeps the library as it was.
        Reactive.nativeTracking = false
        let keyed = KeyedServicedObservableCollection<String, String>(
            keyOf: { String($0.prefix(1)) })
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            (try? keyed.append("a1")) == nil ? -1 : keyed.count
        }
        watcher.activate()

        XCTAssertEqual(probe.peek(), 1)
        XCTAssertEqual(keyed.toArray(), ["a1"])
    }

    // ── Untracked operations and deliveries (R5.7, R5.8) ────────────────

    func testTheObserversReadsDuringALibraryMutationAddNoDependencyToTheRun() throws {
        // R5.7, R5.8: an effect that mutates library objects whose
        // observers read state.
        let other = ReactiveTestVM("other", hub: hub)
        let x = other.state("x", 0)
        let selection = SelectionSet<String>()
        let list = ObservableList<Int>()
        let changes = ChangeSet<String>()
        let reads = ReactiveLog<Int>()
        subscriptions.append(selection.changed.sink { _ in reads.append(x.read()) })
        subscriptions.append(list.propertyChanged.sink { _ in reads.append(x.read()) })
        subscriptions.append(changes.pending.sink { _ in reads.append(x.read()) })
        let host = ReactiveTestVM("host", hub: hub)
        let runs = ReactiveLog<Int>()
        let effect = host.effectFrame {
            runs.append(1)
            _ = selection.toggle("a")
            list.append(1)
            changes.markChanged("k")
        }
        effect.start()
        XCTAssertEqual(runs.take(), [1])
        XCTAssertEqual(reads.take(), [0, 0, 0])

        try x.write(1)
        XCTAssertEqual(runs.take(), [], "the observers' reads are not the run's")
    }

    // ── Producer order (R9.8) ───────────────────────────────────────────

    /// Two view-models with one queued announcement each, `a.x` and then
    /// `b.y`; `send` runs while `a.x` is delivered locally. Returns the hub
    /// messages in delivery order.
    private func sendDuringTheDrain(_ send: @escaping () -> Void) throws -> [String] {
        let a = ReactiveTestVM("a", hub: hub)
        let x = a.state("x", 0)
        let b = ReactiveTestVM("b", hub: hub)
        let y = b.state("y", 0)
        subscriptions.append(a.onLocal { name in if name == "x" { send() } })
        let log = reactiveMessageLog(hub)
        try Reactive.change {
            try x.write(1)
            try y.write(1)
        }
        return log.take()
    }

    func testAServicedCollectionSendKeepsTheQueueOrderOfOtherViewModels() throws {
        // R9.8
        let collection = ServicedObservableCollection<Int>(hub: hub)
        XCTAssertEqual(
            try sendDuringTheDrain { collection.append(1) },
            ["a.x", "ServicedObservableCollection:CollectionChangedMessage<Int>", "b.y"])
    }

    func testAKeyedCollectionSendKeepsTheQueueOrderOfOtherViewModels() throws {
        // R9.8
        let collection = KeyedServicedObservableCollection<Int, Int>(keyOf: { $0 }, hub: hub)
        XCTAssertEqual(
            try sendDuringTheDrain { try? collection.append(1) },
            ["a.x", "KeyedServicedObservableCollection:CollectionChangedMessage<Int>", "b.y"])
    }

    func testAFormSendKeepsTheQueueOrderOfOtherViewModels() throws {
        // R9.8
        let form = FormVM(initial: "a", persister: { _ in }, hub: hub)
        XCTAssertEqual(
            try sendDuringTheDrain { form.setModel("b") }, ["a.x", "FormVM.model", "b.y"])
        form.dispose()
    }

    func testADictionarySendKeepsTheQueueOrderOfOtherViewModels() throws {
        // R9.8
        let dictionary = ObservableDictionary<String, Int, String>(hub: hub)
        XCTAssertEqual(
            try sendDuringTheDrain { dictionary.set("k", 1, "v") },
            [
                "a.x",
                "ObservableDictionary:CollectionChangedMessage<DictionaryEntry<String, Int, String>>",
                "b.y",
            ])
    }
}
