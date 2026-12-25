//! The baseline members and the `VmNode` impl of the view-model families that
//! hold a `ComponentCore` (#1955).
//!
//! Rust has no base class, so each family used to hand-write these forwarders.
//! [`impl_component_family!`] emits them from one definition. The family
//! supplies `node_core()`, a `pub(crate)` accessor for its `ComponentCore`.
//! The aggregates keep their own macros in `aggregates.rs` (ADR-0058 §3.5).

/// Emits the baseline members and the `VmNode` impl of one family.
///
/// `{ generics }` is the family's impl generics, followed by the family type.
/// The optional markers, in any order, select the variants that the family needs:
///
/// - `publication` also overrides `lifecycle_publication_pending`, as the
///   containers do. Other families keep the trait default.
/// - `wrapped` forwards `id`, `destruct`, `dispose` and `status` to `self.inner`,
///   for a family that wraps a composite. `construct` stays an inherent call.
/// - `hand_own_member` and `hand_background_errors` leave that member to the
///   family, which writes it with its own contract docs. The macro then emits
///   no member of that name. The other four members are always emitted.
///
/// The family must define `pub(crate) fn node_core(&self) -> &ComponentCore<D>`.
macro_rules! impl_component_family {
    ({ $($gen:tt)* } $ty:ty $(, $flag:ident)*) => {
        impl_component_family!(@flags { $($gen)* } $ty; direct; no_publication; generic; generic; $($flag)*);
    };
    (@flags { $($gen:tt)* } $ty:ty; $life:ident; $pending:ident; $own:ident; $bg:ident;) => {
        impl_component_family!(@emit { $($gen)* } $ty; $life; $pending; $own; $bg);
    };
    (@flags { $($gen:tt)* } $ty:ty; $life:ident; $pending:ident; $own:ident; $bg:ident; publication $($rest:ident)*) => {
        impl_component_family!(@flags { $($gen)* } $ty; $life; publication; $own; $bg; $($rest)*);
    };
    (@flags { $($gen:tt)* } $ty:ty; $life:ident; $pending:ident; $own:ident; $bg:ident; wrapped $($rest:ident)*) => {
        impl_component_family!(@flags { $($gen)* } $ty; wrapped; $pending; $own; $bg; $($rest)*);
    };
    (@flags { $($gen:tt)* } $ty:ty; $life:ident; $pending:ident; $own:ident; $bg:ident; hand_own_member $($rest:ident)*) => {
        impl_component_family!(@flags { $($gen)* } $ty; $life; $pending; hand; $bg; $($rest)*);
    };
    (@flags { $($gen:tt)* } $ty:ty; $life:ident; $pending:ident; $own:ident; $bg:ident; hand_background_errors $($rest:ident)*) => {
        impl_component_family!(@flags { $($gen)* } $ty; $life; $pending; $own; hand; $($rest)*);
    };
    (@emit { $($gen:tt)* } $ty:ty; $lifecycle:ident; $pending:ident; $own:ident; $bg:ident) => {
        impl_component_family!(@core_members { $($gen)* } $ty);
        impl_component_family!(@own_member $own { $($gen)* } $ty);
        impl_component_family!(@background_errors $bg { $($gen)* } $ty);
        impl<$($gen)*> VmNode for $ty {
            impl_component_family!(@lifecycle $lifecycle $ty);
            impl_component_family!(@core_forwarders);
            impl_component_family!(@pending $pending);
        }
    };
    (@core_members { $($gen:tt)* } $ty:ty) => {
        impl<$($gen)*> $ty {
            /// Registers cleanup work that runs when this view model is disposed.
            pub fn own<F>(&self, cleanup: F)
            where
                F: FnOnce() + Send + 'static,
            {
                self.node_core().own(cleanup);
            }

            /// Returns this view model's message hub.
            pub fn hub(&self) -> crate::MessageHub {
                self.node_core().hub()
            }

            /// Returns this view model's local property-change stream.
            pub fn property_changed(&self) -> crate::PropertyChangedStream {
                self.node_core().property_changed_stream()
            }

            /// Publishes a change for an application-defined property name.
            pub fn notify_property_changed(
                &self,
                property_name: impl Into<::std::borrow::Cow<'static, str>>,
            ) {
                self.node_core().notify_property_changed_by(
                    crate::reactive::VmClass::layer(self),
                    property_name,
                );
            }

            /// The handle of this view model's registered reactive state
            /// (#2126). A forwarding decorator's handle is the one of the view
            /// model it wraps (R3.8).
            pub(crate) fn reactive(
                &self,
            ) -> crate::reactive::Reactive<<Self as crate::reactive::VmClass>::Dispatcher> {
                crate::reactive::Reactive::new(self, self.node_core())
            }
        }
    };
    (@own_member generic { $($gen:tt)* } $ty:ty) => {
        impl<$($gen)*> $ty {
            /// Registers `member` for depth-first disposal (spec/02 §7.1, ADR-0162).
            ///
            /// The member is disposed before this view model publishes `Disposed`,
            /// except during a foreign dispose (ADR-0179). A member is not a
            /// container child, and registration sets no parent link. A view model
            /// dropped without `dispose()` frees its members: another owner can take
            /// them.
            ///
            /// # Errors
            ///
            /// [`crate::VmxError::OwnershipCycle`] when `member` is this view model (the same
            /// identity) or an owner above it, reached through container parents,
            /// hierarchy parents and member owners;
            /// [`crate::VmxError::InconsistentParent`] when `member` has a container
            /// parent or another view model registered it (ADR-0403);
            /// [`crate::VmxError::OwnershipTransactionInProgress`] when another ownership
            /// transaction holds `member`; the error of disposing a late member.
            pub fn own_member<Member: VmNode>(&self, member: &Member) -> crate::VmxResult<()> {
                self.node_core().own_member(member)
            }
        }
    };
    (@own_member hand { $($gen:tt)* } $ty:ty) => {};
    (@background_errors generic { $($gen:tt)* } $ty:ty) => {
        impl<$($gen)*> $ty {
            /// Returns the hot stream of this view model's deferred lifecycle
            /// failures. It completes when the view model is disposed.
            pub fn background_errors(&self) -> crate::LifecycleErrorStream {
                self.node_core().background_errors()
            }
        }
    };
    (@background_errors hand { $($gen:tt)* } $ty:ty) => {};
    (@lifecycle direct $ty:ty) => {
        fn id(&self) -> usize {
            <$ty>::id(self)
        }
        fn construct(&self) -> crate::VmxResult<()> {
            <$ty>::construct(self)
        }
        fn destruct(&self) -> crate::VmxResult<()> {
            <$ty>::destruct(self)
        }
        fn dispose(&self) -> crate::VmxResult<()> {
            <$ty>::dispose(self)
        }
        fn status(&self) -> crate::ConstructionStatus {
            <$ty>::status(self)
        }
    };
    (@lifecycle wrapped $ty:ty) => {
        fn id(&self) -> usize {
            self.inner.id()
        }
        fn construct(&self) -> crate::VmxResult<()> {
            <$ty>::construct(self)
        }
        fn destruct(&self) -> crate::VmxResult<()> {
            self.inner.destruct()
        }
        fn dispose(&self) -> crate::VmxResult<()> {
            self.inner.dispose()
        }
        fn status(&self) -> crate::ConstructionStatus {
            self.inner.status()
        }
    };
    (@core_forwarders) => {
        fn set_parent_id(&self, parent_id: Option<usize>) {
            self.node_core().set_parent_id(parent_id);
        }
        fn parent_id(&self) -> Option<usize> {
            self.node_core().parent_id()
        }
        fn set_parent_handle(&self, parent: Option<crate::ParentHandle>) {
            self.node_core().set_parent_handle(parent);
        }
        fn parent_handle(&self) -> Option<crate::ParentHandle> {
            self.node_core().parent_handle()
        }
        fn set_current_flag(&self, is_current: bool) {
            self.node_core().set_current_flag(is_current);
        }
        fn commit_current_flag(&self, is_current: bool) -> bool {
            self.node_core().commit_current_flag(is_current)
        }
        fn publish_current_flag(&self, _is_current: bool) {
            self.node_core().publish_current_flag();
        }
        fn when_lifecycle_settled(&self, callback: crate::LifecycleSettleCallback) -> bool {
            self.node_core().when_settled(callback)
        }
        fn background_failure_stream(&self) -> Option<crate::LifecycleErrorStream> {
            Some(self.node_core().background_errors())
        }
        fn is_current(&self) -> bool {
            self.node_core().is_selected()
        }
        fn disposal_started(&self) -> bool {
            self.node_core().disposal_started()
        }
        fn activate_registered_state(&self) {
            crate::reactive::activate_core(self.node_core());
        }
    };
    (@pending publication) => {
        fn lifecycle_publication_pending(&self) -> bool {
            self.node_core().publication_pending()
        }
    };
    (@pending no_publication) => {};
}
