//! Public-API tests for the `CompositeVm` surface that `ModeledCompositeVm`
//! forwards, its `VmCollection` and `SelectableVmCollection` impls, and
//! `as_composite()` (spec/06 §6, #1603).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use vmx::{
    ComponentVm, CompositeVm, ConstructionStatus, FilteredCompositeVm, FilteredCursorPolicy,
    ForwardingCompositeVm, MessageHub, ModeledCompositeVm, NullDispatcher, PagedComposition,
    SelectableVmCollection, VmCollection,
};

type Child = ComponentVm<u8>;
type Modeled = ModeledCompositeVm<u8, Child, NullDispatcher>;

fn child(model: u8) -> Child {
    ComponentVm::with_model(
        format!("c{model}"),
        model,
        MessageHub::new(),
        NullDispatcher::new(),
    )
}

/// A modeled composite whose children are one `child` per model, in order.
fn modeled(models: Vec<u8>) -> Modeled {
    ModeledCompositeVm::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(move || models.clone())
        .child_model_to_child_view_model(child)
        .build()
        .unwrap()
}

/// A plain composite with the same children as `modeled`, for comparison.
fn composite(models: Vec<u8>) -> CompositeVm<Child, NullDispatcher> {
    CompositeVm::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(move || models.iter().copied().map(child).collect())
        .build()
        .unwrap()
}

fn model_ids<C: VmCollection<Child>>(collection: &C) -> Vec<u8> {
    collection.items().iter().map(|c| c.model()).collect()
}

#[test]
fn membership_matches_composite() {
    let reference = composite(vec![1, 2, 3]);
    let model = modeled(vec![1, 2, 3]);
    reference.construct().unwrap();
    model.construct().unwrap();

    assert_eq!(
        reference.add(child(9)).is_err(),
        model.add(child(9)).is_err()
    );
    assert_eq!(model_ids(&reference), model_ids(&model));

    assert_eq!(
        reference.insert(0, child(0)).is_err(),
        model.insert(0, child(0)).is_err()
    );
    assert_eq!(model_ids(&reference), model_ids(&model));

    let removed_reference = reference.remove_at(1).unwrap().model();
    let removed_model = model.remove_at(1).unwrap().model();
    assert_eq!(removed_reference, removed_model);
    assert_eq!(model_ids(&reference), model_ids(&model));

    let replaced_reference = reference.replace(0, child(7)).unwrap().model();
    let replaced_model = model.replace(0, child(7)).unwrap().model();
    assert_eq!(replaced_reference, replaced_model);
    assert_eq!(model_ids(&reference), model_ids(&model));

    assert_eq!(
        reference.move_item(0, 1).is_err(),
        model.move_item(0, 1).is_err()
    );
    assert_eq!(model_ids(&reference), model_ids(&model));

    let first_reference = reference.items()[0].clone();
    let first_model = model.items()[0].clone();
    assert_eq!(
        reference.remove(&first_reference).is_err(),
        model.remove(&first_model).is_err()
    );
    assert_eq!(model_ids(&reference), model_ids(&model));

    let mut batched = 0;
    reference.batch_update(|| batched += 1);
    model.batch_update(|| batched += 1);
    assert_eq!(batched, 2);

    assert_eq!(reference.clear().is_err(), model.clear().is_err());
    assert_eq!(reference.len(), model.len());
    assert_eq!(model.len(), 0);
}

#[test]
fn selection_matches_composite() {
    let reference = composite(vec![1, 2, 3]);
    let model = modeled(vec![1, 2, 3]);
    reference.construct().unwrap();
    model.construct().unwrap();

    let reference_changes = Arc::new(AtomicUsize::new(0));
    let model_changes = Arc::new(AtomicUsize::new(0));
    let counted = reference_changes.clone();
    reference.on_current_changed(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let counted = model_changes.clone();
    model.on_current_changed(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });

    reference.set_async_selection(false);
    model.set_async_selection(false);
    reference.set_current_selector(|items| items.last().cloned());
    model.set_current_selector(|items| items.last().cloned());

    let reference_items = reference.items();
    let model_items = model.items();
    reference.select_component(&reference_items[1]).unwrap();
    model.select_component(&model_items[1]).unwrap();
    assert_eq!(
        reference.current().map(|c| c.model()),
        model.current().map(|c| c.model())
    );
    assert_eq!(
        reference.can_select_component(&reference_items[2]),
        model.can_select_component(&model_items[2])
    );
    assert_eq!(reference.can_deselect(), model.can_deselect());
    assert_eq!(reference.can_select(), model.can_select());
    assert_eq!(reference.is_current(), model.is_current());

    reference.deselect_component(&reference_items[1]).unwrap();
    model.deselect_component(&model_items[1]).unwrap();
    assert_eq!(reference.current().is_none(), model.current().is_none());

    reference
        .set_current(Some(reference_items[0].clone()))
        .unwrap();
    model.set_current(Some(model_items[0].clone())).unwrap();
    reference.deselect();
    model.deselect();
    reference.select();
    model.select();
    assert_eq!(
        reference.current().map(|c| c.model()),
        model.current().map(|c| c.model())
    );

    assert_eq!(
        reference_changes.load(Ordering::SeqCst),
        model_changes.load(Ordering::SeqCst)
    );
    assert!(model_changes.load(Ordering::SeqCst) > 0);
}

