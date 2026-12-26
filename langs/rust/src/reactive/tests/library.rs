//! Native nodes of the library classes that are not view-models, and the
//! `is_expanded` node of every view-model (R15.1, R15.2, R10.5; #2136): one
//! test per row of the ticket's table, a computed over the getters
//! re-evaluated and announced once per operation; the modal-depth,
//! `is_executing` and serviced-collection cases; the producer order of the
//! form and collection sends (R9.8).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::native::{count, on_hub, Watch};
use super::producer::{messages, on_a, producer};
use super::support::{serial, Log, Names, TestVm};
use crate::reactive::{activate, Computed, Node, NodeValue, VmClass};
use crate::{
    AggregateVm1, AsyncRelayCommand, AsyncResourceVm, ChangeSet, ChoiceState, ComponentVm,
    CompositeVm, DerivedProperty, DiscriminatorVm, ExpandableState, FilteredCompositeVm,
    FilteredCursorPolicy, FormVm, ForwardingComponentVm, GroupVm, HierarchicalVm,
    KeyedServicedObservableCollection, Message, MessageHub, ModalVm, NullDispatcher,
    ObservableDictionary, ObservableList, ObservableMultiDictionary, PagedComposition,
    ReadOnlyObservableList, SearchableState, SelectionSet, ServicedObservableCollection,
    TokenPagedComposition, TreeSelection, ValueStream, VmNode, VmxError, VmxResult,
};

/// The computed of `watch` ran once and was announced once since the last
/// check.
fn assert_once<T: NodeValue>(watch: &Watch<T>, names: &Names, what: &str) {
    assert_eq!(watch.runs(), 1, "{what}: the computed runs once");
    assert_eq!(
        count(&names.take(), "w.c"),
        1,
        "{what}: it is announced once"
    );
}

// ── One test per row of the table ───────────────────────────────────────────

#[test]
fn an_expansion_change_re_evaluates_a_computed_over_is_expanded() {
    // R15.1, R15.2: `ExpandableState::is_expanded`, also through
    // `can_collapse`, and a command execution of the state.
    let _serial = serial();
    let hub = MessageHub::new();
    let state = ExpandableState::new();
    let watch = Watch::new(
        &hub,
        with!(state => move || (state.is_expanded(), state.can_collapse())),
    );
    let names = Names::of(&hub);
    state.expand();
    assert_once(&watch, &names, "expand");
    assert_eq!(watch.c.get(), (true, true));
    state.toggle_expansion();
    assert_once(&watch, &names, "toggle_expansion");
    state.expand_command().execute();
    assert_once(&watch, &names, "expand_command");
    state.expand();
    assert_eq!(watch.runs(), 0, "no change commits nothing");
}

#[test]
fn an_expansion_change_re_evaluates_a_computed_over_the_is_expanded_of_every_view_model() {
    // R15.1, last sentence: every view-model's `is_expanded` announces on
    // the helper channel, so it is a native node.
    let _serial = serial();
    let hub = MessageHub::new();
    macro_rules! follows {
        ($vm:expr) => {{
            let vm = $vm;
            let watch = Watch::new(&hub, with!(vm => move || vm.is_expanded()));
            let names = Names::of(&hub);
            vm.expand();
            assert_once(&watch, &names, stringify!($vm));
            assert!(watch.c.get());
            vm.toggle_expansion();
            assert_once(&watch, &names, stringify!($vm));
            vm.collapse();
            assert_eq!(watch.runs(), 0, "{}: no change", stringify!($vm));
        }};
    }
    follows!(on_hub("component", &hub));
    follows!(CompositeVm::<ComponentVm>::with_services(
        "composite",
        hub.clone(),
        NullDispatcher::new()
    ));
    follows!(GroupVm::<ComponentVm>::with_services(
        "group",
        hub.clone(),
        NullDispatcher::new()
    ));
    follows!(ForwardingComponentVm::new(on_hub("inner", &hub)));
    follows!(AggregateVm1::<ComponentVm>::builder()
        .name("aggregate")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(|| ComponentVm::new("slot"))
        .build()
        .unwrap());
    follows!(AsyncResourceVm::with_services(
        "resource",
        hub.clone(),
        NullDispatcher::new(),
        |_| Ok(1)
    ));
}

#[test]
fn a_discriminator_change_re_evaluates_a_computed_over_its_key_and_modal_depth() {
    // R15.1, R15.2: `active_key`, `current_key`, `is_active` and
    // `modal_depth`; each change is one write.
    let _serial = serial();
    let hub = MessageHub::new();
    let mode = DiscriminatorVm::new(1);
    let watch = Watch::new(
        &hub,
        with!(mode => move || {
            (mode.active_key(), mode.current_key(), mode.is_active(&2), mode.modal_depth())
        }),
    );
    let names = Names::of(&hub);
    mode.set_active_key(2);
    assert_once(&watch, &names, "set_active_key");
    assert_eq!(watch.c.get(), (2, 2, true, 0));
    mode.modal_open(3);
    assert_once(&watch, &names, "modal_open");
    assert_eq!(watch.c.get(), (3, 3, false, 1));
    mode.modal_close();
    assert_once(&watch, &names, "modal_close");
    assert_eq!(watch.c.get(), (2, 2, true, 0));
}

#[test]
fn a_computed_over_modal_depth_follows_every_modal_change_that_keeps_the_key() {
    // R15.1, R15.2 (inference: a stale node would break R15.1): a modal
    // change commits `modal_depth` also when no key message follows.
    let _serial = serial();
    let hub = MessageHub::new();
    let mode = DiscriminatorVm::new(1);
    let watch = Watch::new(&hub, with!(mode => move || mode.modal_depth()));
    let keys = Arc::new(AtomicUsize::new(0));
    let _keys = mode
        .active_key_changes()
        .subscribe(with!(keys => move |_| { keys.fetch_add(1, Ordering::SeqCst); }));
    mode.modal_open(1);
    assert_eq!((watch.runs(), watch.c.get()), (1, 1), "modal_open");
    mode.modal_close();
    assert_eq!((watch.runs(), watch.c.get()), (1, 0), "modal_close");
    mode.modal_open(1);
    mode.modal_open(1);
    assert_eq!(watch.runs(), 2);
    mode.clear_modals();
    assert_eq!((watch.runs(), watch.c.get()), (1, 0), "clear_modals");
    assert_eq!(keys.load(Ordering::SeqCst), 0, "no key message was sent");
}

