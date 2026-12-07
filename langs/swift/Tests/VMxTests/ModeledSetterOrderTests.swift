import Combine
import XCTest
@testable import VMx

// A modeled leaf prepares the hint, commits Model and ModeledHint together, then
// notifies. A nested assignment makes the outer call's remaining steps stale
// (spec/05 §3). The Swift hinter and the local sink both cannot throw, so the
// failure cases that the other flavors cover do not apply here.
final class ModeledSetterOrderTests: XCTestCase {
    /// CVM-013 — A "model" observer reads the new modeled hint.
    func testCVM013ModelObserverReadsTheNewModeledHint() throws {
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(1)
            .modeledHinter { "hint:\($0)" }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.INSTANCE)
            .build()
        var observedModels: [Int] = []
        var observedHints: [String] = []
        let cancel = vm.propertyChanged.sink { name in
            if name == "model" {
                observedModels.append(vm.model)
                observedHints.append(vm.modeledHint)
            }
        }
        defer { cancel.cancel() }

        vm.model = 2

        XCTAssertEqual(observedModels, [2])
        XCTAssertEqual(observedHints, ["hint:2"])
    }

    /// CVM-013 — The hint for a new model is prepared before the model commits.
    func testCVM013HinterRunsBeforeTheModelCommits() throws {
        var probe: ComponentVMOf<Int>?
        var modelWhileHinting: Int?
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(2)
            .modeledHinter { model in
                if model == 3 { modelWhileHinting = probe?.model }
                return "hint:\(model)"
            }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.INSTANCE)
            .build()
        probe = vm

        vm.model = 3

        XCTAssertEqual(modelWhileHinting, 2, "the hinter ran before Model was committed")
        XCTAssertEqual(vm.model, 3)
        XCTAssertEqual(vm.modeledHint, "hint:3")
    }

    /// CVM-013 — A nested assignment from a "model" observer supersedes the outer call.
    func testCVM013NestedAssignmentSupersedesTheOuterCall() throws {
        var callbacks: [Int] = []
        var trace: [String] = []
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(1)
            .modeledHinter { "hint:\($0)" }
            .onModelChanged { callbacks.append($0) }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.INSTANCE)
            .build()
        let cancel = vm.propertyChanged.sink { name in
            trace.append(name)
            if name == "model" && vm.model == 2 { vm.model = 3 }
        }
        defer { cancel.cancel() }

        vm.model = 2

        XCTAssertEqual(vm.model, 3)
        XCTAssertEqual(vm.modeledHint, "hint:3")
        XCTAssertEqual(
            callbacks, [3],
            "the nested assignment ran the callback for the newer model only"
        )
        XCTAssertEqual(
            trace, ["model", "model", "modeledHint"],
            "the outer call publishes no modeledHint after the nested assignment"
        )
    }
}
