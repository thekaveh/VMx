//
// ChoiceStateTests.swift — CHOICE-001..CHOICE-005, and the edge cases of
// spec/14-capabilities.md §5 that no conformance ID covers.
//
// See spec/12-conformance.md §34 and ADR-0449.
//
import Combine
import XCTest

@testable import VMx

final class ChoiceStateTests: XCTestCase {
    private var cancellables = Set<AnyCancellable>()
    private let values = ["a", "b", "c"]

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    /// The values of the rows for which `flag` is true.
    private func rows(
        _ choice: ChoiceState<String>, with flag: KeyPath<ChoiceOption<String>, Bool>
    ) -> [String] {
        choice.options.filter { $0[keyPath: flag] }.map(\.value)
    }

    /// CHOICE-001 — ChoiceState starts at the first value or at a valid initial value
    func testChoice001StartsAtTheFirstOrTheInitialValue() throws {
        var list = values
        let first = try ChoiceState(list)
        let second = try ChoiceState(list, initial: "b", enabled: { $0 != "b" })
        list.append("d")
        list[0] = "z"

        XCTAssertEqual(first.current, "a")
        XCTAssertEqual(second.current, "b")
        XCTAssertEqual(first.values, ["a", "b", "c"])
        XCTAssertEqual(second.values, ["a", "b", "c"])

        XCTAssertThrowsError(try ChoiceState([String]())) {
            XCTAssertEqual($0 as? ChoiceStateError, .noValues)
        }
        XCTAssertThrowsError(try ChoiceState(["a", "b", "a"])) {
            XCTAssertEqual($0 as? ChoiceStateError, .duplicateValue)
        }
        XCTAssertThrowsError(try ChoiceState(values, initial: "z")) {
            XCTAssertEqual($0 as? ChoiceStateError, .unknownInitialValue)
        }
    }

    /// CHOICE-002 — ChoiceState emits once per effective selection, in order
    func testChoice002EmitsOncePerEffectiveSelectionInOrder() throws {
        let choice = try ChoiceState(["a", "b", "c", "d"], enabled: { $0 != "d" })
        var first: [String] = []
        var second: [String] = []
        var currentInside: [String] = []
        // Combine does not deliver in subscription order, so the subscriber that
        // receives "c" first makes the re-entrant selection.
        let react: (String) -> Void = { value in
            guard value == "c", currentInside.isEmpty else { return }
            choice.select("a")
            // The state changes at once; only the delivery waits.
            currentInside.append(choice.current)
        }
        choice.currentChanged
            .sink {
                first.append($0)
                react($0)
            }
            .store(in: &cancellables)
        choice.currentChanged
            .sink {
                second.append($0)
                react($0)
            }
            .store(in: &cancellables)

        XCTAssertEqual([first, second], [[], []])
        XCTAssertEqual(
            ["a", "b", "c", "d", "z"].map(choice.canSelect), [true, true, true, false, false])

        for value in ["b", "b", "z", "d"] { choice.select(value) }
        XCTAssertEqual(choice.current, "b")
        XCTAssertEqual([first, second], [["b"], ["b"]])

        choice.select("c")
        XCTAssertEqual(first, ["b", "c", "a"])
        XCTAssertEqual(second, ["b", "c", "a"])
        XCTAssertEqual(currentInside, ["a"])
        XCTAssertEqual(choice.current, "a")
    }

    /// CHOICE-003 — ChoiceState option rows describe the values around the current one
    func testChoice003RowsDescribeTheValuesAroundTheCurrentOne() throws {
        var disabled: Set = ["c"]
        let choice = try ChoiceState(
            values, initial: "b", label: { $0.uppercased() }, enabled: { !disabled.contains($0) })

        XCTAssertEqual(choice.options.map(\.value), ["a", "b", "c"])
        XCTAssertEqual(choice.options.map(\.label), ["A", "B", "C"])
        XCTAssertEqual(rows(choice, with: \.isCurrent), ["b"])
        XCTAssertEqual(rows(choice, with: \.isEnabled), ["a", "b"])
        XCTAssertEqual(rows(choice, with: \.isBeforeCurrent), ["a"])
        XCTAssertEqual(rows(choice, with: \.isAfterCurrent), ["c"])

        choice.select("a")
        XCTAssertEqual(rows(choice, with: \.isCurrent), ["a"])
        XCTAssertEqual(rows(choice, with: \.isBeforeCurrent), [])
        XCTAssertEqual(rows(choice, with: \.isAfterCurrent), ["b"])

        disabled = []
        choice.select("c")
        XCTAssertEqual(rows(choice, with: \.isCurrent), ["c"])
        XCTAssertEqual(rows(choice, with: \.isBeforeCurrent), ["b"])
        XCTAssertEqual(rows(choice, with: \.isAfterCurrent), [])

        disabled = ["c"]
        XCTAssertEqual(choice.current, "c")
        // A row has value equality.
        XCTAssertEqual(
            choice.options.last,
            ChoiceOption(
                value: "c", label: "C", isCurrent: true, isEnabled: false,
                isBeforeCurrent: false, isAfterCurrent: false))

        XCTAssertEqual(try ChoiceState(values).options.map(\.label), ["a", "b", "c"])
    }

