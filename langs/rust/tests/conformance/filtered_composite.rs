use std::cmp::Ordering;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use vmx::{ComponentVm, CompositeVm, FilteredCompositeVm, FilteredCursorPolicy};

fn child(model: i32) -> ComponentVm<i32> {
    ComponentVm::with_model(
        "child",
        model,
        vmx::MessageHub::new(),
        vmx::NullDispatcher::new(),
    )
}

fn source_with(values: &[i32]) -> CompositeVm<ComponentVm<i32>> {
    let source = CompositeVm::new("source");
    for value in values {
        source.add(child(*value)).unwrap();
    }
    source
}

#[test]
fn filtered_cursor_defaults_to_snap_to_first() {
    let source = source_with(&[1, 2]);

    let filtered = FilteredCompositeVm::new(source, |_| true);

    assert_eq!(filtered.current().unwrap().model(), 1);
}

/// COMP-028 — FilteredCompositeVM visible projection
#[test]
fn filtered_visible_projection_preserves_source_order() {
    let source = source_with(&[1, 2, 3, 4]);
    let filtered = FilteredCompositeVm::new(source, |vm: &ComponentVm<i32>| vm.model() % 2 == 0);

    let visible = filtered
        .visible()
        .into_iter()
        .map(|vm| vm.model())
        .collect::<Vec<_>>();

    assert_eq!(visible, vec![2, 4]);
}

/// COMP-029 — FilteredCompositeVM visible count
#[test]
fn filtered_visible_count_matches_projection_length() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source, |vm: &ComponentVm<i32>| vm.model() >= 2);

    assert_eq!(filtered.visible_count(), 2);
}

/// COMP-030 — FilteredCompositeVM current maps to visible domain
#[test]
fn filtered_current_must_be_visible() {
    let source = source_with(&[1, 2, 3, 4]);
    let hidden = source.items()[0].clone();
    let first_visible = source.items()[1].clone();
    let visible = source.items()[3].clone();
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() % 2 == 0);
    // Default snap-to-first lands on the first visible item; select a
    // different (non-first) visible item so the assertion is not vacuous.
    assert_eq!(filtered.current().unwrap().id(), first_visible.id());

    filtered.set_current(Some(visible.clone())).unwrap();

    assert_eq!(filtered.current().unwrap().id(), visible.id());
    assert_ne!(visible.id(), first_visible.id());
    assert!(filtered.set_current(Some(hidden)).is_err());
    assert_eq!(filtered.current().unwrap().id(), visible.id());
}

/// COMP-031 — predicate change recomputes projection
#[test]
fn predicate_change_recomputes_projection() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source, |vm: &ComponentVm<i32>| vm.model() == 1);

    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() >= 2);

    let visible = filtered
        .visible()
        .into_iter()
        .map(|vm| vm.model())
        .collect::<Vec<_>>();
    assert_eq!(visible, vec![2, 3]);
}

/// COMP-032 — source mutation reconciles projection
#[test]
fn source_mutation_recomputes_projection() {
    let source = source_with(&[1]);
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() >= 2);

    source.add(child(2)).unwrap();

    assert_eq!(filtered.visible()[0].model(), 2);
}

/// COMP-032 — a source removal or clear reconciles the filtered current item
#[test]
fn source_removal_and_clear_reconcile_current() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    let second = source.items()[1].clone();
    filtered.set_current(Some(second.clone())).unwrap();

    source.remove(&second).unwrap();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));

    source.clear().unwrap();
    assert!(filtered.current().is_none());

    let source = source_with(&[1, 2]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    filtered.set_current(None).unwrap();
    assert!(
        filtered.current().is_none(),
        "an explicit clear stays cleared"
    );
    source.add(child(3)).unwrap();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));

    // A clear made after an unread source change also sticks.
    source.add(child(4)).unwrap();
    filtered.set_current(None).unwrap();
    assert!(filtered.current().is_none());
}