#[test]
fn commands_and_expansion_forward() {
    let reference = composite(vec![1, 2]);
    let model = modeled(vec![1, 2]);
    reference.construct().unwrap();
    model.construct().unwrap();

    assert_eq!(
        reference.select_command().can_execute(),
        model.select_command().can_execute()
    );
    assert_eq!(
        reference.deselect_command().can_execute(),
        model.deselect_command().can_execute()
    );
    assert_eq!(
        reference.select_next_command().can_execute(),
        model.select_next_command().can_execute()
    );
    assert_eq!(
        reference.select_previous_command().can_execute(),
        model.select_previous_command().can_execute()
    );
    assert_eq!(
        reference.reconstruct_command().can_execute(),
        model.reconstruct_command().can_execute()
    );

    assert_eq!(reference.is_expanded(), model.is_expanded());
    reference.expand();
    model.expand();
    assert_eq!(reference.is_expanded(), model.is_expanded());
    reference.collapse();
    model.collapse();
    assert_eq!(reference.is_expanded(), model.is_expanded());
    reference.toggle_expansion();
    model.toggle_expansion();
    assert_eq!(reference.is_expanded(), model.is_expanded());
}

#[test]
fn lifecycle_is_inherent() {
    let model = modeled(vec![1, 2]);
    model.construct().unwrap();

    model.destruct().unwrap();
    model.dispose().unwrap();

    assert_eq!(model.status(), ConstructionStatus::Disposed);
}

#[test]
#[allow(deprecated)]
fn sources_accept_a_modeled_composite() {
    let model = modeled(vec![1, 2, 3]);

    let filtered = FilteredCompositeVm::new(model.as_composite().clone(), |_| true);
    let filtered_policy = FilteredCompositeVm::with_cursor_policy(
        model.as_composite().clone(),
        |_| true,
        FilteredCursorPolicy::Clear,
    );
    let scored = FilteredCompositeVm::scored(model.as_composite().clone(), |_| Some(1));
    let scored_policy = FilteredCompositeVm::scored_with_cursor_policy(
        model.as_composite().clone(),
        |_| Some(1),
        FilteredCursorPolicy::PreserveIfVisible,
    );
    let pager = PagedComposition::from_composite(model.as_composite(), 2);
    let pager_with_hub =
        PagedComposition::from_composite_with_hub(model.as_composite(), 2, MessageHub::new());
    let decorator = ForwardingCompositeVm::new(model.as_composite().clone());

    decorator.construct().unwrap();
    assert_eq!(
        decorator
            .items()
            .iter()
            .map(|c| c.model())
            .collect::<Vec<u8>>(),
        vec![1, 2, 3]
    );

    model.construct().unwrap();
    assert_eq!(filtered.visible().len(), 3);
    assert_eq!(filtered_policy.visible().len(), 3);
    assert_eq!(scored.visible().len(), 3);
    assert_eq!(scored_policy.visible().len(), 3);
    assert_eq!(pager.page_count(), 2);
    assert_eq!(pager_with_hub.page_count(), 2);
}

#[test]
fn added_child_stays_ahead_of_model_children() {
    let model = modeled(vec![1, 2]);
    model.add(child(9)).unwrap();

    model.construct().unwrap();

    assert_eq!(model_ids(&model), vec![9, 1, 2]);
}

#[test]
fn trait_objects_work() {
    fn count<C: SelectableVmCollection<Child>>(collection: &C) -> usize {
        collection.len()
    }
    let model = modeled(vec![1, 2, 3]);
    model.construct().unwrap();

    assert_eq!(count(&model), 3);
}
