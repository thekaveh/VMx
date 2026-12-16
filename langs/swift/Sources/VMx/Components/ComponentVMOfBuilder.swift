//
// ComponentVMOfBuilder<Model> — immutable fluent builder for
// `ComponentVMOf<Model>`.
//
// See spec/10-builders.md.
//
import Foundation

public struct ComponentVMOfBuilder<Model> {
    // Settings and checks live in the internal state shared with
    // `ReadonlyComponentVMOfBuilder` (ComponentVMOfBuilderState.swift).
    private var state = ComponentVMOfBuilderState<Model>()

    public init() {}

    public func name(_ value: String) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.name = value
        return copy
    }

    public func hint(_ value: String) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.hint = value
        return copy
    }

    public func model(_ value: Model) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.model = ComponentVMOfBuilderState<Model>.ModelBox(value: value)
        return copy
    }

    public func services(
        hub: MessageHubProtocol, dispatcher: Dispatcher
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.hub = hub
        copy.state.core.dispatcher = dispatcher
        return copy
    }

    func _optionHub(_ hub: MessageHubProtocol) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.hub = hub
        return copy
    }

    func _optionDispatcher(_ dispatcher: Dispatcher) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.dispatcher = dispatcher
        return copy
    }

    public func modeledHinter(
        _ fn: @escaping (Model) -> String
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.modeledHinter = fn
        return copy
    }

    public func modelEquals(
        _ fn: @escaping (Model, Model) -> Bool
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.modelEquals = fn
        return copy
    }

    public func onModelChanged(
        _ cb: @escaping (Model) -> Void
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.onModelChanged = cb
        return copy
    }

    public func onConstruct(
        _ cb: @escaping () throws -> Void
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.onConstruct = cb
        return copy
    }

    public func onDestruct(
        _ cb: @escaping () throws -> Void
    ) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.onDestruct = cb
        return copy
    }

    public func background(_ value: Bool) -> ComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.background = value
        return copy
    }

    public func withNullServices() -> ComponentVMOfBuilder<Model> {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> ComponentVMOf<Model> {
        try _buildCore()
    }

    fileprivate func _buildCore() throws -> ComponentVMOf<Model> {
        let resolved = try state.resolve()
        return ComponentVMOf<Model>(
            name: resolved.name,
            hint: resolved.hint,
            initialModel: resolved.model,
            modeledHinter: resolved.modeledHinter,
            modelEquals: resolved.modelEquals,
            onModelChanged: resolved.onModelChanged,
            hub: resolved.hub,
            dispatcher: resolved.dispatcher,
            onConstruct: resolved.onConstruct,
            onDestruct: resolved.onDestruct,
            background: resolved.background
        )
    }
}

extension ComponentVMOfBuilder where Model: Equatable {
    /// Equatable-aware `build()` — defaults `modelEquals` to `==` so
    /// builder callers don't need to pass an explicit predicate. An
    /// explicit `.modelEquals(_:)` still overrides. Constraint-overloaded
    /// on the builder (not a static `builder()` variant) so call-site
    /// resolution stays unambiguous.
    public func build() throws -> ComponentVMOf<Model> {
        if state.modelEquals == nil {
            return try modelEquals(==)._buildCore()
        }
        return try _buildCore()
    }
}