/// COMP-035 — a disposed projection ignores its mutators
#[test]
fn disposed_projection_ignores_its_mutators() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    filtered.dispose();

    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() == 3);
    filtered.set_current(None).unwrap();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));
    filtered.move_next_visible();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));
    filtered.move_previous_visible();

    let visible: Vec<i32> = filtered.visible().iter().map(|vm| vm.model()).collect();
    assert_eq!(visible, vec![1, 2, 3]);
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));
}

/// COMP-035 — the frozen current item is a member of the frozen projection
#[test]
fn dispose_freezes_a_reconciled_current_item() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    let first = source.items()[0].clone();
    source.remove(&first).unwrap();

    filtered.dispose();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(2));
    filtered.set_cursor_policy(FilteredCursorPolicy::Clear);
    filtered.refresh();
    filtered.refresh_scores();

    let visible: Vec<i32> = filtered.visible().iter().map(|vm| vm.model()).collect();
    assert_eq!(visible, vec![2, 3]);
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(2));
}

/// COMP-033 — filtered cursor policies
#[test]
#[allow(deprecated)]
fn cursor_policies_snap_clear_and_preserve_alias() {
    let source = source_with(&[1, 2, 3]);
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() >= 2);
    filtered
        .set_current(Some(source.items()[1].clone()))
        .unwrap();

    filtered.set_cursor_policy(FilteredCursorPolicy::Clear);
    filtered.refresh();
    assert_eq!(filtered.current().unwrap().model(), 2);
    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() == 3);
    assert!(filtered.current().is_none());

    filtered
        .set_current(Some(source.items()[2].clone()))
        .unwrap();
    filtered.set_cursor_policy(FilteredCursorPolicy::SnapToFirst);
    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() >= 1);
    filtered
        .set_current(Some(source.items()[2].clone()))
        .unwrap();
    filtered.refresh();
    assert_eq!(filtered.current().unwrap().model(), 3);
    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() == 1);
    assert_eq!(filtered.current().unwrap().model(), 1);

    let preserve = FilteredCompositeVm::with_cursor_policy(
        source.clone(),
        |_: &ComponentVm<i32>| true,
        FilteredCursorPolicy::PreserveIfVisible,
    );
    preserve
        .set_current(Some(source.items()[1].clone()))
        .unwrap();
    preserve.refresh();
    assert_eq!(preserve.current().unwrap().model(), 2);
    preserve.set_predicate(|vm: &ComponentVm<i32>| vm.model() == 3);
    assert!(preserve.current().is_none());

    filtered.set_current(None).unwrap();
    filtered.refresh();
    assert_eq!(filtered.current().unwrap().model(), 1);
}

#[test]
#[allow(deprecated)]
fn preserve_if_visible_keeps_only_a_visible_current_item() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    filtered.set_cursor_policy(FilteredCursorPolicy::PreserveIfVisible);
    filtered
        .set_current(Some(source.items()[1].clone()))
        .unwrap();

    filtered.refresh();
    assert_eq!(filtered.current().unwrap().model(), 2);

    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() != 2);
    assert!(filtered.current().is_none());
}

/// COMP-034 — visible navigation
#[test]
fn visible_navigation_clamps_at_bounds() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source, |vm: &ComponentVm<i32>| vm.model() >= 1);

    assert_eq!(filtered.current().unwrap().model(), 1);
    filtered.move_next_visible();
    assert_eq!(filtered.current().unwrap().model(), 2);
    filtered.move_next_visible();
    assert_eq!(filtered.current().unwrap().model(), 3);
    filtered.move_next_visible();
    assert_eq!(filtered.current().unwrap().model(), 3);
    filtered.move_previous_visible();
    assert_eq!(filtered.current().unwrap().model(), 2);
}