#[test]
fn a_computed_over_modal_depth_follows_a_disposal_with_an_open_modal() {
    // R15.1: the disposal empties the modal stack and commits `modal_depth`
    // before it releases the nodes.
    let _serial = serial();
    let hub = MessageHub::new();
    let mode = DiscriminatorVm::new(1);
    let watch = Watch::new(&hub, with!(mode => move || mode.modal_depth()));
    let names = Names::of(&hub);
    mode.modal_open(2);
    assert_once(&watch, &names, "modal_open");
    mode.dispose();
    assert_once(&watch, &names, "dispose");
    assert_eq!((mode.modal_depth(), watch.c.get()), (0, 0));
}

#[test]
fn a_form_change_re_evaluates_a_computed_over_each_of_its_getters_when_it_changes() {
    // R15.1, R15.2: `FormVm` `model` (its component's node), `is_dirty`,
    // `errors` (with `error_map` and `field_error`) and `is_valid`. One
    // computed per node: an update commits only the nodes it changed.
    let _serial = serial();
    let hub = MessageHub::new();
    let form = FormVm::new("form", 1);
    form.with_field_validator("value", |model: &i32| {
        (*model < 0).then(|| "negative".to_string())
    });
    let model = Watch::new(&hub, with!(form => move || form.model()));
    let dirty = Watch::new(&hub, with!(form => move || form.is_dirty()));
    let errors = Watch::new(
        &hub,
        with!(form => move || (form.errors(), form.error_map().len(), form.field_error("value"))),
    );
    let valid = Watch::new(&hub, with!(form => move || form.is_valid()));
    let runs = || [model.runs(), dirty.runs(), errors.runs(), valid.runs()];
    form.set_model(-1);
    assert_eq!(runs(), [1, 1, 1, 1], "set_model");
    assert!(!valid.c.get() && dirty.c.get());
    form.revert();
    assert_eq!(runs(), [1, 1, 1, 1], "revert");
    form.set_model(2);
    assert_eq!(runs(), [1, 1, 0, 0], "a valid model keeps the errors");
    form.approve().unwrap();
    assert_eq!(runs(), [0, 1, 0, 0], "an approval moves the snapshot");
    assert!(!dirty.c.get());
    form.with_field_validator("even", |model: &i32| {
        (model % 2 == 0).then(|| "even".to_string())
    });
    assert_eq!(runs(), [0, 0, 1, 1], "a revalidation changes the errors");
    assert_eq!(errors.c.get().0, ["even"]);
}

#[test]
fn a_derived_property_commit_re_evaluates_a_computed_over_its_value() {
    // R15.1, R15.2: `DerivedProperty::value`, by `recompute` and by a source.
    let _serial = serial();
    let hub = MessageHub::new();
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value: i32| value * 10);
    let watch = Watch::new(&hub, with!(property => move || property.value()));
    let names = Names::of(&hub);
    source.send(2);
    assert_once(&watch, &names, "source");
    assert_eq!(watch.c.get(), 20);
    property.recompute(|value| value + 1);
    assert_once(&watch, &names, "recompute");
    assert_eq!(watch.c.get(), 21);
}

#[test]
fn a_derived_property_commits_before_values_delivers() {
    // R15.2: a `values()` subscriber reads a computed over the new value.
    let _serial = serial();
    let hub = MessageHub::new();
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value: i32| value * 10);
    let watch = Watch::new(&hub, with!(property => move || property.value()));
    let log = Log::<String>::default();
    let _values = property.values().subscribe({
        let (log, computed) = (log.clone(), watch.c.clone());
        move |value| log.push(format!("{value}, computed {}", computed.get()))
    });
    source.send(2);
    assert_eq!(log.take(), ["10, computed 10", "20, computed 20"]);
}

#[test]
fn a_term_change_re_evaluates_a_computed_over_the_search_term() {
    // R15.1, R15.2: `SearchableState::search_term`, before the debounced
    // recompute is scheduled; `filtered` reads it too.
    let _serial = serial();
    let hub = MessageHub::new();
    let items = vec!["ab".to_string(), "cd".to_string()];
    let search = SearchableState::new(items, |item: &String, term: &str| item.contains(term))
        .with_debounce(Duration::from_secs(3600));
    let watch = Watch::new(
        &hub,
        with!(search => move || (search.search_term(), search.filtered().len())),
    );
    let names = Names::of(&hub);
    search.set_search_term("a");
    assert_once(&watch, &names, "set_search_term");
    assert_eq!(watch.c.get(), ("a".to_string(), 1));
    search.dispose();
}

#[test]
fn a_page_change_re_evaluates_a_computed_over_the_pager_getters() {
    // R15.1, R15.2: `page_size`, `current_page_index`, `page_count`,
    // `is_paging_enabled` and `current_page` (no `count` getter in Rust).
    let _serial = serial();
    let hub = MessageHub::new();
    let pager = PagedComposition::new(vec![1, 2, 3], 2);
    let watch = Watch::new(
        &hub,
        with!(pager => move || {
            format!(
                "{} {} {} {} {:?}",
                pager.page_size(),
                pager.current_page_index(),
                pager.page_count(),
                pager.is_paging_enabled(),
                pager.current_page()
            )
        }),
    );
    let names = Names::of(&hub);
    pager.move_to_next_page();
    assert_once(&watch, &names, "move_to_next_page");
    assert_eq!(watch.c.get(), "2 1 2 true [3]");
    pager.push(4);
    assert_once(&watch, &names, "push");
    assert_eq!(watch.c.get(), "2 1 2 true [3, 4]");
    pager.set_page_size(0);
    assert_once(&watch, &names, "set_page_size");
    assert_eq!(watch.c.get(), "0 0 1 false [1, 2, 3, 4]");
    pager.remove_at(0);
    assert_once(&watch, &names, "remove_at");
    pager.set_source(vec![9]);
    assert_once(&watch, &names, "set_source");
    assert_eq!(watch.c.get(), "0 0 1 false [9]");
}

