use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

use vmx::{
    Approvable, Cancelable, Closable, Collapsible, ComponentVm, CompositeVm, Constructable,
    CurrentDeletable, CurrentUpdatable, Deletable, Deselectable, Destructable, Expandable,
    ExpansionTogglable, FilterPredicate, Filterable, Managable, NewCreatable, Pageable,
    PagedComposition, Reconstructable, Savable, Searchable, SearchableState, Selectable,
    SelectionTogglable, Updatable, VmxResult,
};

#[derive(Default)]
struct Fixture {
    expanded: Cell<bool>,
    selected: Cell<bool>,
    calls: RefCell<Vec<String>>,
}

impl Fixture {
    fn record(&self, call: impl Into<String>) {
        self.calls.borrow_mut().push(call.into());
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl Selectable for Fixture {
    fn can_select(&self) -> bool {
        true
    }
    fn select(&self) {
        self.record("select");
    }
}

impl Deselectable for Fixture {
    fn can_deselect(&self) -> bool {
        true
    }
    fn deselect(&self) {
        self.record("deselect");
    }
}

impl SelectionTogglable for Fixture {
    fn can_toggle_selection(&self) -> bool {
        true
    }
    fn toggle_selection(&self) {
        self.selected.set(!self.selected.get());
    }
}

impl Expandable for Fixture {
    fn can_expand(&self) -> bool {
        !self.is_expanded()
    }
    fn is_expanded(&self) -> bool {
        self.expanded.get()
    }
    fn expand(&self) {
        self.expanded.set(true);
        self.record("expand");
    }
}

impl Collapsible for Fixture {
    fn can_collapse(&self) -> bool {
        true
    }
    fn collapse(&self) {
        self.record("collapse");
    }
}

impl ExpansionTogglable for Fixture {
    fn can_toggle_expansion(&self) -> bool {
        true
    }
    fn toggle_expansion(&self) {
        self.expanded.set(!self.expanded.get());
    }
}

impl Closable for Fixture {
    fn can_close(&self) -> bool {
        true
    }
    fn close(&self) {
        self.record("close");
    }
}

impl Approvable for Fixture {
    fn can_approve(&self) -> bool {
        true
    }
    fn approve(&self) {
        self.record("approve");
    }
}

impl Cancelable for Fixture {
    fn can_cancel(&self) -> bool {
        true
    }
    fn cancel(&self) {
        self.record("cancel");
    }
}

impl Savable<&'static str> for Fixture {
    fn can_save(&self, _item: &&'static str) -> bool {
        true
    }
    fn save(&self, item: &'static str) {
        self.record(format!("save:{item}"));
    }
}

impl Managable<&'static str> for Fixture {
    fn can_manage(&self, _item: &&'static str) -> bool {
        true
    }
    fn manage(&self, item: &'static str) {
        self.record(format!("manage:{item}"));
    }
}

impl NewCreatable for Fixture {
    fn can_create_new(&self) -> bool {
        true
    }
    fn create_new(&self) {
        self.record("create_new");
    }
}

impl Deletable<&'static str> for Fixture {
    fn can_delete(&self, _item: &&'static str) -> bool {
        true
    }
    fn delete(&self, item: &'static str) {
        self.record(format!("delete:{item}"));
    }
}

impl Updatable<&'static str> for Fixture {
    fn can_update(&self, _item: &&'static str) -> bool {
        true
    }
    fn update(&self, item: &'static str) {
        self.record(format!("update:{item}"));
    }
}

impl CurrentDeletable for Fixture {
    fn can_delete_current(&self) -> bool {
        true
    }
    fn delete_current(&self) {
        self.record("delete_current");
    }
}

impl CurrentUpdatable for Fixture {
    fn can_update_current(&self) -> bool {
        true
    }
    fn update_current(&self) {
        self.record("update_current");
    }
}

impl Constructable for Fixture {
    fn can_construct(&self) -> bool {
        true
    }
    fn construct(&self) -> VmxResult<()> {
        Ok(())
    }
}

impl Destructable for Fixture {
    fn can_destruct(&self) -> bool {
        true
    }
    fn destruct(&self) -> VmxResult<()> {
        Ok(())
    }
}

impl Reconstructable for Fixture {
    fn can_reconstruct(&self) -> bool {
        true
    }
    fn reconstruct(&self) -> VmxResult<()> {
        Ok(())
    }
}

