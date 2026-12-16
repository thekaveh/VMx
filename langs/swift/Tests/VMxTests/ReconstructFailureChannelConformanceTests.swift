//
// ReconstructFailureChannelConformanceTests — CVM-012: a failed built-in reconstruct is reported once on the
// command's `errors` channel, and `execute()` returns normally (spec/05-component-vm.md §5, ADR-0263).
//
// The first test uses a component, the second a composite with a child, and the third a successful reconstruct.
// The fourth covers the deferred construct phase: a background child settles after the destruct walk, and its
// failed construct phase reaches the same channel (ADR-0263 §2.2).
//
import Combine
import Foundation
import XCTest

@testable import VMx

final class ReconstructFailureChannelConformanceTests: XCTestCase {
    private struct HookError: Error {}

    /// CVM-012 — a component whose `onConstruct` throws on its second call: `execute()` returns normally, the
    /// subscriber to `errors` receives the hook's error exactly once, and the status is `.destructed`.
    func testCvm012FailedComponentReconstructReportsOnceOnCommandChannel() throws {
        var constructCalls = 0
        let vm = ComponentVM(
            name: "cvm012-component",
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                constructCalls += 1
                if constructCalls > 1 { throw HookError() }
            }
        )
        try vm.construct()
        let command = vm.reconstructCommand
        XCTAssertTrue(command.canExecute())

        var reported: [Error] = []
        let subscription = command.errors.sink { reported.append($0) }

        command.execute()

        XCTAssertEqual(
            constructCalls, 2, "execute() must run reconstruct, which calls onConstruct again")
        XCTAssertEqual(reported.count, 1)
        XCTAssertTrue(reported.first is HookError)
        XCTAssertEqual(vm.status, .destructed)
        _ = subscription
        vm.dispose()
    }

    /// CVM-012 — a composite with a child whose `onConstruct` throws on the child's second call: `execute()` returns
    /// normally, the subscriber to `errors` receives the failure exactly once, and the composite is `.destructed`.
    func testCvm012FailedContainerReconstructReportsOnceOnCommandChannel() throws {
        let hub = MessageHub()
        var childConstructCalls = 0
        let child = ComponentVM(
            name: "cvm012-child",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                childConstructCalls += 1
                if childConstructCalls > 1 { throw HookError() }
            }
        )
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("cvm012-composite")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .children { [child] }
            .build()
        try composite.construct()
        let command = composite.reconstructCommand
        XCTAssertTrue(command.canExecute())

        var reported: [Error] = []
        let subscription = command.errors.sink { reported.append($0) }

        command.execute()

        XCTAssertEqual(childConstructCalls, 2, "execute() must reconstruct the child as well")
        XCTAssertEqual(reported.count, 1)
        XCTAssertTrue(reported.first is HookError)
        XCTAssertEqual(composite.status, .destructed)
        _ = subscription
        composite.dispose()
    }

    /// CVM-012 — a component whose hooks succeed: `execute()` runs the reconstruct, and the `errors` channel reports
    /// nothing.
    func testCvm012SuccessfulReconstructReportsNothingOnCommandChannel() throws {
        var constructCalls = 0
        let vm = ComponentVM(
            name: "cvm012-success",
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onConstruct: { constructCalls += 1 }
        )
        try vm.construct()
        let command = vm.reconstructCommand

        var reported: [Error] = []
        let subscription = command.errors.sink { reported.append($0) }

        command.execute()

        XCTAssertEqual(constructCalls, 2, "execute() must run reconstruct")
        XCTAssertEqual(vm.status, .constructed)
        XCTAssertTrue(reported.isEmpty)
        _ = subscription
        vm.dispose()
    }

    /// CVM-012 — a composite whose destruct walk waits on a background child: the construct phase runs after that
    /// child settles, and its synchronous child fails on the second construct. The failure reaches the composite's
    /// `errors` channel exactly once, and the composite is `.destructed`.
    func testCvm012DeferredConstructFailureReportsOnceOnCommandChannel() throws {
        let hub = MessageHub()
        let dispatcher = ManualDispatcher()
        var syncConstructCalls = 0
        // The synchronous child comes first, so its construct fails before the background child is started.
        let sync = ComponentVM(
            name: "cvm012-sync",
            hub: hub,
            dispatcher: dispatcher,
            onConstruct: {
                syncConstructCalls += 1
                if syncConstructCalls > 1 { throw HookError() }
            }
        )
        let background = try ComponentVM.builder()
            .name("cvm012-background")
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
            .build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("cvm012-deferred-composite")
            .services(hub: hub, dispatcher: dispatcher)
            .children { [sync, background] }
            .build()
        try composite.construct()
        pump(dispatcher)
        XCTAssertEqual(composite.status, .constructed)

        let command = composite.reconstructCommand
        var reported: [Error] = []
        let subscription = command.errors.sink { reported.append($0) }

        command.execute()
        pump(dispatcher)

        XCTAssertEqual(
            syncConstructCalls, 2, "the deferred construct phase must reach the synchronous child")
        XCTAssertEqual(reported.count, 1)
        XCTAssertEqual(composite.status, .destructed)
        _ = subscription
        composite.dispose()
    }

    /// Runs background hooks and their foreground completions until quiescent.
    private func pump(_ dispatcher: ManualDispatcher) {
        for _ in 0..<10 {
            dispatcher.flushBackground()
            dispatcher.flushForeground()
        }
    }
}
