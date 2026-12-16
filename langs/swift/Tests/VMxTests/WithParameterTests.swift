//
// WithParameter conformance tests — CMD-026.
//
// See spec/04-commands.md §9.5 and ADR-0329.
//
import Combine
import XCTest

@testable import VMx

final class WithParameterTests: XCTestCase {

    /// The source value, the received parameters and the notification count. A
    /// class, so the closures that capture it see every write.
    private final class State {
        var selected = "locked"
        var received: [String] = []
        var notes = 0
    }

    /// CMD-026 — `withParameter(_:_:)` reads its source at call time and composes with the wrappers.
    func testCmd026WithParameterReadsTheSourceAtCallTime() async throws {
        let state = State()
        let remove = RelayCommandOf<String>.builder()
            .predicate { $0 != "locked" }
            .task { state.received.append($0) }
            .build()
        let bound = withParameter(remove) { state.selected }
        let sink = bound.canExecuteChanged.sink { state.notes += 1 }

        XCTAssertFalse(bound.canExecute(), "CMD-026: the predicate reads the source at call time")

        state.selected = "beta"
        bound.execute()
        state.selected = "gamma"
        try await confirm(bound, { true }).executeAsync()
        XCTAssertEqual(
            state.received, ["beta", "gamma"],
            "CMD-026: each call runs the task with the source's value at that time")

        remove.raiseCanExecuteChanged()
        XCTAssertEqual(
            state.notes, 1,
            "CMD-026: a change raised on the parameterized command notifies the bound command once")

        bound.dispose()
        XCTAssertFalse(bound.canExecute(), "CMD-026: a disposed bound command is inert")
        remove.execute("delta")
        XCTAssertEqual(
            state.received, ["beta", "gamma", "delta"],
            "CMD-026: disposing the bound command leaves the parameterized command running")
        sink.cancel()
    }
}
