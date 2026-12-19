import Combine
import XCTest

@testable import VMx

/// A two-field model for CVM-013: the hint reads the title, and the body changes alone.
private struct CvmPair: Equatable {
    let title: String
    let body: String
}

// A modeled leaf prepares the hint, commits Model and ModeledHint together, then
// notifies. A nested assignment makes the outer call's remaining steps stale
// (spec/05 §3). The Swift hinter and the local sink both cannot throw, so the
// failure cases that the other flavors cover do not apply here.
final class ModeledSetterOrderTests: XCTestCase {
    /// CVM-013 — A "model" observer reads the new modeled hint.
    func testCvm013ModelObserverReadsTheNewModeledHint() throws {
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(1)
            .modeledHinter { "hint:\($0)" }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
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
    func testCvm013HinterRunsBeforeTheModelCommits() throws {
        var probe: ComponentVMOf<Int>?
        var modelWhileHinting: Int?
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(2)
            .modeledHinter { model in
                if model == 3 { modelWhileHinting = probe?.model }
                return "hint:\(model)"
            }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .build()
        probe = vm

        vm.model = 3

        XCTAssertEqual(modelWhileHinting, 2, "the hinter ran before Model was committed")
        XCTAssertEqual(vm.model, 3)
        XCTAssertEqual(vm.modeledHint, "hint:3")
    }

    /// CVM-013 — A nested assignment from a "model" observer supersedes the outer call.
    func testCvm013NestedAssignmentSupersedesTheOuterCall() throws {
        var callbacks: [Int] = []
        var trace: [String] = []
        let vm = try ComponentVMOf<Int>.builder()
            .name("count")
            .model(1)
            .modeledHinter { "hint:\($0)" }
            .onModelChanged { callbacks.append($0) }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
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

    /// CVM-013 — A nested assignment that keeps the committed hint publishes it once.
    func testCvm013NestedAssignmentThatKeepsTheHintPublishesItOnce() throws {
        // The hint is the title. The nested assignment trims the body and keeps the
        // committed hint "b", which was never published, so the nested call publishes it.
        let vm = try ComponentVMOf<CvmPair>.builder()
            .name("pair")
            .model(CvmPair(title: "a", body: "x"))
            .modeledHinter { $0.title }
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .build()
        var trace: [String] = []
        let cancel = vm.propertyChanged.sink { name in
            trace.append(name)
            if name == "model" && vm.model.body.hasSuffix(" ") {
                vm.model = CvmPair(title: vm.model.title, body: String(vm.model.body.dropLast()))
            }
        }
        defer { cancel.cancel() }

        vm.model = CvmPair(title: "b", body: "y ")

        XCTAssertEqual(vm.model, CvmPair(title: "b", body: "y"))
        XCTAssertEqual(vm.modeledHint, "b")
        XCTAssertEqual(trace, ["model", "model", "modeledHint"])
    }
}
