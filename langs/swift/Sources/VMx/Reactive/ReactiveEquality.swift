//
// ReactiveEquality — the equality of a node (R3.1, R3.2, R6.10).
//
import Foundation

/// The equality of two values of one node. `Equatable` values use `==` by
/// default (§4.7).
struct ReactiveEquality<Value> {
    private let equals: (Value, Value) -> Bool
    /// A custom equality is user code with a defined context (R6.10); `==`
    /// runs directly.
    private let isCustom: Bool

    /// A custom equality.
    init(_ equals: @escaping (Value, Value) -> Bool) {
        self.equals = equals
        self.isCustom = true
    }

    private init(direct equals: @escaping (Value, Value) -> Bool) {
        self.equals = equals
        self.isCustom = false
    }

    /// True when `a` and `b` are equal. A custom equality runs untracked and
    /// as an evaluation frame, so its reads are no dependency of the frame that
    /// caused the comparison and a write inside it throws `.write` there
    /// (R6.10). Swift equalities cannot throw, so R16.11 has no Swift case.
    func compare(_ a: Value, _ b: Value) -> Bool {
        guard isCustom else { return equals(a, b) }
        return ReactiveTracking.inEquality { equals(a, b) }
    }
}

extension ReactiveEquality where Value: Equatable {
    /// `==`, the default equality of an `Equatable` value.
    static var equatable: ReactiveEquality<Value> {
        ReactiveEquality(direct: ==)
    }
}