    /// CHOICE-004 — The ChoiceState select command selects its parameter
    ///
    /// A Swift subscriber cannot fail, so an ordinary one stands first.
    func testChoice004TheSelectCommandSelectsItsParameter() throws {
        let choice = try ChoiceState(values, enabled: { $0 != "c" })
        var delivered: [String] = []
        choice.currentChanged.sink { delivered.append($0) }.store(in: &cancellables)
        let command = choice.selectCommand
        var raised = 0
        command.canExecuteChanged.sink { raised += 1 }.store(in: &cancellables)

        for value in ["a", "b", "c", "z"] {
            XCTAssertEqual(command.canExecute(value), choice.canSelect(value), value)
        }
        XCTAssertEqual(["a", "b", "c", "z"].map(command.canExecute), [true, true, false, false])

        for value in ["c", "z", "a"] { command.execute(value) }
        XCTAssertEqual(choice.current, "a")
        XCTAssertEqual(raised, 0)

        command.execute("b")
        XCTAssertEqual(choice.current, "b")
        XCTAssertEqual(raised, 1)

        choice.select("a")
        XCTAssertEqual(choice.current, "a")
        XCTAssertEqual(raised, 2)
        XCTAssertEqual(delivered, ["b", "a"])
        XCTAssertIdentical(choice.selectCommand, command)
    }

    /// CHOICE-005 — ChoiceState disposal completes the stream once and makes it inert
    func testChoice005DisposalCompletesTheStreamOnceAndMakesTheHelperInert() throws {
        let choice = try ChoiceState(values, initial: "b")
        let command = choice.selectCommand
        var log: [String] = []
        choice.currentChanged
            .sink(receiveCompletion: { _ in log.append("completed") }) { log.append($0) }
            .store(in: &cancellables)

        choice.dispose()
        choice.dispose()
        choice.select("c")
        command.execute("c")

        XCTAssertEqual(log, ["completed"])
        XCTAssertEqual(choice.current, "b")
        XCTAssertEqual(choice.values, ["a", "b", "c"])
        XCTAssertFalse(choice.canSelect("c"))
        XCTAssertFalse(command.canExecute("c"))
        XCTAssertEqual(rows(choice, with: \.isEnabled), [])

        var late: [String] = []
        choice.currentChanged
            .sink(receiveCompletion: { _ in late.append("completed") }) { late.append($0) }
            .store(in: &cancellables)
        XCTAssertEqual(late, ["completed"])

        let unread = try ChoiceState(values)
        unread.dispose()
        let inert = unread.selectCommand
        inert.execute("b")
        XCTAssertFalse(inert.canExecute("b"))
        XCTAssertEqual(unread.current, "a")
        XCTAssertIdentical(unread.selectCommand, inert)
    }

    // ── Edge cases ──────────────────────────────────────────────────────

    func testEnabledCanSelectOrDispose() throws {
        var react: () -> Void = {}
        let choice = try ChoiceState(
            values,
            enabled: { _ in
                let run = react
                react = {}
                run()
                return true
            })
        var seen: [String] = []
        choice.currentChanged.sink { seen.append($0) }.store(in: &cancellables)

        react = { choice.select("b") }
        choice.select("b")
        XCTAssertEqual(seen, ["b"], "the inner call selected it")

        react = { choice.dispose() }
        choice.select("c")
        XCTAssertEqual(choice.current, "b")
        react = {}
    }

    func testASubscriberCanDisposeTheHelperDuringADelivery() throws {
        // spec/14 §5.5 rule 4: a value that waits is not delivered.
        let choice = try ChoiceState(values)
        var log: [String] = []
        choice.currentChanged
            .sink(receiveCompletion: { _ in log.append("completed") }) { value in
                log.append(value)
                choice.select("c")
                choice.dispose()
            }
            .store(in: &cancellables)

        choice.select("b")
        XCTAssertEqual(log, ["b", "completed"])
        XCTAssertEqual(choice.current, "c")
    }

    func testTheCommandDoesNotKeepTheHelperAlive() throws {
        var choice: ChoiceState<String>? = try ChoiceState(values)
        weak var released = choice
        let command = choice?.selectCommand
        choice = nil
        XCTAssertNil(released)
        XCTAssertEqual(command?.canExecute("b"), false)
    }

    func testAValueThatDoesNotEqualItselfIsNeverFound() throws {
        // spec/14 §5.1 rule 7.
        let choice = try ChoiceState([Double.nan, 1])
        XCTAssertFalse(choice.canSelect(.nan))
        XCTAssertEqual(choice.options.map(\.isCurrent), [true, false])
        choice.select(1)
        choice.select(.nan)
        XCTAssertEqual(choice.current, 1)
        XCTAssertThrowsError(try ChoiceState([1, Double.nan], initial: .nan))
    }
}
