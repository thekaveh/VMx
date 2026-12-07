//! A consuming `with_*` method changes only the handle it returns (#2562).

use std::sync::{Arc, Mutex};
use std::time::Duration;
use vmx::{
    AsyncRelayCommand, Command, ComponentVm, ForwardingComponentVm, MessageHub, NullDispatcher,
    ReadonlyComponentVm, RelayCommand, RelayCommandOf, SearchableState, VirtualTimeScheduler,
};

fn component() -> ComponentVm<i32> {
    ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new())
}

fn contains(item: &&'static str, term: &str) -> bool {
    item.contains(term)
}

#[test]
fn relay_command_with_can_execute_changes_only_the_returned_handle() {
    let earlier = RelayCommand::new(|| {});
    let later = earlier.clone().with_can_execute(|| false);
    assert!(earlier.can_execute());
    assert!(!later.can_execute());
}

#[test]
fn relay_command_of_with_can_execute_changes_only_the_returned_handle() {
    let earlier = RelayCommandOf::<i32>::new(|_| {});
    let later = earlier.clone().with_can_execute(|value| *value > 0);
    assert!(earlier.can_execute(&0));
    assert!(!later.can_execute(&0));
}

#[test]
fn async_relay_command_with_can_execute_changes_only_the_returned_handle() {
    let earlier = AsyncRelayCommand::new(|_| Ok(()));
    let later = earlier.clone().with_can_execute(|| false);
    assert!(earlier.can_execute());
    assert!(!later.can_execute());
}

#[test]
fn component_with_model_hint_changes_only_the_returned_handle() {
    let earlier = component();
    let later = earlier.clone().with_model_hint(|model| format!("#{model}"));
    assert_eq!(earlier.modeled_hint(), "");
    assert_eq!(later.modeled_hint(), "#1");
}

#[test]
fn readonly_component_with_model_hint_changes_only_the_returned_handle() {
    let earlier = ReadonlyComponentVm::new("note", 1, MessageHub::new(), NullDispatcher::new());
    let later = earlier.clone().with_model_hint(|model| format!("#{model}"));
    assert_eq!(earlier.modeled_hint(), "");
    assert_eq!(later.modeled_hint(), "#1");
}

#[test]
fn forwarding_with_model_hint_changes_only_the_returned_handle() {
    let earlier = ForwardingComponentVm::new(component());
    let later = earlier.clone().with_model_hint(|model| format!("#{model}"));
    assert_eq!(earlier.modeled_hint(), "");
    assert_eq!(later.modeled_hint(), "#1");
}

#[test]
fn forwarding_with_hint_override_changes_only_the_returned_handle() {
    let earlier = ForwardingComponentVm::new(component());
    let later = earlier
        .clone()
        .with_hint_override(|| "override".to_string());
    assert_eq!(earlier.hint(), "");
    assert_eq!(later.hint(), "override");
}

#[test]
fn searchable_with_debounce_changes_only_the_returned_handle() {
    let scheduler = VirtualTimeScheduler::new();
    let earlier = SearchableState::new(vec!["alpha", "beta"], contains)
        .with_debounce(Duration::from_secs(1))
        .with_scheduler(scheduler.clone());
    let later = earlier.clone().with_debounce(Duration::ZERO);
    let hits = Arc::new(Mutex::new(0));
    let seen = hits.clone();
    let _subscription = earlier
        .filtered_changed()
        .subscribe(move |_| *seen.lock().unwrap() += 1);

    later.set_search_term("al");
    assert_eq!(*hits.lock().unwrap(), 1, "the later handle sends at once");
    earlier.set_search_term("be");
    assert_eq!(*hits.lock().unwrap(), 1, "the earlier handle keeps 1 s");
    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(*hits.lock().unwrap(), 2);
}

#[test]
fn searchable_with_scheduler_changes_only_the_returned_handle() {
    let first = VirtualTimeScheduler::new();
    let second = VirtualTimeScheduler::new();
    let earlier = SearchableState::new(vec!["alpha", "beta"], contains)
        .with_debounce(Duration::from_secs(1))
        .with_scheduler(first.clone());
    let later = earlier.clone().with_scheduler(second.clone());
    let hits = Arc::new(Mutex::new(0));
    let seen = hits.clone();
    let _subscription = later
        .filtered_changed()
        .subscribe(move |_| *seen.lock().unwrap() += 1);

    later.set_search_term("al");
    first.advance_by(Duration::from_secs(1));
    assert_eq!(
        *hits.lock().unwrap(),
        0,
        "the earlier scheduler is not used"
    );
    second.advance_by(Duration::from_secs(1));
    assert_eq!(*hits.lock().unwrap(), 1);
}
