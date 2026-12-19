import Combine
//
// Background hook failures reach `backgroundErrors` (ADR-0409, spec/11 §2).
//
// A background construct or destruct hook runs after the call returns, so its
// error cannot reach the caller. The VM rolls back on the foreground
// (spec/02 §2.5), then sends the error on `backgroundErrors`, once.
// `ManualDispatcher` pumps the background and foreground work in order.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

final class BackgroundErrorsTests: XCTestCase {
    private struct Boom: Error {}

    private var hub: MessageHub!
    private var dispatcher: ManualDispatcher!
    private var events: [String] = []
    private var errors: [Error] = []
    private var finished = false
    private var cancellables: [AnyCancellable] = []

    override func setUp() {
        super.setUp()
        hub = MessageHub()
        dispatcher = ManualDispatcher()
        events = []
        errors = []
        finished = false
        cancellables = []
        cancellables.append(
            hub.messages
                .compactMap { $0 as? ConstructionStatusChangedMessage }
                .sink { [unowned self] message in
                    self.events.append("status:\(message.status)")
                }
        )
    }

    override func tearDown() {
        cancellables.forEach { $0.cancel() }
        cancellables = []
        super.tearDown()
    }

    /// Records each error and the completion of `vm.backgroundErrors`.
    private func observe(_ vm: ComponentVMBase) {
        cancellables.append(
            vm.backgroundErrors.sink(
                receiveCompletion: { [unowned self] _ in self.finished = true },
                receiveValue: { [unowned self] error in
                    self.errors.append(error)
                    self.events.append("error")
                }
            )
        )
    }

    private func backgroundVM(
        onConstruct: @escaping () throws -> Void = {},
        onDestruct: @escaping () throws -> Void = {}
    ) throws -> ComponentVM {
        try ComponentVM.builder()
            .name("bg")
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
            .onConstruct(onConstruct)
            .onDestruct(onDestruct)
            .build()
    }

    /// A failed background construct hook rolls the VM back to `.destructed`,
    /// then sends its error once.
    func testConstructHookFailureIsReportedOnceAfterRollback() throws {
        let vm = try backgroundVM(onConstruct: { throw Boom() })
        observe(vm)

        try vm.construct()
        XCTAssertEqual(vm.status, .constructing)
        dispatcher.flushBackground()
        XCTAssertTrue(errors.isEmpty)
        dispatcher.flushForeground()

        XCTAssertEqual(vm.status, .destructed)
        XCTAssertEqual(errors.count, 1)
        XCTAssertTrue(errors.first is Boom)
        XCTAssertEqual(events, ["status:constructing", "status:destructed", "error"])
        XCTAssertFalse(finished)
    }

    /// A failed background destruct hook rolls the VM back to `.constructed`,
    /// then sends its error once.
    func testDestructHookFailureIsReportedOnceAfterRollback() throws {
        let vm = try backgroundVM(onDestruct: { throw Boom() })
        try vm.construct()
        dispatcher.flushBackground()
        dispatcher.flushForeground()
        XCTAssertEqual(vm.status, .constructed)
        observe(vm)
        events = []

        try vm.destruct()
        dispatcher.flushBackground()
        XCTAssertTrue(errors.isEmpty)
        dispatcher.flushForeground()

        XCTAssertEqual(vm.status, .constructed)
        XCTAssertEqual(errors.count, 1)
        XCTAssertTrue(errors.first is Boom)
        XCTAssertEqual(events, ["status:destructing", "status:constructed", "error"])
    }

    /// A `dispose()` before the foreground rollback finishes the publisher,
    /// so the error is not sent.
    func testDisposeBeforeForegroundFlushFinishesWithoutError() throws {
        let vm = try backgroundVM(onConstruct: { throw Boom() })
        observe(vm)

        try vm.construct()
        dispatcher.flushBackground()
        vm.dispose()
        XCTAssertTrue(finished)
        dispatcher.flushForeground()

        XCTAssertEqual(vm.status, .disposed)
        XCTAssertTrue(errors.isEmpty)
    }

    /// A successful background hook sends nothing.
    func testSuccessfulBackgroundHookSendsNothing() throws {
        let vm = try backgroundVM()
        observe(vm)

        try vm.construct()
        dispatcher.flushBackground()
        dispatcher.flushForeground()
        try vm.destruct()
        dispatcher.flushBackground()
        dispatcher.flushForeground()

        XCTAssertEqual(vm.status, .destructed)
        XCTAssertTrue(errors.isEmpty)
    }

    /// A forwarding decorator returns the wrapped VM's publisher, because the
    /// wrapped VM runs the hooks.
    func testForwardingDecoratorReportsTheWrappedFailure() throws {
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("")
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
            .onConstruct { throw Boom() }
            .build()
        let wrapper = ForwardingComponentVM(inner)
        observe(wrapper)

        try wrapper.construct()
        dispatcher.flushBackground()
        dispatcher.flushForeground()

        XCTAssertEqual(wrapper.status, .destructed)
        XCTAssertEqual(errors.count, 1)
        XCTAssertTrue(errors.first is Boom)
    }
}
