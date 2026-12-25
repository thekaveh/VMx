import Combine
//
// CommandWrapperDisposalTests — conformance tests CMDD-011, CMDD-012, CMDD-013
// and CMDD-019 (the wrapper disposal notification, #1459).
//
// Disposed CompositeCommand, DecoratorCommand, and ConfirmationDecoratorCommand
// are inert, and disposal during execution or a pending confirmation admits no
// later inner work (spec/04-commands.md §8.4, ADR-0134).
//
// Swift commands cannot throw from `execute()`, so CMDD-013's throwing-inner
// clause does not apply to Swift (spec/04-commands.md §8.4, ADR-0184). The
// post-action still runs from `DecoratorCommand`'s `defer` (ADR-0062 §2.5).
//
import XCTest

@testable import VMx

final class CommandWrapperDisposalTests: XCTestCase {

    // MARK: - Helpers

    private final class Recorder { var entries: [String] = [] }

    private enum TestError: Error { case confirm }

    /// A confirmation that stays pending until the test resolves it.
    private final class PendingConfirmation: @unchecked Sendable {
        let parked: XCTestExpectation
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Bool, Error>?
        private var outcome: Result<Bool, Error>?

        init(_ parked: XCTestExpectation) { self.parked = parked }

        func wait() async throws -> Bool {
            try await withCheckedThrowingContinuation { continuation in
                lock.lock()
                if let outcome {
                    lock.unlock()
                    continuation.resume(with: outcome)
                    return
                }
                self.continuation = continuation
                lock.unlock()
                parked.fulfill()
            }
        }

        func resolve(_ result: Result<Bool, Error>) {
            lock.lock()
            let continuation = self.continuation
            self.continuation = nil
            if continuation == nil { outcome = result }
            lock.unlock()
            continuation?.resume(with: result)
        }
    }

    private func makeCommand(label: String, into recorder: Recorder) -> RelayCommand {
        RelayCommand.builder()
            .task { recorder.entries.append(label) }
            .predicate { true }
            .build()
    }

    // MARK: - CMDD-011

    /// CMDD-011 — disposed composite and decorator commands are inert and leave their inner commands usable.
    func testCmdd011DisposedCompositeAndDecoratorAreInert() {
        let recorder = Recorder()
        let a = makeCommand(label: "a", into: recorder)
        let b = makeCommand(label: "b", into: recorder)
        let composite = CompositeCommand(a, b)
        composite.dispose()
        composite.dispose()

        XCTAssertFalse(composite.canExecute())
        composite.execute()
        XCTAssertEqual(recorder.entries, [])

        let inner = makeCommand(label: "inner", into: recorder)
        let decorator = DecoratorCommand(
            inner,
            preExecute: { recorder.entries.append("pre") },
            postExecute: { recorder.entries.append("post") },
            extraPredicate: {
                recorder.entries.append("predicate")
                return true
            }
        )
        decorator.dispose()
        decorator.dispose()

        XCTAssertFalse(decorator.canExecute())
        decorator.execute()
        XCTAssertEqual(recorder.entries, [])

        // The inner commands were not disposed and still execute directly.
        XCTAssertTrue(a.canExecute())
        XCTAssertTrue(b.canExecute())
        XCTAssertTrue(inner.canExecute())
        a.execute()
        b.execute()
        inner.execute()
        XCTAssertEqual(recorder.entries, ["a", "b", "inner"])
    }

    // MARK: - CMDD-012

    /// CMDD-012 — the confirmation wrapper re-checks disposal after the inner
    /// predicate, which may dispose it.
    func testCmdd012ConfirmationCanExecuteRechecksDisposal() {
        var wrapper: ConfirmationDecoratorCommand?
        let inner = RelayCommand.builder()
            .predicate {
                wrapper?.dispose()
                return true
            }
            .task {}
            .build()
        wrapper = ConfirmationDecoratorCommand(inner) { true }

        XCTAssertFalse(wrapper!.canExecute())
    }

    /// CMDD-012 — a disposed confirmation decorator never consults its confirm delegate.
    func testCmdd012DisposedConfirmationNeverConsultsConfirm() async throws {
        let recorder = Recorder()
        let confirms = Recorder()
        let command = ConfirmationDecoratorCommand(makeCommand(label: "inner", into: recorder)) {
            confirms.entries.append("confirm")
            return true
        }
        command.dispose()
        command.dispose()

        XCTAssertFalse(command.canExecute())
        try await command.executeAsync()
        let settled = expectation(description: "fire-and-forget flow settled")
        command.onExecuteSettledForTesting = { settled.fulfill() }
        command.execute()
        await fulfillment(of: [settled], timeout: hangGuard)

        XCTAssertEqual(confirms.entries, [])
        XCTAssertEqual(recorder.entries, [])
    }