/// COMP-035 — filtered view disposal
#[test]
fn disposed_filtered_view_freezes_projection() {
    let source = source_with(&[1, 2]);
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() >= 1);
    filtered.dispose();

    source.add(child(3)).unwrap();

    assert_eq!(filtered.visible_count(), 2);
}

/// DISP-006 — disposable collection/projection helpers perform terminal work once
#[test]
fn repeated_filtered_view_dispose_keeps_one_frozen_projection() {
    let source = source_with(&[1, 2]);
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() >= 1);
    filtered.dispose();
    filtered.dispose();

    source.add(child(3)).unwrap();
    filtered.set_predicate(|_: &ComponentVm<i32>| true);

    assert_eq!(filtered.visible_count(), 2);
}

/// COMP-036 — scored filter orders by score with stable ties
#[test]
fn scored_filter_orders_by_descending_score_with_stable_ties() {
    let source = source_with(&[1, 2, 3, 4]);
    let scores = HashMap::from([(1, 5), (2, 7), (3, 7)]);
    let filtered = FilteredCompositeVm::scored(source, move |vm: &ComponentVm<i32>| {
        scores.get(&vm.model()).copied()
    });

    let visible = filtered
        .visible()
        .into_iter()
        .map(|vm| vm.model())
        .collect::<Vec<_>>();

    assert_eq!(visible, vec![2, 3, 1]);
}

/// COMP-037 — scored filter can recompute ordering
#[test]
fn scored_filter_can_recompute_ordering() {
    let source = source_with(&[1, 2]);
    let scores = Arc::new(Mutex::new(HashMap::from([(1, 1), (2, 2)])));
    let scores_inner = scores.clone();
    let filtered = FilteredCompositeVm::scored(source, move |vm: &ComponentVm<i32>| {
        scores_inner.lock().unwrap().get(&vm.model()).copied()
    });

    scores.lock().unwrap().insert(1, 3);
    filtered.refresh_scores();

    assert_eq!(filtered.visible()[0].model(), 1);
}

/// COMP-035 — dispose freezes the last projection: a predicate input change that
/// no refresh applied changes neither the frozen items nor the frozen current item
#[test]
fn dispose_freezes_the_last_projection_after_an_unrefreshed_predicate_change() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let source = source_with(&[1, 2]);
    let hide_first = Arc::new(AtomicBool::new(false));
    let hidden = hide_first.clone();
    let filtered = FilteredCompositeVm::new(source, move |vm: &ComponentVm<i32>| {
        !(hidden.load(Ordering::SeqCst) && vm.model() == 1)
    });
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));

    hide_first.store(true, Ordering::SeqCst);
    filtered.dispose();

    let visible: Vec<i32> = filtered.visible().iter().map(|vm| vm.model()).collect();
    assert_eq!(
        visible,
        vec![1, 2],
        "the frozen projection is the last recompute's (COMP-061)"
    );
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(1),
        "the frozen current item is a member of the frozen projection"
    );
}

/// Spec/06 §9 cursor policy at construction: the policy sets the start state
#[test]
#[allow(deprecated)]
fn constructor_cursor_policy_sets_the_initial_current_item() {
    let all = |_: &ComponentVm<i32>| true;
    let clear = FilteredCompositeVm::with_cursor_policy(
        source_with(&[1, 2, 3]),
        all,
        FilteredCursorPolicy::Clear,
    );
    assert!(clear.current().is_none());

    let preserve = FilteredCompositeVm::with_cursor_policy(
        source_with(&[1, 2, 3]),
        all,
        FilteredCursorPolicy::PreserveIfVisible,
    );
    assert!(preserve.current().is_none());

    let snap = FilteredCompositeVm::with_cursor_policy(
        source_with(&[1, 2, 3]),
        all,
        FilteredCursorPolicy::SnapToFirst,
    );
    assert_eq!(snap.current().map(|vm| vm.model()), Some(1));

    let default = FilteredCompositeVm::new(source_with(&[1, 2, 3]), all);
    assert_eq!(default.current().map(|vm| vm.model()), Some(1));
}