#[test]
fn a_load_re_evaluates_a_computed_over_the_token_pager_getters() {
    // R15.1, R15.2: `items`, `current_token` and `has_more`, by a load on
    // this thread and by a refresh on the command's worker, joined.
    let _serial = serial();
    let hub = MessageHub::new();
    let pages = TokenPagedComposition::<i32, i32>::with_loader(None, |token| {
        Ok((vec![token.unwrap_or(0)], Some(7)))
    });
    let watch = Watch::new(
        &hub,
        with!(pages => move || (pages.items(), pages.current_token(), pages.has_more())),
    );
    // The items alone: a load that adds no item commits only the cursor.
    let items = Watch::new(&MessageHub::new(), with!(pages => move || pages.items()));
    let names = Names::of(&hub);
    pages.load_more(|_| Ok((vec![5], None))).unwrap();
    assert_once(&watch, &names, "load_more");
    assert_eq!(watch.c.get(), (vec![5], None, false));
    assert_eq!(items.runs(), 1);
    pages.refresh().unwrap();
    assert_once(&watch, &names, "refresh");
    assert_eq!(watch.c.get(), (vec![0], Some(7), true));
    assert_eq!(items.runs(), 1);
    pages.load_more(|_| Ok((Vec::new(), None))).unwrap();
    assert_once(&watch, &names, "an empty page");
    assert_eq!(items.runs(), 0, "an empty page changes no item");
    pages.restore(vec![3], Some(4));
    assert_once(&watch, &names, "restore");
    assert_eq!(watch.c.get(), (vec![3], Some(4), true));
    assert_eq!(items.runs(), 1);
    pages.reset();
    assert_once(&watch, &names, "reset");
    assert_eq!(watch.c.get(), (Vec::new(), None, true));
    assert_eq!(items.runs(), 1);
    pages.restore(Vec::new(), None);
    assert_once(&watch, &names, "a restore of no items");
    assert_eq!(watch.c.get(), (Vec::new(), None, false));
    assert_eq!(items.runs(), 0, "no item changed");
}

#[test]
fn a_serviced_change_re_evaluates_a_computed_over_the_collection_getters() {
    // R15.1, R15.2: `ServicedObservableCollection` and
    // `KeyedServicedObservableCollection`; each commits when its change is
    // queued.
    let _serial = serial();
    let hub = MessageHub::new();
    let items = ServicedObservableCollection::<i32>::new(0);
    let watch = Watch::new(
        &hub,
        with!(items => move || (items.len(), items.get(0), items.to_vec(), items.is_empty())),
    );
    let names = Names::of(&hub);
    items.push(1);
    assert_once(&watch, &names, "push");
    items.replace(0, 2).unwrap();
    assert_once(&watch, &names, "replace");
    assert_eq!(watch.c.get(), (1, Some(2), vec![2], false));

    let keyed = KeyedServicedObservableCollection::<i32, i32>::new(0, |item| Ok(*item));
    let watch = Watch::new(
        &hub,
        with!(keyed => move || {
            let by_key = (keyed.get_by_key(&1), keyed.contains_key(&2));
            (keyed.len(), keyed.get(0), by_key, keyed.to_vec())
        }),
    );
    keyed.push(1).unwrap();
    assert_once(&watch, &names, "keyed push");
    keyed.upsert(2).unwrap();
    assert_once(&watch, &names, "keyed upsert");
    assert_eq!(keyed.remove_key(&1), Some(1));
    assert_once(&watch, &names, "keyed remove_key");
    assert_eq!(watch.c.get(), (1, Some(2), (None, true), vec![2]));
}

#[test]
fn a_list_change_re_evaluates_a_computed_over_the_list_and_its_read_only_view() {
    // R15.1, R15.2: a list that no container owns commits its own `items`
    // node at the start of its delivery; a batch is one write after its
    // Reset, and a read inside it is fresh. A read-only view reads the
    // list's node.
    let _serial = serial();
    let hub = MessageHub::new();
    let list = ObservableList::<i32>::new(0);
    let view = ReadOnlyObservableList::new(list.clone());
    let watch = Watch::new(
        &hub,
        with!(list, view => move || (list.len(), list.get(0), view.to_vec(), view.is_empty())),
    );
    let names = Names::of(&hub);
    list.push(1);
    assert_once(&watch, &names, "push");
    list.insert(0, 0).unwrap();
    assert_once(&watch, &names, "insert");
    let seen = Log::<usize>::default();
    list.batch_update(with!(list, watch, seen => move || {
        list.push(2);
        seen.push(watch.c.get().0);
        list.push(3);
    }));
    assert_eq!(seen.take(), [3], "a read inside the batch is fresh");
    assert_eq!(watch.runs(), 2, "the batch read ran the computed once");
    assert_eq!(
        count(&names.take(), "w.c"),
        1,
        "the batch is announced once"
    );
    assert_eq!(watch.c.get(), (4, Some(0), vec![0, 1, 2, 3], false));
}

#[test]
fn a_write_inside_a_list_batch_is_announced_before_it_returns() {
    // R6.7, R15.2: a write of user code is its own write, with the commits
    // before it.
    let _serial = serial();
    let hub = MessageHub::new();
    let list = ObservableList::<i32>::new(0);
    let watch = Watch::new(&hub, with!(list => move || list.len()));
    let other = on_hub("other", &hub);
    let size = other.reactive().observable("size", 1).unwrap();
    let names = Arc::new(Names::of(&hub));
    let seen = Log::<Vec<String>>::default();
    list.batch_update(with!(list, size, seen, names => move || {
        size.set(2).unwrap();
        seen.push(names.take());
        list.push(1);
        size.set(3).unwrap();
        seen.push(names.take());
    }));
    let expected: [Vec<String>; 2] = [
        vec!["other.size".into()],
        vec!["other.size".into(), "w.c".into()],
    ];
    assert_eq!(seen.take(), expected);
    assert!(names.take().is_empty());
    assert_eq!(watch.c.get(), 1);
}

#[test]
fn a_view_that_a_hub_batch_reaches_inside_a_list_batch_keeps_what_it_read() {
    // R7.2, R9.4: the view reads the title only when the hub delivers its
    // announcement. A value that is back at its settled value when the
    // outermost batch closes is not announced again. With the hub batch
    // outside, the view reads after it.
    let _serial = serial();
    for (hub_batch_outside, expected) in [(false, "1 rows 2"), (true, "2 rows 2")] {
        let hub = MessageHub::new();
        let rows = ObservableList::<i32>::new(0);
        rows.replace_all(vec![1, 2]);
        let gate = on_hub("gate", &hub);
        let filter = gate.reactive().observable("filter", 1).unwrap();
        let title = Watch::new(
            &hub,
            with!(rows, filter => move || format!("{} rows {}", rows.len(), filter.get())),
        );
        let shown = Log::<String>::default();
        let computed = title.c.clone();
        let _view = hub.subscribe(with!(shown => move |message| {
            if matches!(message, Message::PropertyChanged(change) if change.property_name == "c") {
                shown.push(computed.get());
            }
        }));
        let first = with!(rows, filter => move || {
            filter.set(2).unwrap();
            rows.remove_at(1).unwrap();
        });
        if hub_batch_outside {
            hub.batch(|| {
                rows.batch_update(|| {
                    first();
                    rows.push(3);
                });
            });
        } else {
            rows.batch_update(|| {
                hub.batch(&first);
                rows.push(3);
            });
        }
        let shown = shown.take();
        assert_eq!(shown.last().map(String::as_str), Some(expected));
        assert_eq!(title.c.get(), "2 rows 2");
    }
}