    /// CMDD-012 — a fire-and-forget confirmation that resolves true or faults after disposal runs nothing and emits nothing on `errors`.
    func testCmdd012FireAndForgetConfirmationResolvingAfterDisposalRunsNothing() async throws {
        let outcomes: [(String, Result<Bool, Error>)] = [
            ("true", .success(true)),
            ("faulted", .failure(TestError.confirm)),
        ]
        for (label, outcome) in outcomes {
            let recorder = Recorder()
            let pending = PendingConfirmation(expectation(description: "confirm parked (\(label))"))
            let command = ConfirmationDecoratorCommand(makeCommand(label: "inner", into: recorder))
            {
                try await pending.wait()
            }
            let errors = Recorder()
            let completions = Recorder()
            let completed = expectation(description: "errors completed (\(label))")
            let subscription = command.errors.sink(
                receiveCompletion: { _ in
                    completions.entries.append("completed")
                    completed.fulfill()
                },
                receiveValue: { errors.entries.append(String(describing: $0)) }
            )
            let settled = expectation(description: "fire-and-forget flow settled (\(label))")
            command.onExecuteSettledForTesting = { settled.fulfill() }

            command.execute()
            await fulfillment(of: [pending.parked], timeout: hangGuard)
            command.dispose()
            await fulfillment(of: [completed], timeout: hangGuard)
            pending.resolve(outcome)
            await fulfillment(of: [settled], timeout: hangGuard)

            XCTAssertEqual(recorder.entries, [], label)
            XCTAssertEqual(errors.entries, [], label)
            XCTAssertEqual(completions.entries, ["completed"], label)
            subscription.cancel()
        }
    }

    /// CMDD-012 — a confirmation resolving true, false, or faulted after disposal runs nothing and emits nothing.
    func testCmdd012ConfirmationResolvingAfterDisposalRunsNothing() async throws {
        let outcomes: [(String, Result<Bool, Error>)] = [
            ("true", .success(true)),
            ("false", .success(false)),
            ("faulted", .failure(TestError.confirm)),
        ]
        for (label, outcome) in outcomes {
            let recorder = Recorder()
            let inner = makeCommand(label: "inner", into: recorder)
            let pending = PendingConfirmation(expectation(description: "confirm parked (\(label))"))
            let command = ConfirmationDecoratorCommand(inner) { try await pending.wait() }
            let errors = Recorder()
            let completed = expectation(description: "errors completed (\(label))")
            let subscription = command.errors.sink(
                receiveCompletion: { _ in completed.fulfill() },
                receiveValue: { errors.entries.append(String(describing: $0)) }
            )

            let awaited = Task { try await command.executeAsync() }
            await fulfillment(of: [pending.parked], timeout: hangGuard)
            command.dispose()
            await fulfillment(of: [completed], timeout: hangGuard)
            pending.resolve(outcome)
            let result = await awaited.result

            switch (outcome, result) {
            case (.failure, .failure), (.success, .success):
                break
            default:
                XCTFail(
                    "the awaited path must propagate exactly the confirmation's outcome (\(label))")
            }
            XCTAssertEqual(recorder.entries, [], label)
            XCTAssertEqual(errors.entries, [], label)
            inner.execute()
            XCTAssertEqual(recorder.entries, ["inner"], label)
            subscription.cancel()
        }
    }

