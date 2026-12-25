//! The library operations of phase 3b inside evaluation frames (R5.7,
//! R16.7; #2136 step 6): one test per family. Each operation runs inside a
//! computed, which fails with the write error; a fallible operation returns
//! it, and the state it would change is unchanged.

use std::sync::Arc;
use std::time::Duration;

use super::native::on_hub;
use super::operations::{assert_refused, case, Case};
use super::support::Log;
use crate::{
    ChangeSet, ChoiceState, ComponentVm, CompositeVm, DerivedProperty, DiscriminatorVm,
    ExpandableState, FilteredCompositeVm, FormVm, HierarchicalVm,
    KeyedServicedObservableCollection, MessageHub, ModalVm, NullDispatcher, ObservableDictionary,
    ObservableList, ObservableMultiDictionary, PagedComposition, SearchableState, SelectionSet,
    ServicedObservableCollection, TokenPagedComposition, TreeSelection, ValueSubscription,
    VmxResult,
};

use super::support::serial;

/// One operation on a subject: its name and the call.
type Op<T> = (&'static str, fn(&T) -> Option<VmxResult<()>>);

/// The cases of `ops` on a fresh `make()` each, observed by `observe`.
fn cases<T: Clone + Send + Sync + 'static>(
    make: impl Fn() -> T,
    observe: fn(&T) -> String,
    ops: &[Op<T>],
) -> Vec<Case> {
    ops.iter()
        .map(|&(name, op)| {
            let subject = make();
            let observed = subject.clone();
            case(name, move || op(&subject), move || observe(&observed))
        })
        .collect()
}

#[test]
fn expansion_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `ExpandableState` and every view-model's expansion
    // (`ComponentCore::set_expanded`).
    let _serial = serial();
    let hub = MessageHub::new();
    let state = cases(
        ExpandableState::new,
        |state| {
            format!(
                "{} {}",
                state.is_expanded(),
                state.expand_command().can_execute()
            )
        },
        &[
            ("ExpandableState::expand", |state| {
                state.expand();
                None
            }),
            ("ExpandableState::collapse", |state| {
                state.collapse();
                None
            }),
            ("ExpandableState::set_expanded", |state| {
                state.set_expanded(true);
                None
            }),
            ("ExpandableState::toggle_expansion", |state| {
                state.toggle_expansion();
                None
            }),
            ("ExpandableState::dispose", |state| {
                state.dispose();
                None
            }),
        ],
    );
    let expanded = |vm: &ComponentVm| vm.is_expanded().to_string();
    let component = cases(
        || on_hub("vm", &hub),
        expanded,
        &[
            ("ComponentVm::expand", |vm| {
                vm.expand();
                None
            }),
            ("ComponentVm::toggle_expansion", |vm| {
                vm.toggle_expansion();
                None
            }),
        ],
    );
    let composite = cases::<CompositeVm<ComponentVm>>(
        || {
            let list = CompositeVm::<ComponentVm>::with_services(
                "list",
                hub.clone(),
                NullDispatcher::new(),
            );
            list.expand();
            list
        },
        |list| list.is_expanded().to_string(),
        &[("CompositeVm::collapse", |list| {
            list.collapse();
            None
        })],
    );
    assert_refused([state, component, composite].into_iter().flatten());
}

#[test]
fn discriminator_and_modal_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `DiscriminatorVm` and `ModalVm` (prototype `library.ts`
    // L112, L115).
    let _serial = serial();
    let discriminator = cases::<DiscriminatorVm<i32>>(
        || {
            let mode = DiscriminatorVm::new(1);
            mode.modal_open(2);
            mode
        },
        |mode| format!("{} {}", mode.active_key(), mode.modal_depth()),
        &[
            ("DiscriminatorVm::set_active_key", |mode| {
                mode.set_active_key(3);
                None
            }),
            ("DiscriminatorVm::set_current_key", |mode| {
                mode.set_current_key(3);
                None
            }),
            ("DiscriminatorVm::modal_open", |mode| {
                mode.modal_open(3);
                None
            }),
            ("DiscriminatorVm::modal_close", |mode| {
                mode.modal_close();
                None
            }),
            ("DiscriminatorVm::clear_modals", |mode| {
                mode.clear_modals();
                None
            }),
            ("DiscriminatorVm::dispose", |mode| {
                mode.dispose();
                None
            }),
        ],
    );
    let modal = cases::<ModalVm<i32>>(
        || ModalVm::new(0),
        |modal| format!("{} {:?}", modal.is_dismissed(), modal.result()),
        &[
            ("ModalVm::dismiss", |modal| {
                modal.dismiss(1);
                None
            }),
            ("ModalVm::close", |modal| {
                modal.close(Some(1));
                None
            }),
            ("ModalVm::dispose", |modal| {
                modal.dispose();
                None
            }),
        ],
    );
    assert_refused([discriminator, modal].into_iter().flatten());
}