/// Spec/06 §9 cursor policy at construction: a scored view takes the policy too
#[test]
fn scored_constructor_cursor_policy_sets_the_initial_current_item() {
    let scorer = |vm: &ComponentVm<i32>| Some(vm.model());
    let clear = FilteredCompositeVm::scored_with_cursor_policy(
        source_with(&[1, 2, 3]),
        scorer,
        FilteredCursorPolicy::Clear,
    );
    assert_eq!(clear.visible_count(), 3, "the scorer scores every item");
    assert!(clear.current().is_none());

    let default = FilteredCompositeVm::scored(source_with(&[1, 2, 3]), scorer);
    assert_eq!(default.current().map(|vm| vm.model()), Some(3));
}

/// The visible models and the current model that one notification saw.
type Seen = Arc<Mutex<Vec<(Vec<i32>, Option<i32>)>>>;

/// Counts `changed()` notifications and records the state each one sees.
fn record_changes(
    filtered: &FilteredCompositeVm<ComponentVm<i32>>,
) -> (Seen, Arc<Mutex<bool>>, vmx::ValueSubscription) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let completed = Arc::new(Mutex::new(false));
    let (sink, done, view) = (Arc::clone(&seen), Arc::clone(&completed), filtered.clone());
    let subscription = filtered.changed().subscribe_with_completion(
        move |()| {
            let visible = view.visible().iter().map(|vm| vm.model()).collect();
            sink.lock()
                .unwrap()
                .push((visible, view.current().map(|vm| vm.model())));
        },
        move || *done.lock().unwrap() = true,
    );
    (seen, completed, subscription)
}

/// Spec/06 §9 `Changed`: `set_current` notifies once per effective change
#[test]
fn changed_notifies_once_for_each_current_change() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    let (seen, _, _subscription) = record_changes(&filtered);

    filtered
        .set_current(Some(source.items()[1].clone()))
        .unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(seen.lock().unwrap()[0].1, Some(2));

    filtered
        .set_current(Some(source.items()[1].clone()))
        .unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1, "the same item sends nothing");

    filtered.move_next_visible();
    assert_eq!(seen.lock().unwrap().last().unwrap().1, Some(3));
    filtered.move_next_visible();
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "a clamped move sends nothing"
    );
}

/// Spec/06 §9 `Changed`: each recompute notifies once with the new state
#[test]
fn changed_notifies_once_for_each_recompute() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source, |_| true);
    let (seen, _, _subscription) = record_changes(&filtered);

    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() >= 2);
    assert_eq!(*seen.lock().unwrap(), vec![(vec![2, 3], Some(2))]);

    filtered.refresh();
    filtered.refresh_scores();
    assert_eq!(seen.lock().unwrap().len(), 3);
    assert_eq!(seen.lock().unwrap()[2], (vec![2, 3], Some(2)));
}

/// Spec/06 §9 `Changed`: a source mutation notifies without a projection read
#[test]
fn changed_notifies_once_for_each_source_mutation() {
    let source = source_with(&[1, 2]);
    let filtered =
        FilteredCompositeVm::new(source.clone(), |vm: &ComponentVm<i32>| vm.model() != 2);
    let count = Arc::new(Mutex::new(0));
    let sink = Arc::clone(&count);
    let _counter = filtered
        .changed()
        .subscribe(move |()| *sink.lock().unwrap() += 1);

    let first = source.items()[0].clone();
    source.add(child(3)).unwrap();
    assert_eq!(*count.lock().unwrap(), 1);
    source.remove(&first).unwrap();
    assert_eq!(*count.lock().unwrap(), 2);

    let (seen, _, _recorder) = record_changes(&filtered);
    source.add(child(4)).unwrap();
    assert_eq!(*count.lock().unwrap(), 3);
    assert_eq!(*seen.lock().unwrap(), vec![(vec![3, 4], Some(3))]);
}