    /// CMDD-012 — a confirmation resolving on another thread while the decorator is being disposed runs the inner command at most once and completes `errors` exactly once.
    /// Stress coverage only: it passes without the post-confirmation disposal re-check.
    /// `testCmdd012ConfirmationResolvingAfterDisposalRunsNothing` and
    /// `testCmdd012FireAndForgetConfirmationResolvingAfterDisposalRunsNothing` guard that re-check.
    func testCmdd012ConfirmationRacingDisposeOnAnotherThreadStaysConsistent() async throws {
        for iteration in 0..<50 {
            let recorder = Recorder()
            let inner = makeCommand(label: "inner", into: recorder)
            let pending = PendingConfirmation(
                expectation(description: "confirm parked (\(iteration))"))
            let command = ConfirmationDecoratorCommand(inner) { try await pending.wait() }
            let completions = Recorder()
            let subscription = command.errors.sink(
                receiveCompletion: { _ in completions.entries.append("completed") },
                receiveValue: { completions.entries.append("error: \($0)") }
            )

            let awaited = Task { try await command.executeAsync() }
            await fulfillment(of: [pending.parked], timeout: hangGuard)
            let resolver = Task.detached { pending.resolve(.success(true)) }
            command.dispose()
            await resolver.value
            _ = await awaited.result

            XCTAssertLessThanOrEqual(recorder.entries.count, 1, "iteration \(iteration)")
            XCTAssertEqual(completions.entries, ["completed"], "iteration \(iteration)")
            XCTAssertFalse(command.canExecute())
            subscription.cancel()
        }
    }

    /// CMDD-011 — disposing a wrapper leaves the inner command's `canExecuteChanged` publisher to its owner.
    func testCmdd011DisposalLeavesInnerChangePublisherToItsOwner() {
        let inner = RelayCommand.builder().task {}.build()
        var notifications = 0
        var completed = false
        let subscription = inner.canExecuteChanged.sink(
            receiveCompletion: { _ in completed = true },
            receiveValue: { notifications += 1 }
        )

        CompositeCommand(inner).dispose()
        DecoratorCommand(inner).dispose()
        ConfirmationDecoratorCommand(inner) { true }.dispose()
        inner.raiseCanExecuteChanged()

        XCTAssertEqual(notifications, 1)
        XCTAssertFalse(completed)
        subscription.cancel()
    }

    /// CMDD-011 — a disposed wrapper's own `canExecuteChanged` notifies once,
    /// completes, and forwards no later inner emission, as a disposed
    /// `RelayCommand` does (spec §8.4).
    func testCmdd011DisposedWrapperChangeStreamStopsAndCompletes() {
        let wrappers: [(String, (Command) -> (Command, () -> Void))] = [
            (
                "composite",
                {
                    let c = CompositeCommand($0)
                    return (c, c.dispose)
                }
            ),
            (
                "decorator",
                {
                    let d = DecoratorCommand($0)
                    return (d, d.dispose)
                }
            ),
            (
                "confirmation",
                {
                    let d = ConfirmationDecoratorCommand($0) { true }
                    return (d, d.dispose)
                }
            ),
        ]
        for (label, make) in wrappers {
            let inner = RelayCommand.builder().task {}.build()
            let (wrapper, dispose) = make(inner)
            var values = 0
            var completed = false
            let early = wrapper.canExecuteChanged.sink(
                receiveCompletion: { _ in completed = true },
                receiveValue: { values += 1 }
            )
            inner.raiseCanExecuteChanged()
            XCTAssertEqual(values, 1, "\(label) forwards before disposal")

            dispose()
            XCTAssertEqual(values, 2, "\(label) notifies once at disposal")
            XCTAssertTrue(completed, "\(label) completes at disposal")

            var lateValues = 0
            var lateCompleted = false
            let late = wrapper.canExecuteChanged.sink(
                receiveCompletion: { _ in lateCompleted = true },
                receiveValue: { lateValues += 1 }
            )
            inner.raiseCanExecuteChanged()
            dispose()
            XCTAssertEqual(values, 2, "\(label) forwards nothing after disposal")
            XCTAssertEqual(lateValues, 0, "\(label) late subscriber receives no value")
            XCTAssertTrue(lateCompleted, "\(label) late subscriber receives completion")
            early.cancel()
            late.cancel()
        }
    }

    // MARK: - CMDD-013

    /// CMDD-013 — a composite runs no later child after an earlier child disposes it.
    func testCmdd013CompositeRunsNoChildAfterDisposalByAnEarlierChild() {
        let recorder = Recorder()
        var composite: CompositeCommand?
        let first = RelayCommand.builder()
            .task {
                recorder.entries.append("first")
                composite?.dispose()
            }
            .build()
        composite = CompositeCommand(first, makeCommand(label: "second", into: recorder))

        composite?.execute()

        XCTAssertEqual(recorder.entries, ["first"])
    }