#[test]
fn form_and_derived_property_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `FormVm::set_model`, `reset`, `revert`, `approve`,
    // `try_approve` and `dispose`; `DerivedProperty::set_value`,
    // `recompute` and `dispose`.
    let _serial = serial();
    let form = cases::<FormVm<i32>>(
        || {
            let form = FormVm::new("form", 1);
            form.set_model(2);
            form
        },
        |form| {
            format!(
                "{} {} {}",
                form.model(),
                form.snapshot(),
                form.can_approve()
            )
        },
        &[
            ("FormVm::set_model", |form| {
                form.set_model(3);
                None
            }),
            ("FormVm::reset", |form| {
                form.reset(3);
                None
            }),
            ("FormVm::revert", |form| {
                form.revert();
                None
            }),
            ("FormVm::approve", |form| Some(form.approve())),
            ("FormVm::try_approve", |form| {
                Some(form.try_approve().map(drop))
            }),
            ("FormVm::dispose", |form| {
                form.dispose();
                None
            }),
        ],
    );
    let property = cases::<DerivedProperty<i32>>(
        || DerivedProperty::with_write_back(1, |_| true, |_| {}),
        |property| format!("{} {}", property.value(), property.can_set(&2)),
        &[
            ("DerivedProperty::set_value", |property| {
                Some(property.set_value(2))
            }),
            ("DerivedProperty::recompute", |property| {
                property.recompute(|value| value + 1);
                None
            }),
            ("DerivedProperty::dispose", |property| {
                property.dispose();
                None
            }),
        ],
    );
    assert_refused([form, property].into_iter().flatten());
}

#[test]
fn searches_and_page_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `SearchableState`, `PagedComposition` page moves and
    // source changes, and the token pager's loads.
    let _serial = serial();
    let search = cases::<SearchableState<i32>>(
        || {
            let search =
                SearchableState::new(vec![1, 2], |_, _| true).with_debounce(Duration::ZERO);
            search.set_search_term("a");
            search
        },
        |search| search.search_term(),
        &[
            ("SearchableState::set_search_term", |search| {
                search.set_search_term("b");
                None
            }),
            ("SearchableState::search", |search| {
                assert!(search.search().is_empty());
                None
            }),
            ("SearchableState::dispose", |search| {
                search.dispose();
                None
            }),
        ],
    );
    let pager = cases::<PagedComposition<i32>>(
        || {
            let pager = PagedComposition::new(vec![1, 2, 3, 4, 5], 2);
            pager.set_current_page_index(1);
            pager
        },
        |pager| {
            format!(
                "{} {} {:?} {}",
                pager.page_size(),
                pager.current_page_index(),
                pager.current_page(),
                pager.move_to_next_page_command().can_execute()
            )
        },
        &[
            ("PagedComposition::set_page_size", |pager| {
                pager.set_page_size(3);
                None
            }),
            ("PagedComposition::set_source", |pager| {
                pager.set_source(vec![9]);
                None
            }),
            ("PagedComposition::push", |pager| {
                pager.push(6);
                None
            }),
            ("PagedComposition::remove_at", |pager| {
                assert_eq!(pager.remove_at(0), None);
                None
            }),
            ("PagedComposition::set_current_page_index", |pager| {
                pager.set_current_page_index(2);
                None
            }),
            ("PagedComposition::next_page", |pager| {
                pager.next_page();
                None
            }),
            ("PagedComposition::previous_page", |pager| {
                pager.previous_page();
                None
            }),
            ("PagedComposition::move_to_first_page", |pager| {
                pager.move_to_first_page();
                None
            }),
            ("PagedComposition::move_to_previous_page", |pager| {
                pager.move_to_previous_page();
                None
            }),
            ("PagedComposition::move_to_next_page", |pager| {
                pager.move_to_next_page();
                None
            }),
            ("PagedComposition::move_to_last_page", |pager| {
                pager.move_to_last_page();
                None
            }),
            ("PagedComposition::dispose", |pager| {
                pager.dispose();
                None
            }),
        ],
    );
    let tokens = cases::<TokenPagedComposition<i32, i32>>(
        || TokenPagedComposition::<i32, i32>::with_loader(None, |_| Ok((vec![1], Some(2)))),
        |pages| {
            format!(
                "{:?} {:?} {}",
                pages.items(),
                pages.current_token(),
                pages.can_load_more()
            )
        },
        &[
            ("TokenPagedComposition::refresh", |pages| {
                Some(pages.refresh())
            }),
            ("TokenPagedComposition::load_more", |pages| {
                Some(pages.load_more(|_| Ok((vec![5], None))))
            }),
            ("TokenPagedComposition::load_next", |pages| {
                Some(pages.load_next())
            }),
            ("TokenPagedComposition::restore", |pages| {
                pages.restore(vec![5], None);
                None
            }),
            ("TokenPagedComposition::reset", |pages| {
                pages.reset();
                None
            }),
            ("TokenPagedComposition::dispose", |pages| {
                pages.dispose();
                None
            }),
        ],
    );
    assert_refused([search, pager, tokens].into_iter().flatten());
}