#[test]
fn a_view_that_reads_inside_a_list_batch_must_read_again_when_the_batch_undoes_the_change() {
    // R7.2
    let _serial = serial();
    let hub = MessageHub::new();
    let list = ObservableList::<i32>::new(0);
    let watch = Watch::new(&hub, with!(list => move || list.to_vec()));
    let names = Names::of(&hub);
    let mut shown = Vec::new();
    list.batch_update(|| {
        list.push(1);
        shown = watch.c.get();
        list.clear();
    });
    assert_eq!((shown, watch.c.get()), (vec![1], vec![]));
    assert_eq!(names.take(), [""; 0]);
}

#[test]
fn a_dictionary_change_re_evaluates_a_computed_over_its_getters() {
    // R15.1, R15.2: `ObservableDictionary` `get` and `keys` (no length
    // getter in Rust), and `ObservableMultiDictionary` `entries`, `get`,
    // `contains_key`, `count` and its key views, whose lists commit in
    // their own delivery.
    let _serial = serial();
    let hub = MessageHub::new();
    let dictionary = ObservableDictionary::<i32, i32>::new(0, MessageHub::new());
    let watch = Watch::new(
        &hub,
        with!(dictionary => move || (dictionary.get(&1), dictionary.keys())),
    );
    let names = Names::of(&hub);
    dictionary.insert(1, 10);
    assert_once(&watch, &names, "insert");
    dictionary.insert(1, 11);
    assert_once(&watch, &names, "replace");
    assert_eq!(dictionary.remove(&1), Some(11));
    assert_once(&watch, &names, "remove");
    assert_eq!(watch.c.get(), (None, vec![]));

    let multi = ObservableMultiDictionary::<i32, i32, i32>::new(0);
    // The dictionary's own node, which commits when a change is queued: a
    // replace changes no key view. Its watch is on a hub of its own.
    let entries = Watch::new(
        &MessageHub::new(),
        with!(multi => move || (multi.count(), multi.get(&1, &2))),
    );
    let watch = Watch::new(
        &hub,
        with!(multi => move || {
            format!(
                "{} {:?} {} {:?} {:?} {}",
                multi.count(),
                multi.get(&1, &2),
                multi.contains_key(&1, &2),
                multi.entries(),
                multi.keys1().to_vec(),
                multi.keys2().len()
            )
        }),
    );
    multi.add(1, 2, 3).unwrap();
    assert_once(&watch, &names, "add");
    assert_eq!(entries.runs(), 1);
    assert_eq!(watch.c.get(), "1 Some(3) true [(1, 2, 3)] [1] 1");
    multi.insert(1, 2, 4);
    assert_eq!(entries.runs(), 1, "replace");
    assert_eq!(entries.c.get(), (1, Some(4)));
    assert_once(&watch, &names, "replace");
    multi.clear();
    assert_once(&watch, &names, "clear");
    assert_eq!(entries.runs(), 1);
    assert_eq!(watch.c.get(), "0 None false [] [] 0");
}

#[test]
fn a_selection_set_change_re_evaluates_a_computed_over_its_getters() {
    // R15.1, R15.2: `SelectionSet` `items`, `count` and `contains`; the
    // node commits before the `changed` send.
    let _serial = serial();
    let hub = MessageHub::new();
    let selection = SelectionSet::new();
    let watch = Watch::new(
        &hub,
        with!(selection => move || (selection.items(), selection.count(), selection.contains(&1))),
    );
    let names = Names::of(&hub);
    assert!(selection.add(1));
    assert_once(&watch, &names, "add");
    assert!(selection.toggle(2));
    assert_once(&watch, &names, "toggle");
    selection.retain(|key| *key == 2);
    assert_once(&watch, &names, "retain");
    assert_eq!(watch.c.get(), (vec![2], 1, false));
    assert!(!selection.add(2));
    assert_eq!(watch.runs(), 0, "no change commits nothing");
}

#[test]
fn a_selection_re_evaluates_a_computed_over_the_current_choice_and_its_options() {
    // R15.1, R15.2: `ChoiceState` `current` and `options`; both nodes commit
    // before the `current_changed` send.
    let _serial = serial();
    let hub = MessageHub::new();
    let choice = ChoiceState::new(vec![1, 2, 3]).unwrap();
    let current = Watch::new(&hub, with!(choice => move || choice.current()));
    let names = Names::of(&hub);
    choice.select(2);
    assert_once(&current, &names, "select");
    choice.select_command().execute(3);
    assert_once(&current, &names, "select_command");
    assert_eq!(current.c.get(), 3);
    choice.select(3);
    assert_eq!(current.runs(), 0, "no change commits nothing");

    let options = Watch::new(
        &hub,
        with!(choice => move || {
            choice.options().iter().position(|row| row.is_current).unwrap()
        }),
    );
    choice.select(1);
    assert_eq!(options.runs(), 1);
    assert_eq!(options.c.get(), 0);
}

#[test]
fn a_change_set_mark_or_take_re_evaluates_a_computed_over_its_count() {
    // R15.1, R15.2: `ChangeSet` `count` and `is_empty`; a mark commits only
    // when it adds or removes a key.
    let _serial = serial();
    let hub = MessageHub::new();
    let changes = ChangeSet::new();
    let watch = Watch::new(
        &hub,
        with!(changes => move || (changes.count(), changes.is_empty())),
    );
    let names = Names::of(&hub);
    changes.mark_added(1);
    assert_once(&watch, &names, "mark_added");
    changes.mark_changed(1);
    assert_eq!(
        watch.runs(),
        0,
        "a key that keeps its place commits nothing"
    );
    changes.mark_changed(2);
    assert_once(&watch, &names, "mark_changed");
    changes.mark_removed(1);
    assert_once(&watch, &names, "mark_removed");
    assert_eq!(watch.c.get(), (1, false));
    assert_eq!(changes.take().changed, [2]);
    assert_once(&watch, &names, "take");
    assert_eq!(watch.c.get(), (0, true));
}