    /// CMDD-013 — a decorator disposed by its extra predicate runs neither hook nor inner command.
    func testCmdd013DecoratorDisposedByItsPredicateRunsNothing() {
        let recorder = Recorder()
        var decorator: DecoratorCommand?
        decorator = DecoratorCommand(
            makeCommand(label: "inner", into: recorder),
            preExecute: { recorder.entries.append("pre") },
            postExecute: { recorder.entries.append("post") },
            extraPredicate: {
                decorator?.dispose()
                return true
            }
        )

        decorator?.execute()

        XCTAssertEqual(recorder.entries, [])
    }

    /// CMDD-013 — a decorator disposed by its pre-action skips the inner command but still runs post once.
    func testCmdd013DecoratorDisposedByItsPreActionStillRunsPostOnce() {
        let recorder = Recorder()
        var decorator: DecoratorCommand?
        decorator = DecoratorCommand(
            makeCommand(label: "inner", into: recorder),
            preExecute: {
                recorder.entries.append("pre")
                decorator?.dispose()
            },
            postExecute: { recorder.entries.append("post") }
        )

        decorator?.execute()
        decorator?.execute()

        XCTAssertEqual(recorder.entries, ["pre", "post"])
    }

    // MARK: - CMDD-019 disposal notification (#1459)

    private func assertDisposalNotifiesOnce(
        _ wrapper: Command,
        inner: RelayCommand,
        dispose: () -> Void
    ) {
        var wrapperSeen = 0
        var innerSeen = 0
        let wrapperCancel = wrapper.canExecuteChanged.sink {
            wrapperSeen += 1
            XCTAssertFalse(wrapper.canExecute())
        }
        let innerCancel = inner.canExecuteChanged.sink { innerSeen += 1 }

        dispose()
        dispose()

        XCTAssertEqual(wrapperSeen, 1)
        XCTAssertEqual(innerSeen, 0)
        wrapperCancel.cancel()
        innerCancel.cancel()
    }

    /// CMDD-019 — Disposing a live wrapper notifies the wrapper's
    /// `canExecuteChanged` subscribers once; a second dispose and the inner
    /// command's subscribers receive nothing (ADR-0222).
    func testCmdd019WrapperDisposalNotifiesWrapperSubscribersOnce() {
        let recorder = Recorder()
        let compositeInner = makeCommand(label: "c", into: recorder)
        let composite = CompositeCommand(compositeInner)
        assertDisposalNotifiesOnce(composite, inner: compositeInner) { composite.dispose() }

        let decoratorInner = makeCommand(label: "d", into: recorder)
        let decorator = DecoratorCommand(decoratorInner)
        assertDisposalNotifiesOnce(decorator, inner: decoratorInner) { decorator.dispose() }

        let confirmationInner = makeCommand(label: "f", into: recorder)
        let confirmation = ConfirmationDecoratorCommand(confirmationInner) { true }
        assertDisposalNotifiesOnce(confirmation, inner: confirmationInner) {
            confirmation.dispose()
        }
    }

    /// CMDD-019 — Disposing an inner `AsyncRelayCommand` leaves the wrapper's
    /// `canExecuteChanged` publisher open: it relays the inner disposal
    /// notification and does not complete.
    func testCmdd019InnerDisposalDoesNotCompleteTheWrapperPublisher() {
        let wrappers: [(String, (AsyncRelayCommand) -> Command)] = [
            ("composite", { CompositeCommand($0) }),
            ("decorator", { DecoratorCommand($0) }),
            ("confirmation", { ConfirmationDecoratorCommand($0) { true } }),
        ]
        for (name, wrap) in wrappers {
            let inner = AsyncRelayCommand.builder().task {}.build()
            let wrapper = wrap(inner)
            var values = 0
            var completions = 0
            let subscription = wrapper.canExecuteChanged.sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { values += 1 }
            )

            inner.dispose()

            XCTAssertEqual(values, 1, name)
            XCTAssertEqual(completions, 0, name)
            subscription.cancel()
        }
    }

    // MARK: - CMDD-023

    /// CMDD-023 — the post-action runs once, after the inner command, for an admitted pair.
    /// Swift commands cannot throw (ADR-0184), so the error-precedence rule is not
    /// observable here; this test records the order of the three steps only.
    func testCmdd023PostRunsOnceAfterTheInnerCommand() {
        let recorder = Recorder()
        let decorator = DecoratorCommand(
            makeCommand(label: "inner", into: recorder),
            preExecute: { recorder.entries.append("pre") },
            postExecute: { recorder.entries.append("post") }
        )

        decorator.execute()

        XCTAssertEqual(recorder.entries, ["pre", "inner", "post"])
    }
}