#[test]
fn collection_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: every chapter 21 collection mutation.
    let _serial = serial();
    let serviced = cases::<ServicedObservableCollection<i32>>(
        || {
            let items = ServicedObservableCollection::new(0);
            items.push(1);
            items.push(2);
            items
        },
        |items| format!("{:?}", items.to_vec()),
        &[
            ("ServicedObservableCollection::push", |items| {
                items.push(3);
                None
            }),
            ("ServicedObservableCollection::remove", |items| {
                assert!(!items.remove(&1));
                None
            }),
            ("ServicedObservableCollection::remove_at", |items| {
                Some(items.remove_at(0).map(drop))
            }),
            ("ServicedObservableCollection::replace", |items| {
                Some(items.replace(0, 3).map(drop))
            }),
            ("ServicedObservableCollection::replace_all", |items| {
                items.replace_all([3]);
                None
            }),
            ("ServicedObservableCollection::move_item", |items| {
                Some(items.move_item(0, 1))
            }),
            ("ServicedObservableCollection::clear", |items| {
                items.clear();
                None
            }),
        ],
    );
    let keyed = cases::<KeyedServicedObservableCollection<i32, i32>>(
        || {
            let items = KeyedServicedObservableCollection::new(0, |item: &i32| Ok(*item));
            items.push(1).unwrap();
            items.push(2).unwrap();
            items
        },
        |items| format!("{:?}", items.to_vec()),
        &[
            ("KeyedServicedObservableCollection::push", |items| {
                Some(items.push(3))
            }),
            ("KeyedServicedObservableCollection::remove", |items| {
                assert!(!items.remove(&1));
                None
            }),
            ("KeyedServicedObservableCollection::remove_at", |items| {
                Some(items.remove_at(0).map(drop))
            }),
            ("KeyedServicedObservableCollection::remove_key", |items| {
                assert_eq!(items.remove_key(&1), None);
                None
            }),
            ("KeyedServicedObservableCollection::replace", |items| {
                Some(items.replace(0, 3).map(drop))
            }),
            ("KeyedServicedObservableCollection::replace_all", |items| {
                Some(items.replace_all([3]))
            }),
            ("KeyedServicedObservableCollection::upsert", |items| {
                Some(items.upsert(3).map(drop))
            }),
            ("KeyedServicedObservableCollection::move_item", |items| {
                Some(items.move_item(0, 1))
            }),
            ("KeyedServicedObservableCollection::clear", |items| {
                items.clear();
                None
            }),
        ],
    );
    let list = cases::<ObservableList<i32>>(
        || {
            let list = ObservableList::new(0);
            list.push(1);
            list.push(2);
            list
        },
        |list| format!("{:?}", list.to_vec()),
        &[
            ("ObservableList::push", |list| {
                list.push(3);
                None
            }),
            ("ObservableList::insert", |list| Some(list.insert(0, 3))),
            ("ObservableList::remove", |list| {
                assert!(!list.remove(&1));
                None
            }),
            ("ObservableList::remove_at", |list| {
                Some(list.remove_at(0).map(drop))
            }),
            ("ObservableList::replace", |list| {
                Some(list.replace(0, 3).map(drop))
            }),
            ("ObservableList::replace_all", |list| {
                list.replace_all([3]);
                None
            }),
            ("ObservableList::clear", |list| {
                list.clear();
                None
            }),
            ("ObservableList::batch_update", |list| {
                list.batch_update(|| unreachable!("a refused batch runs nothing"));
                None
            }),
        ],
    );
    let dictionary = cases::<ObservableDictionary<i32, i32>>(
        || {
            let dictionary = ObservableDictionary::new(0, MessageHub::new());
            dictionary.insert(1, 1);
            dictionary
        },
        |dictionary| format!("{:?} {:?}", dictionary.keys(), dictionary.get(&1)),
        &[
            ("ObservableDictionary::insert", |dictionary| {
                dictionary.insert(1, 2);
                None
            }),
            ("ObservableDictionary::remove", |dictionary| {
                assert_eq!(dictionary.remove(&1), None);
                None
            }),
            ("ObservableDictionary::clear", |dictionary| {
                dictionary.clear();
                None
            }),
        ],
    );
    let multi = cases::<ObservableMultiDictionary<i32, i32, i32>>(
        || {
            let dictionary = ObservableMultiDictionary::new(0);
            dictionary.add(1, 1, 1).unwrap();
            dictionary
        },
        |dictionary| {
            format!(
                "{:?} {:?}",
                dictionary.entries(),
                dictionary.keys1().to_vec()
            )
        },
        &[
            ("ObservableMultiDictionary::add", |dictionary| {
                Some(dictionary.add(2, 2, 2))
            }),
            ("ObservableMultiDictionary::insert", |dictionary| {
                dictionary.insert(1, 1, 2);
                None
            }),
            ("ObservableMultiDictionary::remove", |dictionary| {
                assert_eq!(dictionary.remove(&1, &1), None);
                None
            }),
            ("ObservableMultiDictionary::clear", |dictionary| {
                dictionary.clear();
                None
            }),
        ],
    );
    assert_refused(
        [serviced, keyed, list, dictionary, multi]
            .into_iter()
            .flatten(),
    );
}