#[test]
fn a_tree_selection_change_re_evaluates_a_computed_over_current() {
    // R15.1 decides: `TreeSelection::current` announces on `current_changed`,
    // so it is a native node.
    let _serial = serial();
    let hub = MessageHub::new();
    let root = HierarchicalVm::new("root", 0);
    let child = HierarchicalVm::new("child", 1);
    root.add_child(child.clone()).unwrap();
    let selection = TreeSelection::new(&root);
    let watch = Watch::new(
        &hub,
        with!(selection => move || selection.current().map(|node| node.name())),
    );
    let names = Names::of(&hub);
    selection.select(&child).unwrap();
    assert_once(&watch, &names, "select");
    assert_eq!(watch.c.get().as_deref(), Some("child"));
    // The node leaves the tree: the helper clears itself.
    root.remove_child(&child).unwrap();
    assert_once(&watch, &names, "a removal clears");
    assert_eq!(watch.c.get(), None);
}

#[test]
fn a_disposed_tree_selection_commits_the_node_it_cleared() {
    // R15.1, R15.2: `dispose` sets `current` to `None` without a
    // `current_changed` message, so it commits the node before it drops it.
    let _serial = serial();
    let hub = MessageHub::new();
    let root = HierarchicalVm::new("root", 0);
    let selection = TreeSelection::new(&root);
    selection.select(&root).unwrap();
    let watch = Watch::new(
        &hub,
        with!(selection => move || selection.current().map(|node| node.name())),
    );
    let names = Names::of(&hub);
    selection.dispose();
    assert_once(&watch, &names, "dispose");
    assert_eq!(watch.c.get(), None);
}

#[test]
fn a_dismissal_re_evaluates_a_computed_over_is_dismissed_and_one_over_result() {
    // R15.1, R15.2: `is_dismissed` is a native node, and `result` reads it
    // too. The one dismissal commits it before the completion resolves, so a
    // continuation reads a computed over it fresh. The node is then dropped.
    let _serial = serial();
    for (dismiss, result) in [
        (
            (|modal: &ModalVm<i32>| modal.dismiss(1)) as fn(&ModalVm<i32>),
            1,
        ),
        (ModalVm::dispose, 0),
    ] {
        let modal = ModalVm::new(0);
        let hubs = [MessageHub::new(), MessageHub::new()];
        let dismissed = Watch::new(&hubs[0], with!(modal => move || modal.is_dismissed()));
        let shown = Watch::new(&hubs[1], with!(modal => move || modal.result()));
        let names = [Names::of(&hubs[0]), Names::of(&hubs[1])];
        let node = read_node(&dismissed, "is_dismissed");
        let seen = Log::<(bool, Option<i32>)>::default();
        let computeds = (dismissed.c.clone(), shown.c.clone());
        let _mapped = modal
            .completion()
            .map(with!(seen => move |_| seen.push((computeds.0.get(), computeds.1.get()))));
        dismiss(&modal);
        assert_eq!(seen.take(), [(true, Some(result))]);
        assert_once(&dismissed, &names[0], "is_dismissed");
        assert_once(&shown, &names[1], "result");
        assert_eq!((dismissed.c.get(), shown.c.get()), (true, Some(result)));
        assert!(node.upgrade().is_none(), "the dismissal dropped the node");
        modal.dismiss(2);
        assert_eq!(shown.runs(), 0, "a second dismissal changes nothing");
        let later = Watch::new(&hubs[0], with!(modal => move || modal.is_dismissed()));
        let data = crate::lock(&later.c.0.node.data);
        assert!(
            data.sources.iter().all(|node| node.name != "is_dismissed"),
            "a read after the dismissal records nothing"
        );
    }
}

#[test]
fn an_effect_over_a_node_that_a_disposal_changed_runs_again() {
    // R6.6 (c), R15.1: the settle finds a reaction by the edges of the
    // changed node, so the disposal keeps them.
    let _serial = serial();
    let vm = TestVm::new("reader");
    let modal = ModalVm::new(0);
    let root = HierarchicalVm::new("root", 0);
    let selection = TreeSelection::new(&root);
    selection.select(&root).unwrap();
    let seen = Log::<(bool, bool)>::default();
    let effect = vm.effect(with!(modal, selection, seen => move || {
        seen.push((modal.is_dismissed(), selection.current().is_some()));
    }));
    effect.start().unwrap();
    assert_eq!(seen.take(), [(false, true)]);
    modal.dismiss(1);
    assert_eq!(seen.take(), [(true, true)]);
    selection.dispose();
    assert_eq!(seen.take(), [(true, false)]);
}

/// The node `name` that the computed of `watch` read, held weakly.
pub(super) fn read_node<T>(watch: &Watch<T>, name: &str) -> Weak<Node> {
    let data = crate::lock(&watch.c.0.node.data);
    let node = data
        .sources
        .iter()
        .find(|source| source.name == name)
        .unwrap_or_else(|| panic!("the computed reads `{name}`"));
    Arc::downgrade(node)
}

/// A computed over `read` of `subject` reads the node `name`, and nothing
/// keeps that node after `dispose` (R15.1, R17.1).
pub(super) fn assert_released<S, T>(
    hub: &MessageHub,
    subject: S,
    name: &str,
    read: fn(&S) -> T,
    dispose: fn(&S),
) where
    S: Clone + Send + Sync + 'static,
    T: NodeValue,
{
    let watch = Watch::new(hub, with!(subject => move || read(&subject)));
    let node = read_node(&watch, name);
    dispose(&subject);
    assert!(node.upgrade().is_none(), "{name}: the disposal released it");
}