#[derive(Default)]
struct FilterFixture {
    filter: Option<FilterPredicate<&'static str>>,
}

impl Filterable<&'static str> for FilterFixture {
    fn filter(&self) -> Option<FilterPredicate<&'static str>> {
        self.filter.clone()
    }

    fn set_filter(&mut self, filter: Option<FilterPredicate<&'static str>>) {
        self.filter = filter;
    }

    fn can_filter(&self) -> bool {
        true
    }
}

/// CAP-001 — ISelectable contract
#[test]
fn selectable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_select());
    fixture.select();
    assert_eq!(fixture.calls(), ["select"]);
}

/// CAP-002 — IDeselectable contract
#[test]
fn deselectable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_deselect());
    fixture.deselect();
    assert_eq!(fixture.calls(), ["deselect"]);
}

/// CAP-003 — ISelectionTogglable contract
#[test]
fn selection_togglable_contract() {
    let fixture = Fixture::default();
    let initial = fixture.selected.get();
    assert!(fixture.can_toggle_selection());
    fixture.toggle_selection();
    assert_ne!(fixture.selected.get(), initial);
    assert!(fixture.can_toggle_selection());
    fixture.toggle_selection();
    assert_eq!(fixture.selected.get(), initial);
}

/// CAP-004 — IExpandable contract
#[test]
fn expandable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_expand());
    assert!(!fixture.is_expanded());
    fixture.expand();
    assert!(fixture.is_expanded());
}

/// CAP-005 — ICollapsible contract
#[test]
fn collapsible_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_collapse());
    fixture.collapse();
    assert_eq!(fixture.calls(), ["collapse"]);
}

/// CAP-006 — IExpansionTogglable contract
#[test]
fn expansion_togglable_contract() {
    let fixture = Fixture::default();
    let initial = fixture.is_expanded();
    assert!(fixture.can_toggle_expansion());
    fixture.toggle_expansion();
    assert_ne!(fixture.is_expanded(), initial);
    assert!(fixture.can_toggle_expansion());
    fixture.toggle_expansion();
    assert_eq!(fixture.is_expanded(), initial);
}

/// CAP-007 — IClosable contract
#[test]
fn closable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_close());
    fixture.close();
    assert_eq!(fixture.calls(), ["close"]);
}

/// CAP-008 — ISearchable contract
#[test]
fn searchable_contract() {
    let searched_terms = Arc::new(Mutex::new(Vec::new()));
    let seen = searched_terms.clone();
    let state = SearchableState::new(vec!["alpha"], move |_item, term| {
        seen.lock().unwrap().push(term.to_string());
        true
    });

    Searchable::set_search_term(&state, "abc".to_string());
    assert!(Searchable::can_search(&state));
    Searchable::search(&state);

    assert_eq!(Searchable::search_term(&state), "abc");
    assert_eq!(searched_terms.lock().unwrap().as_slice(), &["abc"]);
}

/// CAP-009 — IApprovable contract
#[test]
fn approvable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_approve());
    fixture.approve();
    assert_eq!(fixture.calls(), ["approve"]);
}

/// CAP-010 — ICancelable contract
#[test]
fn cancelable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_cancel());
    fixture.cancel();
    assert_eq!(fixture.calls(), ["cancel"]);
}

/// CAP-011 — ISavable<T> contract
#[test]
fn savable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_save(&"a"));
    fixture.save("a");
    assert_eq!(fixture.calls(), ["save:a"]);
}

/// CAP-012 — IManagable<T> contract
#[test]
fn managable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_manage(&"x"));
    fixture.manage("x");
    assert_eq!(fixture.calls(), ["manage:x"]);
}

/// CAP-013 — INewCreatable contract
#[test]
fn new_creatable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_create_new());
    fixture.create_new();
    assert_eq!(fixture.calls(), ["create_new"]);
}

/// CAP-014 — IDeletable<T> contract
#[test]
fn deletable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_delete(&"a"));
    fixture.delete("a");
    assert_eq!(fixture.calls(), ["delete:a"]);
}

/// CAP-015 — IUpdatable<T> contract
#[test]
fn updatable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_update(&"a"));
    fixture.update("a");
    assert_eq!(fixture.calls(), ["update:a"]);
}

