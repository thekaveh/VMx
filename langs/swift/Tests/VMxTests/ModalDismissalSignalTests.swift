import Combine
import XCTest

@testable import VMx

/// A presenter that keeps the open modals, the shape of a host modal stack.
private final class ModalStackPresenter {
    private(set) var openModals: [BasicModalVM<String>] = []

    func open(_ modal: BasicModalVM<String>) {
        openModals.append(modal)
    }

    func close(_ modal: BasicModalVM<String>) {
        openModals.removeAll { $0 === modal }
    }
}

final class ModalDismissalSignalTests: XCTestCase {
    /// DIA-014 — The dismissal signal fires inside Dismiss: the subscriber receives the result once, before `dismiss` returns, with `isDismissed` and `result` already set.
    func testDia014SignalFiresInsideDismissWithStateSet() {
        let presenter = ModalStackPresenter()
        let modal = BasicModalVM(cancellationResult: "cancel")
        presenter.open(modal)
        var deliveries: [String] = []
        var dismissedDuringDelivery: [Bool] = []
        var resultsDuringDelivery: [String?] = []
        var cancellables = Set<AnyCancellable>()

        modal.dismissed
            .sink { value in
                deliveries.append(value)
                dismissedDuringDelivery.append(modal.isDismissed)
                resultsDuringDelivery.append(modal.result)
                presenter.close(modal)
            }
            .store(in: &cancellables)

        modal.dismiss("accepted")

        XCTAssertEqual(deliveries, ["accepted"])
        XCTAssertEqual(dismissedDuringDelivery, [true])
        XCTAssertEqual(resultsDuringDelivery, ["accepted"])
        XCTAssertTrue(
            presenter.openModals.isEmpty, "the presenter drops the modal before dismiss returns")
    }

    /// DIA-014 — The signal completes after its one result, and a later Dismiss or Dispose delivers nothing.
    func testDia014SignalCompletesAndLaterDismissOrDisposeDeliversNothing() {
        let presenter = ModalStackPresenter()
        let modal = BasicModalVM(cancellationResult: "cancel")
        presenter.open(modal)
        var deliveries: [String] = []
        var completions = 0
        var cancellables = Set<AnyCancellable>()

        modal.dismissed
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { value in
                    deliveries.append(value)
                    presenter.close(modal)
                }
            )
            .store(in: &cancellables)

        modal.dismiss("first")
        modal.dismiss("second")
        modal.dispose()

        XCTAssertEqual(deliveries, ["first"])
        XCTAssertEqual(completions, 1)
        XCTAssertTrue(presenter.openModals.isEmpty)
    }

    /// DIA-014 — Dispose on an undismissed modal delivers the cancellation result through the signal.
    func testDia014DisposeOnUndismissedModalDeliversCancellationResult() {
        let presenter = ModalStackPresenter()
        let modal = BasicModalVM(cancellationResult: "cancel")
        presenter.open(modal)
        var deliveries: [String] = []
        var cancellables = Set<AnyCancellable>()

        modal.dismissed
            .sink { value in
                deliveries.append(value)
                presenter.close(modal)
            }
            .store(in: &cancellables)

        modal.dispose()

        XCTAssertEqual(deliveries, ["cancel"])
        XCTAssertTrue(modal.isDismissed)
        XCTAssertTrue(presenter.openModals.isEmpty)
    }

    /// DIA-015 — A subscriber that joins after the dismissal receives the stored result at once, then completion.
    func testDia015LateSubscriberReceivesStoredResultThenCompletion() {
        let modal = BasicModalVM(cancellationResult: "cancel")
        modal.dismiss("chosen")
        var deliveries: [String] = []
        var completions = 0
        var cancellables = Set<AnyCancellable>()

        modal.dismissed
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { deliveries.append($0) }
            )
            .store(in: &cancellables)

        XCTAssertEqual(deliveries, ["chosen"])
        XCTAssertEqual(completions, 1)
    }

    /// DIA-015 — A failing subscriber does not stop the next one. Swift subscribers cannot fail, so the first subscriber calls `dismiss` again from inside its delivery: the second still receives the first result, and both `dismiss` calls return normally.
    func testDia015ReentrantSubscriberDoesNotStopTheNextOne() {
        let modal = BasicModalVM(cancellationResult: "cancel")
        var firstDeliveries: [String] = []
        var secondDeliveries: [String] = []
        var cancellables = Set<AnyCancellable>()

        modal.dismissed
            .sink { value in
                firstDeliveries.append(value)
                modal.dismiss("reentrant")
            }
            .store(in: &cancellables)
        modal.dismissed
            .sink { secondDeliveries.append($0) }
            .store(in: &cancellables)

        modal.dismiss("accepted")

        XCTAssertEqual(firstDeliveries, ["accepted"])
        XCTAssertEqual(secondDeliveries, ["accepted"])
        XCTAssertEqual(modal.result, "accepted")
    }
}