#[test]
fn a_disposal_releases_the_native_nodes_of_every_library_object() {
    // R15.1, R17.1: each class with a `dispose` drops its table there.
    let _serial = serial();
    let hub = MessageHub::new();
    assert_released(
        &hub,
        ExpandableState::new(),
        "is_expanded",
        ExpandableState::is_expanded,
        ExpandableState::dispose,
    );
    assert_released(
        &hub,
        DiscriminatorVm::new(1),
        "modal_depth",
        DiscriminatorVm::modal_depth,
        DiscriminatorVm::dispose,
    );
    assert_released(
        &hub,
        FormVm::new("form", 1),
        "is_approving",
        FormVm::is_approving,
        FormVm::dispose,
    );
    assert_released(
        &hub,
        DerivedProperty::new(1),
        "value",
        DerivedProperty::value,
        DerivedProperty::dispose,
    );
    assert_released(
        &hub,
        SearchableState::new(vec![1], |_, _| true),
        "search_term",
        SearchableState::search_term,
        SearchableState::dispose,
    );
    assert_released(
        &hub,
        PagedComposition::new(vec![1], 1),
        "page_size",
        PagedComposition::page_size,
        PagedComposition::dispose,
    );
    assert_released(
        &hub,
        TokenPagedComposition::<i32, i32>::new(None),
        "items",
        TokenPagedComposition::items,
        TokenPagedComposition::dispose,
    );
    assert_released(
        &hub,
        ChangeSet::<i32>::new(),
        "count",
        ChangeSet::count,
        ChangeSet::dispose,
    );
    assert_released(
        &hub,
        ChoiceState::new(vec![1, 2]).unwrap(),
        "options",
        |choice| choice.options().len(),
        ChoiceState::dispose,
    );
    assert_released(
        &hub,
        AsyncRelayCommand::new(|_token| Ok(())),
        "is_executing",
        AsyncRelayCommand::is_executing,
        AsyncRelayCommand::dispose,
    );
    let root = HierarchicalVm::new("root", 0);
    assert_released(
        &hub,
        TreeSelection::new(&root),
        "current",
        |selection| selection.current().map(|node| node.name()),
        TreeSelection::dispose,
    );
    let (_source, view) = even_view(&hub);
    assert_released(
        &hub,
        view,
        "visible",
        FilteredCompositeVm::visible_count,
        FilteredCompositeVm::dispose,
    );
}

#[test]
fn a_disposal_releases_the_native_nodes_of_a_library_object() {
    // R15.1, R17.1: `dispose` drops the table; the dependent keeps its value,
    // loses the edge, and a later read records nothing.
    let _serial = serial();
    let hub = MessageHub::new();
    let selection = SelectionSet::new();
    let watch = Watch::new(&hub, with!(selection => move || selection.count()));
    let node = read_node(&watch, "items");
    selection.add(1);
    assert_eq!(watch.runs(), 1);
    selection.dispose();
    assert!(node.upgrade().is_none(), "nothing keeps the released node");
    assert_eq!(watch.runs(), 0, "a release is no write");
    assert_eq!(watch.c.get(), 1, "the dependent keeps its value");
}

#[test]
fn a_library_publication_holds_the_drain_until_its_sends_return() {
    // R15.2: a write that a `value_changes()` subscriber makes is announced
    // after the property's `value_changed` send, not between its sends.
    let _serial = serial();
    let hub = MessageHub::new();
    let w = on_hub("w", &hub);
    let s = w.reactive().observable("s", 0).unwrap();
    let property = DerivedProperty::new(0);
    let log = Log::new();
    let _write = property
        .value_changes()
        .subscribe(with!(s => move |value| s.set(value).unwrap()));
    let _value = property
        .value_changed()
        .subscribe(with!(log => move |_| log.push("value_changed")));
    let _announced = hub.subscribe(with!(log => move |message| {
        if let crate::Message::PropertyChanged(message) = message {
            log.push(format!("{}.{}", message.sender_name, message.property_name));
        }
    }));
    property.recompute(|value| value + 1);
    assert_eq!(log.take(), ["value_changed", "w.s"]);
}

// ── The filtered view and a form approval (R15.1, R15.2) ───────────────────

/// A view-model `w` on `hub` with the computed `c` over `evaluate`, not yet
/// activated, so a library subscriber can subscribe before it.
pub(super) fn computed_on<T: NodeValue>(
    hub: &MessageHub,
    evaluate: impl Fn() -> T + Send + Sync + 'static,
) -> (ComponentVm, Computed<T>) {
    let w = on_hub("w", hub);
    let c = w.reactive().computed("c", evaluate).unwrap();
    (w, c)
}

/// A source of items 1 to 4 and a view of its even items with no current
/// item.
fn even_view(
    hub: &MessageHub,
) -> (
    CompositeVm<ComponentVm<i32>>,
    FilteredCompositeVm<ComponentVm<i32>>,
) {
    let source = CompositeVm::with_services("source", hub.clone(), NullDispatcher::new());
    for value in 1..=4 {
        let item = ComponentVm::with_model("item", value, hub.clone(), NullDispatcher::new());
        source.add(item).unwrap();
    }
    let view = FilteredCompositeVm::with_cursor_policy(
        source.clone(),
        |item: &ComponentVm<i32>| item.model() % 2 == 0,
        FilteredCursorPolicy::Clear,
    );
    (source, view)
}

#[test]
fn a_projection_change_is_read_fresh_by_the_view_subscribers_and_announced_once() {
    // R15.1: `FilteredCompositeVm::visible` (and `visible_count`) announces
    // on `visible_changed`, `current` on `changed`; R15.2: they commit
    // before either send, so subscribers that subscribed first read a
    // computed over them fresh.
    let _serial = serial();
    let hub = MessageHub::new();
    let (source, view) = even_view(&hub);
    let models = |items: Vec<ComponentVm<i32>>| -> Vec<i32> {
        items.iter().map(ComponentVm::model).collect()
    };
    let (w, c) = computed_on(
        &hub,
        with!(view => move || (models(view.visible()), view.current().map(|item| item.model()))),
    );
    let seen = Log::new();
    let _visible = view
        .visible_changed()
        .subscribe(with!(c, seen => move |()| seen.push(format!("visible {:?}", c.get()))));
    let _changed = view
        .changed()
        .subscribe(with!(c, seen => move |()| seen.push(format!("changed {:?}", c.get()))));
    activate(&w);
    let names = Names::of(&hub);
    view.set_predicate(|item| item.model() > 2);
    assert_eq!(
        seen.take(),
        ["visible ([3, 4], None)", "changed ([3, 4], None)"]
    );
    assert_eq!(count(&names.take(), "w.c"), 1, "set_predicate");
    let four = view.visible()[1].clone();
    view.set_current(Some(four)).unwrap();
    assert_eq!(seen.take(), ["changed ([3, 4], Some(4))"]);
    assert_eq!(count(&names.take(), "w.c"), 1, "set_current");
    source
        .add(ComponentVm::with_model(
            "item",
            5,
            hub.clone(),
            NullDispatcher::new(),
        ))
        .unwrap();
    assert_eq!(seen.take()[0], "visible ([3, 4, 5], Some(4))");
    assert_eq!(count(&names.take(), "w.c"), 1, "a source change");
}

