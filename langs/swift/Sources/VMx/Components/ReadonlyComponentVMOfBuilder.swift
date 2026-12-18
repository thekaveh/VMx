//
// ReadonlyComponentVMOfBuilder<Model> — immutable fluent builder for
// `ReadonlyComponentVMOf<Model>`. Mirrors the TS `ReadonlyComponentVMOfBuilder`
// and Python `ReadonlyComponentVMOfBuilder`; without it,
// `ReadonlyComponentVMOf.builder()` resolved to the inherited
// `ComponentVMOf` builder and produced a *writable* VM.
//
// See spec/10-builders.md.
//
import Foundation

public struct ReadonlyComponentVMOfBuilder<Model> {
    // Settings and checks live in the internal state shared with
    // `ComponentVMOfBuilder` (ComponentVMOfBuilderState.swift).
    private var state = ComponentVMOfBuilderState<Model>()

    public init() {}

    public func name(_ value: String) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.name = value
        return copy
    }

    public func hint(_ value: String) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.hint = value
        return copy
    }

    public func model(_ value: Model) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.model = ComponentVMOfBuilderState<Model>.ModelBox(value: value)
        return copy
    }

    public func services(
        hub: MessageHubProtocol, dispatcher: Dispatcher
    ) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.core.hub = hub
        copy.state.core.dispatcher = dispatcher
        return copy
    }

    public func modeledHinter(
        _ fn: @escaping (Model) -> String
    ) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.modeledHinter = fn
        return copy
    }

    public func onConstruct(
        _ cb: @escaping () throws -> Void
    ) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.onConstruct = cb
        return copy
    }

    public func onDestruct(
        _ cb: @escaping () throws -> Void
    ) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.onDestruct = cb
        return copy
    }

    public func background(_ value: Bool) -> ReadonlyComponentVMOfBuilder<Model> {
        var copy = self
        copy.state.background = value
        return copy
    }

    public func withNullServices() -> ReadonlyComponentVMOfBuilder<Model> {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> ReadonlyComponentVMOf<Model> {
        try _buildCore()
    }

    fileprivate func _buildCore() throws -> ReadonlyComponentVMOf<Model> {
        let resolved = try state.resolve()
        return ReadonlyComponentVMOf<Model>(
            name: resolved.name,
            hint: resolved.hint,
            initialModel: resolved.model,
            modeledHinter: resolved.modeledHinter,
            modelEquals: resolved.modelEquals,
            // A read-only VM has no public model setter, so no consumer change
            // could run a model-changed callback (spec/05 §4, #1598).
            onModelChanged: nil,
            hub: resolved.hub,
            dispatcher: resolved.dispatcher,
            onConstruct: resolved.onConstruct,
            onDestruct: resolved.onDestruct,
            background: resolved.background
        )
    }
}

extension ReadonlyComponentVMOfBuilder where Model: Equatable {
    /// Equatable-aware `build()` — uses `==` as the model equality, so an
    /// equal internal assignment is suppressed. Constraint-overloaded on the
    /// builder (not a static `builder()` variant) so call-site resolution
    /// stays unambiguous.
    public func build() throws -> ReadonlyComponentVMOf<Model> {
        var copy = self
        copy.state.modelEquals = (==)
        return try copy._buildCore()
    }
}
