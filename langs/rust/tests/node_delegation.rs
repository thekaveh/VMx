//! Tests for `vmx::delegate_vm_node!`, the wrapper-node macro (#1606).

use vmx::{ComponentVm, MessageHub, NullDispatcher, VmNode};

#[derive(Clone)]
struct Wrapper {
    component: ComponentVm<u32>,
}

vmx::delegate_vm_node!(Wrapper => component);

#[derive(Clone)]
struct GenericWrapper<M: Clone + PartialEq + Send + Sync + 'static> {
    component: ComponentVm<M>,
}

vmx::delegate_vm_node!({ M: Clone + PartialEq + Send + Sync + 'static } GenericWrapper<M> => component);

/// Every `VmNode` method must appear in the macro: a new defaulted trait method would otherwise
/// compile silently in every forwarder.
#[test]
fn forwards_every_vm_node_method() {
    let tree = include_str!("../src/tree.rs");
    let start = tree
        .find("pub trait VmNode")
        .expect("VmNode trait is in tree.rs");
    let body = &tree[start..];
    let trait_body = &body[..body.find("\n}\n").expect("trait end")];
    let names: Vec<&str> = trait_body
        .lines()
        .filter_map(|line| line.trim().strip_prefix("fn "))
        .map(|rest| rest.split(['(', '<']).next().unwrap_or(""))
        .collect();

    assert_eq!(names.len(), 16, "VmNode method count changed: {names:?}");
    let macro_source = include_str!("../src/node_delegation.rs");
    for name in names {
        assert!(
            macro_source.contains(&format!("fn {name}(")),
            "delegate_vm_node! does not forward `{name}`"
        );
    }
}

#[test]
fn wrapper_joins_a_composite() {
    let hub = MessageHub::new();
    let wrapper = Wrapper {
        component: ComponentVm::with_model("wrapped", 1u32, hub.clone(), NullDispatcher::new()),
    };
    let generic = GenericWrapper {
        component: ComponentVm::with_model(
            "generic",
            2u32,
            MessageHub::new(),
            NullDispatcher::new(),
        ),
    };

    assert_eq!(wrapper.id(), wrapper.component.id());
    assert!(
        wrapper.background_failure_stream().is_some(),
        "the hidden method is forwarded"
    );
    assert!(generic.background_failure_stream().is_some());
    assert!(wrapper == wrapper.clone());
    assert!(generic == generic.clone());
}