/// Spec/06 §9 `Changed`: disposal completes the stream, and later calls send
/// nothing
#[test]
fn dispose_completes_changed_and_silences_later_calls() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    let (seen, completed, _subscription) = record_changes(&filtered);

    filtered.dispose();
    assert!(*completed.lock().unwrap());

    filtered.set_predicate(|vm: &ComponentVm<i32>| vm.model() == 3);
    filtered.refresh();
    filtered.refresh_scores();
    filtered
        .set_current(Some(source.items()[2].clone()))
        .unwrap();
    filtered.move_next_visible();
    source.add(child(4)).unwrap();
    assert!(seen.lock().unwrap().is_empty());
}

/// The source holds the view only weakly: dropping the view releases it.
#[test]
fn source_does_not_keep_a_dropped_view_alive() {
    let source = source_with(&[1]);
    let token = Arc::new(());
    let weak_token = Arc::downgrade(&token);
    let filtered = FilteredCompositeVm::new(source.clone(), move |_| {
        let _ = &token;
        true
    });
    drop(filtered);

    assert!(
        weak_token.upgrade().is_none(),
        "the source subscription kept the view alive"
    );
    source.add(child(2)).unwrap();
}

/// A child with `name`, so a comparer can order it by name.
fn named_child(name: &str, model: i32) -> ComponentVm<i32> {
    ComponentVm::with_model(
        name,
        model,
        vmx::MessageHub::new(),
        vmx::NullDispatcher::new(),
    )
}

/// Orders children by name, so children with equal names tie.
fn by_name(left: &ComponentVm<i32>, right: &ComponentVm<i32>) -> Ordering {
    left.name().cmp(&right.name())
}

/// The visible models, in order.
fn visible_models(filtered: &FilteredCompositeVm<ComponentVm<i32>>) -> Vec<i32> {
    filtered.visible().iter().map(|vm| vm.model()).collect()
}

/// The visible names, in order.
fn visible_names(filtered: &FilteredCompositeVm<ComponentVm<i32>>) -> Vec<String> {
    filtered.visible().iter().map(|vm| vm.name()).collect()
}

/// COMP-059 — a comparer orders the visible items with stable ties
#[test]
fn comp_059_comparer_orders_visible_items_with_stable_ties() {
    // Source [b1, a, b2, c]; the models 1 to 4 mark the source positions.
    let source = CompositeVm::new("source");
    for (name, model) in [("b", 1), ("a", 2), ("b", 3), ("c", 4)] {
        source.add(named_child(name, model)).unwrap();
    }
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    let (seen, _, _subscription) = record_changes(&filtered);

    filtered.set_order(by_name);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(vec![2, 1, 3, 4], Some(1))],
        "setting the comparer sends one change, orders [a, b1, b2, c], and keeps current"
    );

    filtered.clear_order();
    assert_eq!(
        seen.lock().unwrap().last().unwrap(),
        &(vec![1, 2, 3, 4], Some(1)),
        "clearing the comparer restores source order"
    );
    assert_eq!(seen.lock().unwrap().len(), 2);

    let built = FilteredCompositeVm::new(source.clone(), |_| true).with_order(by_name);
    assert_eq!(visible_models(&built), vec![2, 1, 3, 4]);
    assert_eq!(built.current().map(|vm| vm.model()), Some(2));

    filtered.dispose();
    filtered.set_order(|left, right| right.name().cmp(&left.name()));
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "a disposed view sends nothing"
    );
    assert_eq!(visible_models(&filtered), vec![1, 2, 3, 4]);
}