#[test]
fn a_projection_commits_only_the_view_nodes_that_changed() {
    // R15.2: a cursor move commits `current` only; a recompute commits
    // `visible`, and `current` when the cursor policy moved it.
    let _serial = serial();
    let hub = MessageHub::new();
    let (_source, view) = even_view(&hub);
    let visible = Watch::new(&hub, with!(view => move || view.visible_count()));
    let current = Watch::new(
        &hub,
        with!(view => move || view.current().map(|item| item.model())),
    );
    view.move_last_visible();
    assert_eq!((visible.runs(), current.runs()), (0, 1), "a move");
    assert_eq!(current.c.get(), Some(4));
    view.refresh();
    assert_eq!(
        (visible.runs(), current.runs()),
        (1, 0),
        "a refresh keeps the cursor"
    );
    view.set_predicate(|item| item.model() % 2 == 1);
    assert_eq!(
        (visible.runs(), current.runs()),
        (1, 1),
        "the cursor policy clears it"
    );
    assert_eq!(current.c.get(), None);
}

#[test]
fn an_approval_is_read_fresh_by_its_observers_and_announced_at_admission_and_settlement() {
    // R15.1: `FormVm::is_approving` announces on the eligibility change at
    // admission and settlement, and `snapshot` on the approved notification;
    // R15.2: each is committed first, and admission and settlement are each
    // one write.
    let _serial = serial();
    let hub = MessageHub::new();
    let form = FormVm::new("form", 1);
    form.set_model(2);
    let (w, c) = computed_on(
        &hub,
        with!(form => move || (form.is_approving(), form.snapshot())),
    );
    let seen = Log::<(bool, i32)>::default();
    let _eligibility = form
        .approve_command()
        .can_execute_changed()
        .subscribe(with!(c, seen => move |_| seen.push(c.get())));
    let _approved = form.subscribe_approved(with!(c, seen => move |_| seen.push(c.get())));
    activate(&w);
    let names = Names::of(&hub);
    form.approve().unwrap();
    assert_eq!(seen.take(), [(true, 1), (false, 2), (false, 2)]);
    assert_eq!(count(&names.take(), "w.c"), 2, "admission and settlement");

    let approving = Watch::new(&hub, with!(form => move || form.is_approving()));
    let snapshot = Watch::new(&hub, with!(form => move || form.snapshot()));
    form.set_model(3);
    assert_eq!((approving.runs(), snapshot.runs()), (0, 0), "an edit");
    form.approve().unwrap();
    assert_eq!((approving.runs(), snapshot.runs()), (2, 1), "an approval");
    form.reset(5);
    assert_eq!((approving.runs(), snapshot.runs()), (0, 1), "a reset");
    assert_eq!(snapshot.c.get(), 5);
}

// ── The ticket's other acceptance cases ─────────────────────────────────────

#[test]
fn a_serviced_subscriber_that_pushes_again_reads_a_computed_over_len_fresh() {
    // R15.2: the second push commits when it is queued, inside the first
    // push's delivery, so the subscriber reads the new length.
    let _serial = serial();
    let hub = MessageHub::new();
    let items = ServicedObservableCollection::<i32>::new(0);
    let watch = Watch::new(&hub, with!(items => move || items.len()));
    let seen = Log::<usize>::default();
    let _subscriber = items
        .collection_changed()
        .subscribe(with!(items, watch, seen => move |_| {
            if items.to_vec() == [1] {
                seen.push(watch.c.get());
                items.push(2);
                seen.push(watch.c.get());
            }
        }));
    let names = Names::of(&hub);
    items.push(1);
    assert_eq!(seen.take(), [1, 2]);
    assert_eq!(count(&names.take(), "w.c"), 1, "one write, announced once");
    assert_eq!(watch.c.get(), 2);
}

#[test]
fn is_executing_is_announced_at_start_and_completion_and_raises_twice() {
    // R10.5, R15.1, R15.2: the start raise and the completion send commit
    // `is_executing` first, so a `can_execute_changed()` subscriber reads a
    // computed over it fresh; the subscriber receives exactly two messages.
    let _serial = serial();
    let hub = MessageHub::new();
    let command = AsyncRelayCommand::new(|_token| Ok(()));
    let watch = Watch::new(&hub, with!(command => move || command.is_executing()));
    let seen = Log::<bool>::default();
    let _raised = command
        .can_execute_changed()
        .subscribe(with!(watch, seen => move |_| seen.push(watch.c.get())));
    let names = Names::of(&hub);
    command.execute_async().join().unwrap().unwrap();
    assert_eq!(seen.take(), [true, false], "two raises, each read fresh");
    assert_eq!(
        count(&names.take(), "w.c"),
        2,
        "announced at start and completion"
    );
    assert!(!watch.c.get());
}

// ── Producer order (R9.8) ────────────────────────────────────────────────────

/// P, an activated view-model on `hub` whose state `a` and computed `b`
/// announce; `send` runs in a hub observer of P's `a`, while `b` is queued.
/// Returns the hub messages, as `messages` formats them.
fn sent_while_b_is_queued<V: VmClass + VmNode>(
    hub: &MessageHub,
    p: &V,
    send: impl Fn() + Send + Sync + 'static,
) -> Vec<String> {
    let (a, _b) = producer(p);
    let _send = on_a(hub, p.id(), send);
    let recorder = hub.record(64);
    a.set(1).unwrap();
    messages(&recorder)
}

#[test]
fn a_serviced_collection_delivers_its_owners_queued_announcements_first() {
    // R9.8: the sends keyed by `owner_id`.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let items = ServicedObservableCollection::<i32>::with_hub(p.id(), hub.clone());
    let sent = sent_while_b_is_queued(&hub, &p, with!(items => move || items.push(1)));
    assert_eq!(sent, ["p.a", "p.b", "ServicedObservableCollection:items"]);
}

#[test]
fn a_keyed_serviced_collection_delivers_its_owners_queued_announcements_first() {
    // R9.8: the sends keyed by `owner_id`.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let items =
        KeyedServicedObservableCollection::<i32, i32>::with_hub(p.id(), hub.clone(), |item| {
            Ok(*item)
        });
    let sent = sent_while_b_is_queued(&hub, &p, with!(items => move || items.push(1).unwrap()));
    assert_eq!(
        sent,
        ["p.a", "p.b", "KeyedServicedObservableCollection:items"]
    );
}

