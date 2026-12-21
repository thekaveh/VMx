//
// Trigger (f) of registered reactive state (phase 3b, #2135): a subscription
// to a hub helper that names a view-model as the sender activates it (R4.2 f,
// R4.5). The helper resolves a forwarding decorator to its innermost wrapped
// view-model (ADR-0233), whose cascade activates the decorators (R4.1, R3.8).
// Ports `attack-r2-ordering` OR1b. Native tracking is on in each test
// (`ReactiveNativeTestCase`).
//
import Combine
import Foundation
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

/// A registered computed over registered state.
private final class Labelled: ComponentVM {
    @Observed var base = 1
    @Computed(\Labelled.labelValue) var label: Int

    private var labelValue: Int { base * 10 }
}

/// An item whose computed derives from the `state` native node of a
/// resource it creates (OR1b).
private final class Item: ComponentVM {
    let query: AsyncResourceVM<String>
    @Computed(\Item.statusTextValue) var statusText: String

    init(_ name: String, hub: MessageHubProtocol) {
        query = AsyncResourceVM(
            name: "query", loader: { "data" }, hub: hub, dispatcher: immediate)
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var statusTextValue: String { query.state.status.rawValue }
}

final class ReactiveHubHelperActivationTests: ReactiveNativeTestCase {
    private let hub = MessageHub()
    private var subscriptions: [AnyCancellable] = []

    override func tearDown() {
        subscriptions.removeAll()
        super.tearDown()
    }

    func testWhenPropertyChangedActivatesTheSenderAtSubscription() {
        // R4.2 f, R4.5: the helper is cold; the subscription activates.
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))
        let names = ReactiveLog<String>()
        let labels = hub.whenPropertyChanged(labelled, "label")
        XCTAssertFalse(labelled._reactiveActivated, "making the publisher activates nothing")

        subscriptions.append(labels.sink { names.append($0.propertyName) })
        XCTAssertTrue(labelled._reactiveActivated)
        labelled.base = 2
        XCTAssertEqual(names.take(), ["label"], "the activated computed is announced")
    }

    func testTheManyNamesOverloadActivatesTheSender() {
        // R4.2 f
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))
        let names = ReactiveLog<String>()

        subscriptions.append(
            hub.whenPropertyChanged(labelled, "label", "base").sink {
                names.append($0.propertyName)
            }
        )
        XCTAssertTrue(labelled._reactiveActivated)
        labelled.base = 2
        XCTAssertEqual(names.take(), ["base", "label"])
    }

    func testPropertyValueChangedMessagesForActivatesTheSender() {
        // R4.2 f: through `whenPropertyChanged`.
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))
        let values = ReactiveLog<Int>()

        subscriptions.append(
            hub.propertyValueChangedMessagesFor(labelled, "label") { labelled.label }
                .sink { values.append($0) })
        XCTAssertTrue(labelled._reactiveActivated)
        labelled.base = 3
        XCTAssertEqual(values.take(), [30])
    }

    func testSubscribeValueActivatesTheSourceBeforeTheFirstSelectorCall() throws {
        // R4.2 f
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))
        let activatedAtCall = ReactiveLog<Bool>()
        let changes = ReactiveLog<String>()

        subscriptions.append(
            try subscribeValue(
                labelled,
                selector: { vm -> Int in
                    activatedAtCall.append(vm._reactiveActivated)
                    return vm.label
                },
                callback: { next, previous in changes.append("\(previous)->\(next)") }))
        XCTAssertEqual(activatedAtCall.take(), [true])
        labelled.base = 4
        XCTAssertEqual(changes.take(), ["10->40"])
    }

    func testADecoratorSenderActivatesItsInnermostViewModelAndTheCascadeItsDecorators() {
        // R4.2 f, R3.8, R4.1, ADR-0233
        let inner = keep(
            ComponentVMOf<String>(name: "inner", initialModel: "a", hub: hub, dispatcher: immediate)
        )
        let middle = keep(ForwardingComponentVM(inner))
        let outer = keep(ForwardingComponentVM(middle))
        XCTAssertIdentical(canonicalSenderIdentity(outer), inner)

        subscriptions.append(hub.whenPropertyChanged(outer, "model").sink { _ in })
        XCTAssertTrue(inner._reactiveActivated, "the innermost wrapped view-model")
        XCTAssertTrue(middle._reactiveActivated, "the cascade reaches the decorators")
        XCTAssertTrue(outer._reactiveActivated)
    }

    func testANonViewModelSenderActivatesNothing() {
        // R4.2 f: a collection names no view-model.
        let bystander = keep(Labelled(name: "bystander", hub: hub, dispatcher: immediate))
        let collection = ServicedObservableCollection<Int>(hub: hub)
        let received = ReactiveLog<String>()

        subscriptions.append(
            hub.messages(from: collection).sink { _ in received.append("message") })
        subscriptions.append(hub.whenPropertyChanged(collection, "count").sink { _ in })
        collection.append(1)
        XCTAssertEqual(received.take(), ["message"])
        XCTAssertFalse(bystander._reactiveActivated)
    }

    func testWithTheSwitchOffNoHelperActivates() throws {
        // R4.2 f, proposal §7.1: trigger (f) is behind the switch.
        Reactive.nativeTracking = false
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))

        subscriptions.append(hub.whenPropertyChanged(labelled, "label").sink { _ in })
        subscriptions.append(
            hub.whenPropertyChanged(labelled, "label", "base").sink { _ in })
        subscriptions.append(
            try subscribeValue(labelled, selector: { $0.base }, callback: { _, _ in }))
        XCTAssertFalse(labelled._reactiveActivated)
    }

    func testAWhenPropertyChangedObserverOfTheStateMessageReadsTheOwnersComputedFresh() async {
        // R15.2, R4.2 f: attack-r2-ordering OR1b. The observer subscribes
        // through the helper, which activates the resource.
        let item = keep(Item("item", hub: hub))
        Reactive.activate(item)
        let seen = ReactiveLog<String>()
        subscriptions.append(
            hub.whenPropertyChanged(item.query, "state").sink { _ in
                seen.append("state=\(item.query.state.status.rawValue) text=\(item.statusText)")
            })
        XCTAssertTrue(item.query._reactiveActivated)

        await item.query.load()
        XCTAssertEqual(seen.take(), ["state=Loading text=Loading", "state=Ready text=Ready"])
    }
}