/// COMP-059 — a comparer that panics reaches the caller and changes nothing: the
/// order, the current item and the previous comparer stay (ADR-0477)
#[test]
fn comp_059_a_panicking_comparer_leaves_the_previous_order_in_place() {
    let source = CompositeVm::new("source");
    for (name, model) in [("b", 1), ("a", 2), ("b", 3), ("c", 4)] {
        source.add(named_child(name, model)).unwrap();
    }
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    filtered.set_order(by_name);
    let (seen, _, _subscription) = record_changes(&filtered);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        filtered.set_order(|_, _| panic!("comparer failed"));
    }));

    assert!(outcome.is_err());
    assert_eq!(visible_models(&filtered), vec![2, 1, 3, 4]);
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));
    assert!(seen.lock().unwrap().is_empty());

    // The previous comparer is still in place.
    filtered.refresh();
    source.add(named_child("aa", 5)).unwrap();
    assert_eq!(visible_models(&filtered), vec![2, 5, 1, 3, 4]);
}

/// COMP-060 — a comparer breaks score ties on a scored view
#[test]
fn comp_060_comparer_breaks_score_ties_on_a_scored_view() {
    // Given as (score, name): p(1, d), q(2, c), r(2, a), s(1, b).
    let source = CompositeVm::new("source");
    for (score, name) in [(1, "d"), (2, "c"), (2, "a"), (1, "b")] {
        source.add(named_child(name, score)).unwrap();
    }
    let filtered = FilteredCompositeVm::scored(source, |vm: &ComponentVm<i32>| Some(vm.model()));
    assert_eq!(
        visible_names(&filtered),
        vec!["c", "a", "d", "b"],
        "without a comparer the order is q, r, p, s"
    );

    filtered.set_order(by_name);
    assert_eq!(
        visible_names(&filtered),
        vec!["a", "c", "b", "d"],
        "the comparer breaks the score ties: r, q, s, p"
    );
}

/// COMP-061 — refresh reruns the predicate after an external flag changes
#[test]
fn comp_061_refresh_reruns_predicate_after_an_external_flag_changes() {
    // The predicate reads a threshold that lives outside the source. Changing
    // it changes neither `visible()` nor `current()`, and sends no change,
    // until `refresh` recomputes the projection.
    let threshold = Arc::new(Mutex::new(1));
    let reader = Arc::clone(&threshold);
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::with_cursor_policy(
        source.clone(),
        move |vm: &ComponentVm<i32>| vm.model() >= *reader.lock().unwrap(),
        FilteredCursorPolicy::SnapToFirst,
    );
    let (seen, _, _subscription) = record_changes(&filtered);

    *threshold.lock().unwrap() = 3;
    assert_eq!(
        visible_models(&filtered),
        vec![1, 2, 3],
        "visible() keeps the last projection until refresh"
    );
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));
    assert!(
        seen.lock().unwrap().is_empty(),
        "a flag change alone sends no change"
    );

    filtered.refresh();

    assert_eq!(visible_models(&filtered), vec![3]);
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(3),
        "SnapToFirst moves a current item that the refresh hides to the first visible item"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(vec![3], Some(3))],
        "refresh sends one change that carries the new state"
    );
}

/// COMP-061 — refresh on a disposed view changes nothing and sends nothing
#[test]
fn comp_061_refresh_on_a_disposed_view_changes_nothing_and_sends_nothing() {
    let threshold = Arc::new(Mutex::new(1));
    let reader = Arc::clone(&threshold);
    let filtered = FilteredCompositeVm::with_cursor_policy(
        source_with(&[1, 2, 3]),
        move |vm: &ComponentVm<i32>| vm.model() >= *reader.lock().unwrap(),
        FilteredCursorPolicy::SnapToFirst,
    );
    let (seen, _, _subscription) = record_changes(&filtered);
    filtered.dispose();
    let visible = visible_models(&filtered);
    let sent = seen.lock().unwrap().len();

    *threshold.lock().unwrap() = 3;
    filtered.refresh();

    assert_eq!(visible_models(&filtered), visible);
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(1),
        "refresh does not move a current item that the predicate would hide"
    );
    assert_eq!(seen.lock().unwrap().len(), sent);
}

