//! The `delegate_vm_node!` macro for wrapper view-models (ADR-0297).

/// Implements `PartialEq` and `Eq` by node id and every [`VmNode`](crate::VmNode)
/// method for a wrapper by forwarding to one field that implements `VmNode`.
/// Write `delegate_vm_node!(Wrapper => field)`, or
/// `delegate_vm_node!({ M: Bounds } Wrapper<M> => field)` for a generic wrapper.
#[macro_export]
macro_rules! delegate_vm_node {
    ($ty:ty => $field:ident) => {
        $crate::delegate_vm_node!({} $ty => $field);
    };
    ({ $($gen:tt)* } $ty:ty => $field:ident) => {
        impl<$($gen)*> ::core::cmp::PartialEq for $ty {
            fn eq(&self, other: &Self) -> bool {
                $crate::VmNode::id(&self.$field) == $crate::VmNode::id(&other.$field)
            }
        }
        impl<$($gen)*> ::core::cmp::Eq for $ty {}
        impl<$($gen)*> $crate::VmNode for $ty {
            fn id(&self) -> usize { $crate::VmNode::id(&self.$field) }
            fn construct(&self) -> $crate::VmxResult<()> { $crate::VmNode::construct(&self.$field) }
            fn destruct(&self) -> $crate::VmxResult<()> { $crate::VmNode::destruct(&self.$field) }
            fn dispose(&self) -> $crate::VmxResult<()> { $crate::VmNode::dispose(&self.$field) }
            fn status(&self) -> $crate::ConstructionStatus { $crate::VmNode::status(&self.$field) }
            fn set_parent_id(&self, parent_id: ::core::option::Option<usize>) { $crate::VmNode::set_parent_id(&self.$field, parent_id) }
            fn parent_id(&self) -> ::core::option::Option<usize> { $crate::VmNode::parent_id(&self.$field) }
            fn set_parent_handle(&self, parent: ::core::option::Option<$crate::ParentHandle>) { $crate::VmNode::set_parent_handle(&self.$field, parent) }
            fn parent_handle(&self) -> ::core::option::Option<$crate::ParentHandle> { $crate::VmNode::parent_handle(&self.$field) }
            fn set_current_flag(&self, is_current: bool) { $crate::VmNode::set_current_flag(&self.$field, is_current) }
            fn commit_current_flag(&self, is_current: bool) -> bool { $crate::VmNode::commit_current_flag(&self.$field, is_current) }
            fn publish_current_flag(&self, is_current: bool) { $crate::VmNode::publish_current_flag(&self.$field, is_current) }
            fn is_current(&self) -> bool { $crate::VmNode::is_current(&self.$field) }
            fn when_lifecycle_settled(&self, callback: $crate::LifecycleSettleCallback) -> bool { $crate::VmNode::when_lifecycle_settled(&self.$field, callback) }
            fn lifecycle_publication_pending(&self) -> bool { $crate::VmNode::lifecycle_publication_pending(&self.$field) }
            fn background_failure_stream(&self) -> ::core::option::Option<$crate::LifecycleErrorStream> { $crate::VmNode::background_failure_stream(&self.$field) }
            fn disposal_started(&self) -> bool { $crate::VmNode::disposal_started(&self.$field) }
            fn activate_registered_state(&self) { $crate::VmNode::activate_registered_state(&self.$field) }
        }
    };
}
