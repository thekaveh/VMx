//
// ComponentVMOfBuilderState<Model> — internal settings and validation shared
// by `ComponentVMOfBuilder` and `ReadonlyComponentVMOfBuilder`. Each builder
// keeps its own public setters and builds its own view-model type from the
// resolved values. Not public API.
//
// See spec/10-builders.md.
//
struct ComponentVMOfBuilderState<Model> {
    /// One-shot box used to distinguish "model was assigned (possibly nil
    /// generic)" from "model was never assigned" without resorting to a
    /// `Hashable`/sentinel hack.
    struct ModelBox { let value: Model }

    /// The validated settings, with the defaults applied.
    struct Resolved {
        let name: String
        let hint: String
        let model: Model
        let hub: MessageHubProtocol
        let dispatcher: Dispatcher
        let modeledHinter: (Model) -> String
        let modelEquals: (Model, Model) -> Bool
        let onModelChanged: ((Model) -> Void)?
        let onConstruct: (() throws -> Void)?
        let onDestruct: (() throws -> Void)?
        let background: Bool
    }

    var core = VMBuilderCore()
    var model: ModelBox?
    var modeledHinter: ((Model) -> String)?
    var modelEquals: ((Model, Model) -> Bool)?
    var onModelChanged: ((Model) -> Void)?
    var onConstruct: (() throws -> Void)?
    var onDestruct: (() throws -> Void)?
    var background: Bool = false

    /// Checks `name`, then `model`, then `services` (BLD-002 order) and
    /// returns the resolved values.
    func resolve() throws -> Resolved {
        let name = try core.requireName()
        guard let box = model else {
            throw BuilderValidationError(missingField: "model")
        }
        let services = try core.requireServices()
        // Non-Equatable models default to reference-identity suppression for
        // *class* models (and "always changed" for non-Equatable value models)
        // via `_defaultModelEquals`; Equatable models get `==` via the
        // constrained `build()` overload of each builder.
        return Resolved(
            name: name,
            hint: core.hint,
            model: box.value,
            hub: services.hub,
            dispatcher: services.dispatcher,
            modeledHinter: modeledHinter ?? { _ in "" },
            modelEquals: modelEquals ?? { _defaultModelEquals($0, $1) },
            onModelChanged: onModelChanged,
            onConstruct: onConstruct,
            onDestruct: onDestruct,
            background: background
        )
    }
}
