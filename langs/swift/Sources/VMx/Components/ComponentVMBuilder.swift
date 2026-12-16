//
// ComponentVMBuilder — immutable fluent builder for `ComponentVM`.
//
// See spec/10-builders.md.
//
import Foundation

public struct ComponentVMBuilder {
    private var core = VMBuilderCore()
    private var _onConstruct: (() throws -> Void)?
    private var _onDestruct: (() throws -> Void)?
    private var _background: Bool = false

    public init() {}

    public func name(_ value: String) -> ComponentVMBuilder {
        var copy = self
        copy.core.name = value
        return copy
    }

    public func hint(_ value: String) -> ComponentVMBuilder {
        var copy = self
        copy.core.hint = value
        return copy
    }

    public func services(
        hub: MessageHubProtocol,
        dispatcher: Dispatcher
    ) -> ComponentVMBuilder {
        var copy = self
        copy.core.hub = hub
        copy.core.dispatcher = dispatcher
        return copy
    }

    func _optionHub(_ hub: MessageHubProtocol) -> ComponentVMBuilder {
        var copy = self
        copy.core.hub = hub
        return copy
    }

    func _optionDispatcher(_ dispatcher: Dispatcher) -> ComponentVMBuilder {
        var copy = self
        copy.core.dispatcher = dispatcher
        return copy
    }

    public func onConstruct(_ cb: @escaping () throws -> Void) -> ComponentVMBuilder {
        var copy = self
        copy._onConstruct = cb
        return copy
    }

    public func onDestruct(_ cb: @escaping () throws -> Void) -> ComponentVMBuilder {
        var copy = self
        copy._onDestruct = cb
        return copy
    }

    public func background(_ value: Bool) -> ComponentVMBuilder {
        var copy = self
        copy._background = value
        return copy
    }

    /// Convenience wither wiring `NullMessageHub.shared` +
    /// `NullDispatcher.shared`. Mirrors `withNullServices` in TS /
    /// `with_null_services` in Python / `WithNullServices` in C# per
    /// ADR-0035.
    public func withNullServices() -> ComponentVMBuilder {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> ComponentVM {
        let name = try core.requireName()
        let (hub, dispatcher) = try core.requireServices()
        return ComponentVM(
            name: name,
            hint: core.hint,
            hub: hub,
            dispatcher: dispatcher,
            onConstruct: _onConstruct,
            onDestruct: _onDestruct,
            background: _background
        )
    }
}
