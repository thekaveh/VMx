//
// MainThreadDispatcher — the foreground of the tests that load notes.
//
import Foundation
import VMx

@testable import NotesShowcaseCore

/// Runs foreground work on the main thread: at once when the caller is there,
/// and asynchronously otherwise.
///
/// A `@MainActor` test with this dispatcher has one foreground thread, as the
/// app has. `ImmediateDispatcher` runs foreground work on the calling thread, so
/// a background notes load could change the note list while the test changed it,
/// and the list refuses the second change (#3035, ADR-0118).
final class MainThreadDispatcher: Dispatcher, Sendable {
    func scheduleForeground(_ work: @escaping () -> Void) {
        if Thread.isMainThread {
            work()
        } else {
            DispatchQueue.main.async(execute: work)
        }
    }

    func scheduleBackground(_ work: @escaping () -> Void) {
        work()
    }
}

extension WorkspaceVM {
    /// A builder whose foreground is the main thread.
    static func mainThreadBuilder() -> WorkspaceVMBuilder {
        builder().dispatcher(MainThreadDispatcher())
    }
}
