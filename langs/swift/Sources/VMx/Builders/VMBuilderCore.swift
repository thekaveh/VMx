//
// VMBuilderCore — internal state shared by the view-model builders: the
// `name`, `hint`, message hub and dispatcher settings and their checks.
// Each public builder keeps its own public setters and forwards them here.
// Internal only: it is not public API.
//
// See spec/10-builders.md.
//
struct VMBuilderCore {
    var name: String?
    var hint: String = ""
    var hub: MessageHubProtocol?
    var dispatcher: Dispatcher?

    /// Returns the required `name`, or throws `missingField: "name"`.
    func requireName() throws -> String {
        guard let resolved = name else {
            throw BuilderValidationError(missingField: "name")
        }
        return resolved
    }

    /// Returns the required hub and dispatcher pair, or throws the error for
    /// the services field.
    func requireServices() throws -> (hub: MessageHubProtocol, dispatcher: Dispatcher) {
        guard let resolvedHub = hub, let resolvedDispatcher = dispatcher else {
            throw BuilderValidationError(missingField: "services")
        }
        return (resolvedHub, resolvedDispatcher)
    }
}