#[test]
fn selection_and_change_set_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `SelectionSet`, `ChangeSet`, `ChoiceState` and `TreeSelection`.
    let _serial = serial();
    let selection = cases::<SelectionSet<i32>>(
        || {
            let selection = SelectionSet::new();
            selection.add(1);
            selection
        },
        |selection| format!("{:?}", selection.items()),
        &[
            ("SelectionSet::add", |selection| {
                assert!(!selection.add(2));
                None
            }),
            ("SelectionSet::remove", |selection| {
                assert!(!selection.remove(&1));
                None
            }),
            ("SelectionSet::toggle", |selection| {
                assert!(!selection.toggle(2));
                None
            }),
            ("SelectionSet::add_range", |selection| {
                selection.add_range([2, 3]);
                None
            }),
            ("SelectionSet::replace", |selection| {
                selection.replace([2]);
                None
            }),
            ("SelectionSet::retain", |selection| {
                selection.retain(|_| unreachable!("a refused retain runs nothing"));
                None
            }),
            ("SelectionSet::clear", |selection| {
                selection.clear();
                None
            }),
            ("SelectionSet::dispose", |selection| {
                selection.dispose();
                None
            }),
        ],
    );
    let changes = cases::<ChangeSet<i32>>(
        || {
            let changes = ChangeSet::new();
            changes.mark_added(1);
            changes
        },
        |changes| changes.count().to_string(),
        &[
            ("ChangeSet::mark_added", |changes| {
                changes.mark_added(2);
                None
            }),
            ("ChangeSet::mark_changed", |changes| {
                changes.mark_changed(2);
                None
            }),
            ("ChangeSet::mark_removed", |changes| {
                changes.mark_removed(1);
                None
            }),
            ("ChangeSet::take", |changes| {
                assert!(changes.take().added.is_empty());
                None
            }),
            ("ChangeSet::dispose", |changes| {
                changes.dispose();
                None
            }),
        ],
    );
    let choice = cases::<ChoiceState<i32>>(
        || ChoiceState::new(vec![1, 2]).unwrap(),
        |choice| format!("{} {}", choice.current(), choice.can_select(&2)),
        &[
            ("ChoiceState::select", |choice| {
                choice.select(2);
                None
            }),
            ("ChoiceState::dispose", |choice| {
                choice.dispose();
                None
            }),
        ],
    );
    let tree = cases::<TreeSelection<i32>>(
        || {
            let root = HierarchicalVm::new("root", 0);
            let child = HierarchicalVm::new("child", 1);
            root.add_child(child).unwrap();
            let selection = TreeSelection::new(&root);
            selection.select(&root).unwrap();
            selection
        },
        |selection| format!("{:?}", selection.current().map(|node| node.name())),
        &[
            ("TreeSelection::select", |selection| {
                let child = selection.current().unwrap().children()[0].clone();
                Some(selection.select(&child))
            }),
            ("TreeSelection::clear", |selection| {
                selection.clear();
                None
            }),
            ("TreeSelection::dispose", |selection| {
                selection.dispose();
                None
            }),
        ],
    );
    assert_refused([selection, changes, choice, tree].into_iter().flatten());
}