#[test]
fn a_list_that_no_container_owns_delivers_its_owners_queued_announcements_first() {
    // R9.8: the `ObservableList` sends that #2131 does not cover.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let list = ObservableList::<i32>::with_hub(p.id(), hub.clone());
    let sent = sent_while_b_is_queued(&hub, &p, with!(list => move || list.push(1)));
    assert_eq!(
        sent,
        ["p.a", "p.b", "ObservableList:items", "ObservableList.Count"]
    );
}

#[test]
fn an_expansion_change_delivers_the_queued_announcements_before_the_flag_changes() {
    // R9.8, R15.2: as for a status transition, an observer of the flushed
    // announcement still reads the old flag.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let seen = Log::<bool>::default();
    let _local = p
        .property_changed()
        .subscribe(with!(p, seen => move |name| {
            if name == "b" {
                seen.push(p.is_expanded());
            }
        }));
    let sent = sent_while_b_is_queued(&hub, &p, with!(p => move || p.expand()));
    assert_eq!(sent, ["p.a", "p.b", "p.is_expanded"]);
    assert_eq!(seen.take(), [false]);
}

#[test]
fn a_dictionary_delivers_its_owners_queued_announcements_first() {
    // R9.8: the `ObservableDictionary` hub send.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let dictionary = ObservableDictionary::<i32, i32>::new(p.id(), hub.clone());
    let sent = sent_while_b_is_queued(
        &hub,
        &p,
        with!(dictionary => move || dictionary.insert(1, 1)),
    );
    assert_eq!(sent, ["p.a", "p.b", "ObservableDictionary:items"]);
}

#[test]
fn a_multi_dictionary_delivers_its_owners_queued_announcements_first() {
    // R9.8: the sends keyed by `owner_id`.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let dictionary = ObservableMultiDictionary::<i32, i32, i32>::with_hub(p.id(), hub.clone());
    dictionary.insert(1, 2, 3);
    // A replace changes no key view, whose lists would flush too.
    let sent = sent_while_b_is_queued(
        &hub,
        &p,
        with!(dictionary => move || dictionary.insert(1, 2, 4)),
    );
    assert_eq!(sent, ["p.a", "p.b", "ObservableMultiDictionary:items"]);
}

/// A form `p` on `hub` and a log of its component's VM-local names and of
/// its `errors_changed`, eligibility-change and approval-error sends, in
/// delivery order. Those hubs deliver at once, while the hub that a graph
/// announcement goes to is still delivering P's `a`; so the VM-local
/// emission shows when the component's queued announcements were delivered
/// (R9.8).
struct FormLog {
    form: FormVm<i32>,
    log: Log,
    _subscriptions: Vec<crate::Subscription>,
    _local: crate::PropertyChangedSubscription,
}

// The deprecated accessors are the streams of the sends under test.
#[allow(deprecated)]
fn form_log(hub: &MessageHub, strict: bool, persister: fn(&i32) -> VmxResult<()>) -> FormLog {
    let form = FormVm::with_options("p", 1, persister, strict, hub.clone());
    form.with_field_validator("value", |model: &i32| {
        (*model < 0).then(|| "negative".to_string())
    });
    let log = Log::new();
    let subscriptions = vec![
        form.errors_changed()
            .subscribe(with!(log => move |_| log.push("errors_changed"))),
        form.approve_command()
            .can_execute_changed()
            .subscribe(with!(log => move |_| log.push("eligibility"))),
        form.approve_errors()
            .subscribe(with!(log => move |_| log.push("approve_error"))),
    ];
    let local = form
        .component
        .property_changed()
        .subscribe(with!(log => move |name| log.push(name)));
    FormLog {
        form,
        log,
        _subscriptions: subscriptions,
        _local: local,
    }
}

#[test]
fn a_form_delivers_its_components_queued_announcements_before_errors_changed() {
    // R9.8: the `errors_changed` send names the form's component. P's own
    // `a` reaches its VM-local stream after the hub observer returns.
    let _serial = serial();
    let hub = MessageHub::new();
    let FormLog { form, log, .. } = &form_log(&hub, false, |_| Ok(()));
    let (a, _b) = producer(&form.component);
    let _set = on_a(
        &hub,
        form.component.id(),
        with!(form => move || form.set_model(-1)),
    );
    a.set(1).unwrap();
    assert_eq!(
        log.take(),
        ["b", "errors_changed", "eligibility", "model", "a"]
    );
}

#[test]
fn a_form_delivers_its_components_queued_announcements_before_the_eligibility_raise() {
    // R9.8: a strict form whose update changes only its dirty gate raises
    // the eligibility change first.
    let _serial = serial();
    let hub = MessageHub::new();
    let FormLog { form, log, .. } = &form_log(&hub, true, |_| Ok(()));
    let (a, _b) = producer(&form.component);
    let _set = on_a(
        &hub,
        form.component.id(),
        with!(form => move || form.set_model(2)),
    );
    a.set(1).unwrap();
    assert_eq!(log.take(), ["b", "eligibility", "model", "a"]);
}

#[test]
fn a_form_delivers_its_components_queued_announcements_before_form_reverted() {
    // R9.8: a revert that keeps the errors sends `FormReverted` first, on
    // the form's hub.
    let _serial = serial();
    let hub = MessageHub::new();
    let form = FormVm::with_options("p", 1, |_| Ok(()), false, hub.clone());
    form.set_model(2);
    let sent = sent_while_b_is_queued(&hub, &form.component, with!(form => move || form.revert()));
    assert_eq!(sent, ["p.a", "p.b", "p:other", "p.model"]);
}

#[test]
fn a_form_delivers_its_components_queued_announcements_before_an_approval_error() {
    // R9.8: an eligibility observer of the failed settlement writes P's
    // state while the graph drain runs, so `a` and `b` are queued again
    // when the approve command sends the failure.
    let _serial = serial();
    let hub = MessageHub::new();
    let FormLog { form, log, .. } = &form_log(&hub, false, |_| {
        Err(VmxError::InvalidArgument("offline".to_string()))
    });
    let (a, _b) = producer(&form.component);
    let raises = Arc::new(AtomicUsize::new(0));
    let _write =
        form.approve_command()
            .can_execute_changed()
            .subscribe(with!(a, raises => move |_| {
                if raises.fetch_add(1, Ordering::SeqCst) == 1 {
                    a.set(2).unwrap();
                }
            }));
    let _approve = on_a(
        &hub,
        form.component.id(),
        with!(form => move || form.approve_command().execute()),
    );
    a.set(1).unwrap();
    assert_eq!(
        log.take(),
        [
            "b",
            "eligibility",
            "eligibility",
            "a",
            "b",
            "approve_error",
            "a"
        ]
    );
}
