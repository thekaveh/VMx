//! A built-in reconstruct command reports its failure on its error stream
//! (spec/05 §5, ADR-0263).
//!
//! `execute` returns normally, and `RelayCommand::error_stream()` carries the
//! failure once per failed execution. A successful reconstruct reports nothing.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vmx::{
    Command, ComponentVm, CompositeVm, ConstructionStatus, MessageHub, NullDispatcher,
    RelayCommand, ValueSubscription, VmxError,
};

type Leaf = ComponentVm<i32>;

/// The error that the failing `onConstruct` hook returns.
fn hook_error() -> VmxError {
    VmxError::Other("construct hook failed".into())
}

/// A constructed component whose `onConstruct` hook fails on its second call
/// only. A reconstruct that follows its first construct fails in the construct
/// phase.
fn leaf_failing_on_second_construct(name: &str) -> Leaf {
    let leaf = Leaf::with_model(name, 1, MessageHub::new(), NullDispatcher::new());
    let calls = AtomicUsize::new(0);
    leaf.on_construct(move || {
        if calls.fetch_add(1, Ordering::SeqCst) == 1 {
            Err(hook_error())
        } else {
            Ok(())
        }
    });
    leaf
}

/// Records what `command`'s error stream reports. The caller keeps the
/// returned subscription alive for the test.
fn record_errors(command: &RelayCommand) -> (Arc<Mutex<Vec<VmxError>>>, ValueSubscription) {
    let errors = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&errors);
    let subscription = command
        .error_stream()
        .subscribe(move |error| observed.lock().unwrap().push(error));
    (errors, subscription)
}

/// CVM-012 — a component whose construct hook fails during a built-in reconstruct
/// reports the failure once on the command's error stream and ends `Destructed`.
#[test]
fn failed_component_reconstruct_reports_once_and_ends_destructed() {
    let leaf = leaf_failing_on_second_construct("leaf");
    leaf.construct().unwrap();
    let command = leaf.reconstruct_command();
    let (errors, _subscription) = record_errors(&command);

    command.execute();

    assert_eq!(*errors.lock().unwrap(), vec![hook_error()]);
    assert_eq!(leaf.status(), ConstructionStatus::Destructed);
}

/// CVM-012 — a composite whose child's construct hook fails during a built-in
/// reconstruct reports the failure once on the composite's command and ends
/// `Destructed`.
#[test]
fn failed_container_reconstruct_reports_once_and_ends_destructed() {
    let composite =
        CompositeVm::<Leaf>::with_services("composite", MessageHub::new(), NullDispatcher::new());
    composite
        .add(leaf_failing_on_second_construct("child"))
        .unwrap();
    composite.construct().unwrap();
    let command = composite.reconstruct_command();
    let (errors, _subscription) = record_errors(&command);

    command.execute();

    assert_eq!(*errors.lock().unwrap(), vec![hook_error()]);
    assert_eq!(composite.status(), ConstructionStatus::Destructed);
}

/// CVM-012 — a successful built-in reconstruct reports nothing on the command's
/// error stream.
#[test]
fn successful_reconstruct_reports_nothing_on_the_error_stream() {
    let leaf = Leaf::with_model("leaf", 1, MessageHub::new(), NullDispatcher::new());
    leaf.construct().unwrap();
    let command = leaf.reconstruct_command();
    let (errors, _subscription) = record_errors(&command);

    command.execute();

    assert!(errors.lock().unwrap().is_empty());
    assert_eq!(leaf.status(), ConstructionStatus::Constructed);
}