/// COMP-062 — A visible move with no current item starts at the first item
#[test]
#[allow(deprecated)]
fn comp_062_a_visible_move_without_a_current_item_starts_at_the_first() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::with_cursor_policy(
        source.clone(),
        |_| true,
        FilteredCursorPolicy::Clear,
    );
    assert!(filtered.current().is_none());
    filtered.move_next_visible();
    assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));

    let fresh = FilteredCompositeVm::with_cursor_policy(
        source.clone(),
        |_| true,
        FilteredCursorPolicy::Clear,
    );
    fresh.move_previous_visible();
    assert_eq!(fresh.current().map(|vm| vm.model()), Some(1));

    // A current item that a predicate hides without a reconciliation also
    // moves to the first visible item, with and without wrap.
    for wrap in [false, true] {
        let threshold = Arc::new(Mutex::new(1));
        let reader = Arc::clone(&threshold);
        let hidden = FilteredCompositeVm::with_cursor_policy(
            source.clone(),
            move |vm: &ComponentVm<i32>| vm.model() >= *reader.lock().unwrap(),
            FilteredCursorPolicy::PreserveIfVisible,
        );
        hidden.set_current(Some(source.items()[1].clone())).unwrap();
        *threshold.lock().unwrap() = 3;
        hidden.set_wrap(wrap);
        hidden.move_next_visible();
        assert_eq!(
            hidden.current().map(|vm| vm.model()),
            Some(3),
            "a hidden current item moves to the first visible item (wrap: {wrap})"
        );
    }

    let empty = FilteredCompositeVm::new(source_with(&[1, 2]), |_: &ComponentVm<i32>| false);
    empty.move_first_visible();
    assert!(empty.current().is_none());
    empty.move_last_visible();
    assert!(empty.current().is_none());
    empty.move_next_visible();
    assert!(empty.current().is_none());
    empty.move_previous_visible();
    assert!(empty.current().is_none());
}

/// COMP-063 — First and last visible moves
#[test]
fn comp_063_first_and_last_visible_moves_select_the_ends() {
    let source = source_with(&[1, 2, 3, 4, 5]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);

    for from in [1, 3, 5] {
        filtered
            .set_current(Some(source.items()[from - 1].clone()))
            .unwrap();
        filtered.move_first_visible();
        assert_eq!(filtered.current().map(|vm| vm.model()), Some(1));

        filtered
            .set_current(Some(source.items()[from - 1].clone()))
            .unwrap();
        filtered.move_last_visible();
        assert_eq!(filtered.current().map(|vm| vm.model()), Some(5));
    }

    let even = FilteredCompositeVm::new(source, |vm: &ComponentVm<i32>| vm.model() % 2 == 0);
    even.move_last_visible();
    assert_eq!(even.current().map(|vm| vm.model()), Some(4));
    even.move_first_visible();
    assert_eq!(even.current().map(|vm| vm.model()), Some(2));

    let ordered = FilteredCompositeVm::new(source_with(&[3, 1, 2]), |_| true);
    ordered.set_order(|left, right| left.model().cmp(&right.model()));
    ordered.move_first_visible();
    assert_eq!(ordered.current().map(|vm| vm.model()), Some(1));
    ordered.move_last_visible();
    assert_eq!(ordered.current().map(|vm| vm.model()), Some(3));
}