/// A view of the source's items above 1, on its first visible item, with a
/// log of its `changed` sends and of the stream's completion.
type Projection = (
    FilteredCompositeVm<ComponentVm<i32>>,
    Log,
    Arc<ValueSubscription>,
);

#[test]
fn projection_changes_inside_a_computed_are_refused() {
    // R5.7, R16.7: `FilteredCompositeVm` (prototype `library.ts`:
    // setPredicate, setCurrent, the visible moves, refreshScores), its
    // order, its refresh and its disposal.
    let _serial = serial();
    let hub = MessageHub::new();
    let view = cases::<Projection>(
        || {
            let source = CompositeVm::with_services("source", hub.clone(), NullDispatcher::new());
            for value in 1..=4 {
                let item =
                    ComponentVm::with_model("item", value, hub.clone(), NullDispatcher::new());
                source.add(item).unwrap();
            }
            let view = FilteredCompositeVm::new(source, |item: &ComponentVm<i32>| item.model() > 1);
            let log = Log::new();
            let subscription = view.changed().subscribe_with_completion(
                with!(log => move |()| log.push("changed")),
                with!(log => move || log.push("completed")),
            );
            (view, log, Arc::new(subscription))
        },
        |(view, log, _)| {
            let models: Vec<i32> = view.visible().iter().map(ComponentVm::model).collect();
            let current = view.current().map(|item| item.model());
            format!("{models:?} {current:?} {}", log.len())
        },
        &[
            ("FilteredCompositeVm::set_current", |(view, _, _)| {
                Some(view.set_current(None))
            }),
            ("FilteredCompositeVm::set_predicate", |(view, _, _)| {
                view.set_predicate(|_| true);
                None
            }),
            ("FilteredCompositeVm::set_order", |(view, _, _)| {
                view.set_order(|left, right| right.model().cmp(&left.model()));
                None
            }),
            ("FilteredCompositeVm::clear_order", |(view, _, _)| {
                view.clear_order();
                None
            }),
            ("FilteredCompositeVm::refresh", |(view, _, _)| {
                view.refresh();
                None
            }),
            ("FilteredCompositeVm::refresh_scores", |(view, _, _)| {
                view.refresh_scores();
                None
            }),
            ("FilteredCompositeVm::move_next_visible", |(view, _, _)| {
                view.move_next_visible();
                None
            }),
            (
                "FilteredCompositeVm::move_previous_visible",
                |(view, _, _)| {
                    view.move_previous_visible();
                    None
                },
            ),
            ("FilteredCompositeVm::move_first_visible", |(view, _, _)| {
                view.move_first_visible();
                None
            }),
            ("FilteredCompositeVm::move_last_visible", |(view, _, _)| {
                view.move_last_visible();
                None
            }),
            ("FilteredCompositeVm::dispose", |(view, _, _)| {
                view.dispose();
                None
            }),
        ],
    );
    assert_refused(view);
}

#[test]
fn validator_registrations_inside_a_computed_are_refused() {
    // R5.7, R16.7 (review P3): a registration revalidates and changes the
    // errors, so inside a frame it registers nothing.
    let _serial = serial();
    let form = cases::<FormVm<i32>>(
        || FormVm::new("form", 1),
        |form| format!("{:?} {}", form.errors(), form.is_valid()),
        &[
            ("FormVm::with_field_validator", |form| {
                form.with_field_validator("value", |_: &i32| Some("bad".to_string()));
                None
            }),
            ("FormVm::with_model_validator", |form| {
                form.with_model_validator(|_: &i32| {
                    std::collections::BTreeMap::from([("value".to_string(), "bad".to_string())])
                });
                None
            }),
            ("FormVm::with_clearing_model_validator", |form| {
                form.with_clearing_model_validator(|_: &i32| {
                    std::collections::BTreeMap::from([(
                        "value".to_string(),
                        Some("bad".to_string()),
                    )])
                });
                None
            }),
            ("FormVm::with_validator", |form| {
                drop(
                    form.clone()
                        .with_validator(|_: &i32| vec!["bad".to_string()]),
                );
                None
            }),
        ],
    );
    assert_refused(form);
}
