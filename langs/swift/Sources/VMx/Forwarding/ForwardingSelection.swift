//
// ForwardingSelection — the selection rules shared by the forwarding decorators.
//
// `ForwardingComponentVM` and `ForwardingCompositeVM` are is-a subclasses of the
// component base, so each one overrides the four selection members and delegates
// them here (ADR-0059 §2.1, #1933). `d` is the decorator and `wrapped` is the
// view-model it decorates.
//
// See spec/09-forwarding.md and spec/05 §6.
//
import Foundation

enum ForwardingSelection {
    static func canSelect(_ d: ComponentVMBase, wrapped: ComponentVMBase) -> Bool {
        // A disposed wrapper is inert, like the base (spec/02 §3).
        guard d.status != .disposed else { return false }
        guard let parent = d._parent else { return wrapped.canSelect() }
        return wrapped.status == .constructed
            && parent.supportsChildSelection
            && parent.currentChild !== d
    }

    static func select(_ d: ComponentVMBase, wrapped: ComponentVMBase) {
        guard d.status != .disposed else { return }
        if let parent = d._parent { parent.selectChild(d) } else { wrapped.select() }
    }

    static func canDeselect(_ d: ComponentVMBase, wrapped: ComponentVMBase) -> Bool {
        guard d.status != .disposed else { return false }
        guard let parent = d._parent else { return wrapped.canDeselect() }
        // spec/05 §6: not disposed, parented, and the parent's current child.
        return parent.supportsChildSelection && parent.currentChild === d
    }

    static func deselect(_ d: ComponentVMBase, wrapped: ComponentVMBase) {
        guard d.status != .disposed else { return }
        if let parent = d._parent { parent.deselectChild(d) } else { wrapped.deselect() }
    }
}