/// CAP-016 — ICurrentDeletable contract
#[test]
fn current_deletable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_delete_current());
    fixture.delete_current();
    assert_eq!(fixture.calls(), ["delete_current"]);
}

/// CAP-017 — ICurrentUpdatable contract
#[test]
fn current_updatable_contract() {
    let fixture = Fixture::default();
    assert!(fixture.can_update_current());
    fixture.update_current();
    assert_eq!(fixture.calls(), ["update_current"]);
}

/// CAP-018 — Lifecycle capability set
#[test]
fn lifecycle_capability_set() {
    let fixture = Fixture::default();
    assert!(fixture.can_construct());
    assert!(fixture.can_destruct());
    assert!(fixture.can_reconstruct());
}

/// CAP-019 — A single VM may implement multiple capabilities
#[test]
fn single_type_may_implement_multiple_capabilities() {
    // Rust has no runtime interface query; the trait-bound function below is
    // the compile-time equivalent of "the type answers true for all five".
    fn requires_all<T: Selectable + Expandable + Closable + Approvable + Cancelable>(_: &T) {}
    let fixture = Fixture::default();
    requires_all(&fixture);

    assert!(fixture.can_select());
    fixture.select();
    assert_eq!(fixture.calls(), ["select"]);
    assert!(fixture.can_expand());
    fixture.expand();
    assert!(fixture.is_expanded());
    assert_eq!(fixture.calls(), ["select", "expand"]);
    assert!(fixture.can_close());
    fixture.close();
    assert_eq!(fixture.calls(), ["select", "expand", "close"]);
    assert!(fixture.can_approve());
    fixture.approve();
    assert_eq!(fixture.calls(), ["select", "expand", "close", "approve"]);
    assert!(fixture.can_cancel());
    fixture.cancel();
    assert_eq!(
        fixture.calls(),
        ["select", "expand", "close", "approve", "cancel"]
    );
}

/// Compile-time trait-implementation probe usable as a `bool` in a test.
///
/// Rust has no runtime interface query. An inherent associated const whose
/// impl is bounded on the trait shadows the blanket trait const only when the
/// bound holds, so `implements!(T: Trait)` evaluates to whether `T: Trait`.
macro_rules! implements {
    ($ty:ty: $capability:path) => {{
        struct Probe<T>(std::marker::PhantomData<T>);
        #[allow(dead_code)]
        trait Fallback {
            const IMPLEMENTS: bool = false;
        }
        impl<T> Fallback for Probe<T> {}
        #[allow(dead_code)]
        impl<T: $capability> Probe<T> {
            const IMPLEMENTS: bool = true;
        }
        <Probe<$ty>>::IMPLEMENTS
    }};
}

/// CAP-020 — Core VM types do NOT implement non-baseline capabilities by default
///
/// The six non-baseline capabilities are checked with the `implements!`
/// compile-time probe (positive controls prove the probe is not vacuous).
#[test]
fn core_vm_types_do_not_implement_non_baseline_capabilities_by_default() {
    type Bare = vmx::ComponentVm;
    assert!(!implements!(Bare: Selectable));
    assert!(!implements!(Bare: Expandable));
    assert!(!implements!(Bare: Closable));
    assert!(!implements!(Bare: NewCreatable));
    assert!(!implements!(Bare: CurrentDeletable));
    assert!(!implements!(Bare: Searchable));
    assert!(implements!(Bare: Constructable));
    assert!(implements!(Bare: Destructable));
    assert!(implements!(Bare: Reconstructable));
    assert!(implements!(Fixture: Selectable));
    assert!(implements!(SearchableState<String>: Searchable));

    let component = vmx::ComponentVm::new("bare");
    assert!(!component.is_selected());

    fn requires_baseline_lifecycle<T: Constructable + Destructable + Reconstructable>(_: &T) {}
    requires_baseline_lifecycle(&component);
    assert!(Constructable::can_construct(&component));
    assert!(Destructable::can_destruct(&component));
    component.construct().unwrap();
    assert!(Constructable::can_construct(&component));
    assert!(Destructable::can_destruct(&component));
}

/// A composite wrapper that opts in to `Filterable` by declaring the capability.
struct OptInComposite {
    composite: CompositeVm<ComponentVm<&'static str>>,
    filter: Option<FilterPredicate<&'static str>>,
}