/// COMP-064 — Wrap at the ends
#[test]
fn comp_064_wrap_selects_the_opposite_end_past_the_ends() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source.clone(), |_| true);
    assert!(!filtered.wrap(), "wrap defaults to off");

    filtered.move_last_visible();
    filtered.move_next_visible();
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(3),
        "without wrap, next on the last item keeps it"
    );
    filtered.move_first_visible();
    filtered.move_previous_visible();
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(1),
        "without wrap, previous on the first item keeps it"
    );

    filtered.set_wrap(true);
    assert!(filtered.wrap());
    filtered.move_previous_visible();
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(3),
        "with wrap, previous on the first item selects the last"
    );
    filtered.move_next_visible();
    assert_eq!(
        filtered.current().map(|vm| vm.model()),
        Some(1),
        "with wrap, next on the last item selects the first"
    );

    let single = FilteredCompositeVm::new(source_with(&[7]), |_| true);
    single.set_wrap(true);
    single.move_next_visible();
    assert_eq!(single.current().map(|vm| vm.model()), Some(7));
    single.move_previous_visible();
    assert_eq!(
        single.current().map(|vm| vm.model()),
        Some(7),
        "with one visible item that is current, wrap changes nothing"
    );
}

/// COMP-065 — A move fires Changed once per effective change
#[test]
fn comp_065_a_move_fires_changed_once_per_effective_change() {
    let source = source_with(&[1, 2, 3]);
    let filtered = FilteredCompositeVm::new(source, |_| true);
    let (seen, _, _subscription) = record_changes(&filtered);

    filtered.move_next_visible();
    assert_eq!(seen.lock().unwrap().len(), 1, "next from the first item");

    filtered.move_last_visible();
    filtered.move_next_visible();
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "last sends one change, and next on the last item without wrap sends none"
    );

    filtered.move_first_visible();
    filtered.move_first_visible();
    assert_eq!(
        seen.lock().unwrap().len(),
        3,
        "first when the first is current sends none"
    );

    filtered.set_wrap(true);
    assert_eq!(seen.lock().unwrap().len(), 3, "setting wrap sends none");

    filtered.move_previous_visible();
    assert_eq!(
        seen.lock().unwrap().len(),
        4,
        "previous with wrap from the first item sends one change"
    );

    filtered.dispose();
    filtered.move_first_visible();
    filtered.move_last_visible();
    filtered.set_wrap(false);
    assert_eq!(
        seen.lock().unwrap().len(),
        4,
        "a disposed view sends no change from its moves"
    );
    assert!(!filtered.wrap(), "a disposed view still stores wrap");
}

/// `with_order` on a disposed view changes nothing.
#[test]
fn with_order_on_a_disposed_view_changes_nothing() {
    let source = source_with(&[1, 2, 3]);
    let view = FilteredCompositeVm::new(source, |_| true);
    let third = view.visible()[2].clone();
    view.set_current(Some(third)).unwrap();
    view.dispose();

    let _ = view
        .clone()
        .with_order(|left, right| right.model().cmp(&left.model()));

    assert_eq!(view.current().map(|vm| vm.model()), Some(3));
    assert_eq!(visible_models(&view), [1, 2, 3]);
}

/// `with_order` on a live view is a projection recompute: it sends
/// `visible_changed` and `changed`, and a `from_filtered` pager follows it.
#[test]
#[allow(deprecated)]
fn with_order_on_a_live_view_notifies_the_reorder() {
    let source = source_with(&[1, 2, 3]);
    let view = FilteredCompositeVm::with_cursor_policy(
        source,
        |_: &ComponentVm<i32>| true,
        FilteredCursorPolicy::PreserveIfVisible,
    );
    let pager = vmx::PagedComposition::from_filtered(&view, 10);
    let (seen, _, _changes) = record_changes(&view);
    let resets = Arc::new(Mutex::new(0usize));
    let _resets = view.visible_changed().subscribe({
        let resets = Arc::clone(&resets);
        move |()| *resets.lock().unwrap() += 1
    });

    let _ = view
        .clone()
        .with_order(|left, right| right.model().cmp(&left.model()));

    assert_eq!(visible_models(&view), [3, 2, 1]);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(*resets.lock().unwrap(), 1);
    let page: Vec<i32> = pager.current_page().iter().map(|vm| vm.model()).collect();
    assert_eq!(page, [3, 2, 1]);
}
