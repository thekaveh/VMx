//
// LazyBuiltinCommandTests.swift — #1609: the built-in commands are built on their first read.
//
// The five commands are built by their getters, under `lifecycleLock`. These tests pin that a view-model builds none
// before a read, that each getter returns one instance (also under concurrent first reads), and that a command read
// before or after a lifecycle transition behaves as it did when the commands were built in `init`.
//
import Combine
import Foundation
import XCTest

@testable import VMx

final class LazyBuiltinCommandTests: XCTestCase {

    private func makeVM() -> ComponentVMBase {
        ComponentVMBase(name: "lazy", hub: MessageHub(), dispatcher: DefaultDispatcher())
    }

    func testNoBuiltinCommandIsBuiltDuringInit() {
        let vm = makeVM()
        XCTAssertNil(vm.builtSelectCommand)
        XCTAssertNil(vm.builtDeselectCommand)
        XCTAssertNil(vm.builtSelectNextCommand)
        XCTAssertNil(vm.builtSelectPreviousCommand)
        XCTAssertNil(vm.builtReconstructCommand)
        vm.dispose()
    }

    func testEachGetterStoresItsCommandAndReturnsTheSameInstance() {
        let vm = makeVM()
        let select = vm.selectCommand
        let deselect = vm.deselectCommand
        let selectNext = vm.selectNextCommand
        let selectPrevious = vm.selectPreviousCommand
        let reconstruct = vm.reconstructCommand

        XCTAssertTrue(vm.builtSelectCommand === select)
        XCTAssertTrue(vm.builtDeselectCommand === deselect)
        XCTAssertTrue(vm.builtSelectNextCommand === selectNext)
        XCTAssertTrue(vm.builtSelectPreviousCommand === selectPrevious)
        XCTAssertTrue(vm.builtReconstructCommand === reconstruct)

        XCTAssertTrue(vm.selectCommand === select)
        XCTAssertTrue(vm.deselectCommand === deselect)
        XCTAssertTrue(vm.selectNextCommand === selectNext)
        XCTAssertTrue(vm.selectPreviousCommand === selectPrevious)
        XCTAssertTrue(vm.reconstructCommand === reconstruct)
        vm.dispose()
    }

    func testConcurrentFirstReadsOfOneGetterReturnOneInstance() {
        for _ in 0..<200 {
            let vm = makeVM()
            let lock = NSLock()
            var identities: [ObjectIdentifier] = []
            DispatchQueue.concurrentPerform(iterations: 4) { _ in
                let identity = ObjectIdentifier(vm.reconstructCommand)
                lock.lock()
                identities.append(identity)
                lock.unlock()
            }
            XCTAssertEqual(Set(identities).count, 1)
            vm.dispose()
        }
    }

    func testCommandsReadBeforeAnyTransitionRaiseCanExecuteChangedOnTheTransition() throws {
        let vm = makeVM()
        let commands = [
            vm.selectCommand, vm.deselectCommand, vm.selectNextCommand,
            vm.selectPreviousCommand, vm.reconstructCommand,
        ]
        var changes = Array(repeating: 0, count: commands.count)
        let subscriptions = commands.enumerated().map { index, command in
            command.canExecuteChanged.sink { changes[index] += 1 }
        }

        try vm.construct()

        for (index, count) in changes.enumerated() {
            XCTAssertGreaterThan(
                count, 0, "command \(index) must raise canExecuteChanged on the transition")
        }
        _ = subscriptions
        vm.dispose()
    }

    func testFirstReadAfterDisposalReturnsADisposedCommand() {
        let vm = makeVM()
        vm.dispose()

        let command = vm.selectCommand
        XCTAssertFalse(command.canExecute())

        var completed = false
        var changes = 0
        let subscription = command.canExecuteChanged.sink(
            receiveCompletion: { _ in completed = true },
            receiveValue: { changes += 1 }
        )
        XCTAssertTrue(completed)
        XCTAssertEqual(changes, 0)
        _ = subscription
    }

    func testDisposalOfAViewModelWhoseCommandsWereNeverReadBuildsNone() throws {
        let vm = makeVM()
        try vm.construct()
        vm.dispose()

        XCTAssertNil(vm.builtSelectCommand)
        XCTAssertNil(vm.builtDeselectCommand)
        XCTAssertNil(vm.builtSelectNextCommand)
        XCTAssertNil(vm.builtSelectPreviousCommand)
        XCTAssertNil(vm.builtReconstructCommand)
    }
}
