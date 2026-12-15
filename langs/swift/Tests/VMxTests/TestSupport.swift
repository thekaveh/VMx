import Foundation

@testable import VMx

/// A value shared with a worker thread, guarded by a lock.
final class SharedValue<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: T
    init(_ value: T) { storage = value }
    var value: T {
        get { lock.withLock { storage } }
        set { lock.withLock { storage = newValue } }
    }
}

/// A plain child view model with a name and null services.
func leaf(_ name: String) -> ComponentVM {
    try! ComponentVM.builder().name(name).withNullServices().build()
}