impl Filterable<&'static str> for OptInComposite {
    fn filter(&self) -> Option<FilterPredicate<&'static str>> {
        self.filter.clone()
    }

    fn set_filter(&mut self, filter: Option<FilterPredicate<&'static str>>) {
        self.filter = filter;
    }

    fn can_filter(&self) -> bool {
        true
    }
}

/// CAP-021 — `IFilterable<TItem>` capability contract surface and opt-in behavior
#[test]
fn filterable_contract() {
    fn requires_filterable<T: Filterable<&'static str>>(_: &T) {}

    let mut fixture = FilterFixture::default();
    assert!(fixture.can_filter());

    fixture.set_filter(Some(Arc::new(|item| item.contains('a'))));
    let filter = fixture.filter().expect("filter should be stored");
    assert!(filter(&"alpha"));
    assert!(!filter(&"rhythm"));

    fixture.set_filter(None);
    assert!(fixture.filter().is_none());

    // An opt-in composite answers the same capability query. The negative
    // query for a core CompositeVm is the compile_fail doctest in
    // src/capabilities.rs, because Rust has no runtime trait query.
    let mut opt_in = OptInComposite {
        composite: CompositeVm::<ComponentVm<&'static str>>::new("opt-in"),
        filter: None,
    };
    requires_filterable(&opt_in);
    assert!(opt_in.can_filter());
    assert_eq!(opt_in.composite.name(), "opt-in");

    opt_in.set_filter(Some(Arc::new(|item| item.contains('a'))));
    let filter = opt_in.filter().expect("filter should be stored");
    assert!(filter(&"alpha"));
    assert!(!filter(&"rhythm"));

    opt_in.set_filter(None);
    assert!(opt_in.filter().is_none());
}

/// CAP-022 — `IPageable` capability contract surface and clamping/navigation behavior
#[test]
fn pageable_contract() {
    fn requires_pageable<T: Pageable>(_: &T) {}

    let pages = PagedComposition::new(vec![1, 2, 3, 4, 5], 2);
    requires_pageable(&pages);
    assert_eq!(Pageable::page_size(&pages), 2);
    assert_eq!(Pageable::page_count(&pages), 3);
    assert!(Pageable::is_paging_enabled(&pages));

    Pageable::set_current_page_index(&pages, 99);
    assert_eq!(Pageable::current_page_index(&pages), 2);
    Pageable::move_to_next_page(&pages);
    assert_eq!(Pageable::current_page_index(&pages), 2);

    Pageable::move_to_first_page(&pages);
    Pageable::move_to_first_page(&pages);
    Pageable::move_to_previous_page(&pages);
    assert_eq!(Pageable::current_page_index(&pages), 0);

    Pageable::move_to_last_page(&pages);
    Pageable::move_to_last_page(&pages);
    Pageable::move_to_next_page(&pages);
    assert_eq!(Pageable::current_page_index(&pages), 2);

    Pageable::set_page_size(&pages, 0);
    assert_eq!(Pageable::page_size(&pages), 0);
    assert_eq!(Pageable::page_count(&pages), 1);
    assert_eq!(Pageable::current_page_index(&pages), 0);
    assert!(!Pageable::is_paging_enabled(&pages));
}

/// CAP-018 — the lifecycle capabilities return the transition result (#1840).
#[test]
fn lifecycle_capabilities_return_the_transition_result() {
    let vm = ComponentVm::builder()
        .name("leaf")
        .model(1)
        .services(vmx::MessageHub::new(), vmx::NullDispatcher::new())
        .build()
        .unwrap();
    vm.on_construct(|| Err(vmx::VmxError::Other("hook failed".into())));

    assert!(matches!(
        Constructable::construct(&vm),
        Err(vmx::VmxError::Other(_))
    ));
    assert_eq!(vm.status(), vmx::ConstructionStatus::Destructed);

    vmx::VmNode::dispose(&vm).unwrap();
    assert!(matches!(
        Constructable::construct(&vm),
        Err(vmx::VmxError::InvalidLifecycleTransition {
            from: vmx::ConstructionStatus::Disposed,
            operation: "construct"
        })
    ));
    assert!(matches!(
        Destructable::destruct(&vm),
        Err(vmx::VmxError::InvalidLifecycleTransition { .. })
    ));
}
