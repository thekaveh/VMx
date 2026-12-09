use super::form_error_streams::{record_approve_errors, record_error_maps};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::Duration;

use vmx::{
    AsyncValue, DialogService, FormVm, Message, MessageHub, ModalVm, NullDialogService, VmxError,
};

/// FORM-001 — Snapshot captured at construct
#[test]
fn snapshot_is_captured_at_construction() {
    let form = FormVm::new("form", "initial".to_string());

    assert_eq!(form.snapshot(), "initial");
    assert_eq!(form.model(), "initial");
    assert!(!form.is_dirty());
}

/// FORM-002 — Model mutation reflected in IsDirty
#[test]
fn model_mutation_marks_form_dirty() {
    let form = FormVm::new("form", "initial".to_string());

    form.set_model("changed".to_string());

    assert!(form.is_dirty());
    assert_eq!(form.snapshot(), "initial");
}

/// FORM-003 — IsDirty derivation via structural inequality
#[test]
fn dirty_uses_structural_equality() {
    let form = FormVm::new("form", vec![1, 2]);

    form.set_model(vec![1, 2]);
    assert!(!form.is_dirty());
    form.set_model(vec![2, 1]);
    assert!(form.is_dirty());
}

/// FORM-004 — DenyCommand reverts Model to Snapshot
#[test]
fn deny_command_reverts_to_snapshot_without_persisting() {
    let persisted = Arc::new(Mutex::new(0));
    let persisted_inner = persisted.clone();
    let form = FormVm::with_options(
        "form",
        1,
        move |_| {
            *persisted_inner.lock().unwrap() += 1;
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    form.set_model(2);

    form.deny_command().execute();

    assert_eq!(form.model(), 1);
    assert!(!form.is_dirty());
    assert_eq!(*persisted.lock().unwrap(), 0);
}

/// FORM-005 — ApproveCommand invokes persister; snapshot advances on success
#[test]
fn approve_persists_and_advances_snapshot() {
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let persisted_inner = persisted.clone();
    let form = FormVm::with_options(
        "form",
        1,
        move |model| {
            persisted_inner.lock().unwrap().push(*model);
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    form.set_model(2);

    form.approve().unwrap();

    assert_eq!(*persisted.lock().unwrap(), vec![2]);
    assert_eq!(form.snapshot(), 2);
    assert!(!form.is_dirty());
}

/// FORM-006 — OnApproved fires only after successful persist
#[test]
fn on_approved_fires_after_success_only() {
    let approved = Arc::new(Mutex::new(Vec::new()));
    let approved_inner = approved.clone();
    let form = FormVm::with_options("form", 1, |_| Ok(()), false, MessageHub::new());
    let _approved =
        form.subscribe_approved(move |model| approved_inner.lock().unwrap().push(model));
    form.set_model(2);

    form.approve().unwrap();

    assert_eq!(*approved.lock().unwrap(), vec![2]);

    // A throwing persister must not fire OnApproved.
    let failed_approved = Arc::new(Mutex::new(Vec::new()));
    let failed_inner = failed_approved.clone();
    let failing = FormVm::with_options(
        "form",
        1,
        |_| Err(VmxError::Other("boom".to_string())),
        false,
        MessageHub::new(),
    );
    let _failed = failing.subscribe_approved(move |model| failed_inner.lock().unwrap().push(model));
    failing.set_model(2);

    assert!(failing.approve().is_err());
    assert!(failed_approved.lock().unwrap().is_empty());
}

/// FORM-007 — Persist failure leaves state unchanged
#[test]
fn persist_failure_leaves_state_unchanged() {
    let form = FormVm::with_options(
        "form",
        1,
        |_| Err(VmxError::Other("boom".to_string())),
        false,
        MessageHub::new(),
    );
    form.set_model(2);

    assert!(form.approve().is_err());
    assert_eq!(form.snapshot(), 1);
    assert_eq!(form.model(), 2);
    assert!(form.is_dirty());
}

/// Sender of the first `model` PropertyChanged message in `messages`.
fn model_change_sender(messages: &[Message]) -> usize {
    messages
        .iter()
        .find_map(|message| match message {
            Message::PropertyChanged(change) if change.property_name == "model" => {
                Some(change.sender_id)
            }
            _ => None,
        })
        .expect("a model PropertyChanged message")
}

/// FORM-008 — Hub messages on revert
///
/// The deny sends `FormReverted` and the model change under the form's own
/// component name, so one sender name covers both messages.
#[test]
fn revert_publishes_form_reverted_and_model_changed() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let form = FormVm::with_options("form", 1, |_| Ok(()), false, hub.clone());
    let other = FormVm::with_options("other", 1, |_| Ok(()), false, hub.clone());
    form.set_model(2);
    let before_other = recorder.messages().len();
    other.set_model(2);
    let other_sender = model_change_sender(&recorder.messages()[before_other..]);
    let start = recorder.messages().len();

    form.revert();

    let history = recorder.messages();
    let messages = &history[start..];
    assert_eq!(messages.len(), 2);
    let (reverted_sender, reverted_name) = match &messages[0] {
        Message::FormReverted(reverted) => (reverted.sender_id, reverted.sender_name.clone()),
        unexpected => panic!("expected FormReverted, got {unexpected:?}"),
    };
    let (changed_sender, changed_name) = match &messages[1] {
        Message::PropertyChanged(change) if change.property_name == "model" => {
            (change.sender_id, change.sender_name.clone())
        }
        unexpected => panic!("expected a model PropertyChanged, got {unexpected:?}"),
    };
    assert_eq!(reverted_sender, changed_sender);
    assert_eq!(reverted_name, "form");
    assert_eq!(changed_name, reverted_name);
    assert_ne!(reverted_sender, other_sender);
}

/// FORM-008 — a builder form's deny names both messages `FormVm`, its
/// component name.
#[test]
fn builder_form_revert_names_both_messages_form_vm() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let form = FormVm::builder()
        .initial(1)
        .persister(|_: &i32| Ok(()))
        .hub(hub.clone())
        .build()
        .unwrap();
    form.set_model(2);
    let start = recorder.messages().len();

    form.revert();

    let messages = &recorder.messages()[start..];
    assert_eq!(messages.len(), 2);
    match &messages[0] {
        Message::FormReverted(reverted) => assert_eq!(reverted.sender_name, "FormVm"),
        unexpected => panic!("expected FormReverted, got {unexpected:?}"),
    }
    match &messages[1] {
        Message::PropertyChanged(change) if change.property_name == "model" => {
            assert_eq!(change.sender_name, "FormVm");
        }
        unexpected => panic!("expected a model PropertyChanged, got {unexpected:?}"),
    }
}

/// FORM-009 — Strict mode: ApproveCommand.CanExecute gates on IsDirty
#[test]
fn strict_mode_gates_approval_on_dirty_state() {
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let persisted_inner = persisted.clone();
    let strict = FormVm::with_options(
        "form",
        1,
        move |model| {
            persisted_inner.lock().unwrap().push(*model);
            Ok(())
        },
        true,
        MessageHub::new(),
    );
    assert!(!strict.approve_command().can_execute());
    strict.approve().unwrap();
    assert_eq!(*persisted.lock().unwrap(), vec![1]);

    strict.set_model(2);
    assert!(strict.approve_command().can_execute());

    let non_strict = FormVm::with_options("form", 1, |_| Ok(()), false, MessageHub::new());
    assert!(non_strict.approve_command().can_execute());
}

#[test]
fn direct_approval_of_an_invalid_form_is_a_noop() {
    let persisted = Arc::new(AtomicUsize::new(0));
    let persisted_inner = persisted.clone();
    let form = FormVm::builder()
        .initial(String::new())
        .persister(move |_| {
            persisted_inner.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .validator("value", |model| {
            model.is_empty().then(|| "required".to_string())
        })
        .build()
        .unwrap();

    assert!(!form.is_valid());
    assert_eq!(form.approve(), Ok(()));
    assert_eq!(persisted.load(Ordering::SeqCst), 0);
}

/// FORM-010 — Integration with IDialogService.Confirm
#[test]
fn confirm_decorator_can_guard_deny_command() {
    let form = FormVm::new("form", 1);
    form.set_model(2);

    // Fire-and-forget `execute()`. The gate stays pending until the test
    // settles it, so the continuation runs on this thread inside `resolve`
    // (ADR-0195) and the assertions observe the decision.
    let gate = AsyncValue::<bool>::pending();
    let pending = gate.clone();
    let guarded = form.deny_command().confirm(move || pending.clone());
    guarded.execute();
    gate.resolve(NullDialogService.confirm("Discard?", None).wait());
    assert_eq!(form.model(), 2, "a refused confirmation reverted the model");
    assert!(form.is_dirty());

    // Awaitable entry point: the `false` gate never runs the deny command.
    let refused = form
        .deny_command()
        .confirm(|| NullDialogService.confirm("Discard?", None));
    refused.execute_async().join().unwrap();
    assert_eq!(form.model(), 2, "a refused confirmation reverted the model");
    assert!(form.is_dirty());

    // A `true` gate runs the deny command and reverts the model to the snapshot.
    let confirmed = form.deny_command().confirm(|| AsyncValue::ready(true));
    confirmed.execute_async().join().unwrap();
    assert_eq!(form.model(), 1);
    assert!(!form.is_dirty());
}

/// FORM-011 — FormVMBuilder<TM>.Build validates required Initial + Persister
#[test]
fn builder_validates_required_fields() {
    let missing_persister = FormVm::<i32>::builder().initial(1).build();
    assert!(matches!(
        &missing_persister,
        Err(VmxError::BuilderValidation(message)) if message.contains("persister")
    ));
    let missing_initial = FormVm::<i32>::builder().persister(|_| Ok(())).build();
    assert!(matches!(
        &missing_initial,
        Err(VmxError::BuilderValidation(message)) if message.contains("initial")
    ));
}

/// FORM-012 — FormVMBuilder<TM> repeated identical Build calls
#[test]
fn builder_repeated_builds_create_distinct_equivalent_forms() {
    let builder = FormVm::builder()
        .initial(1)
        .persister(|_| Ok(()))
        .strict(true)
        .snapshotter(|model| *model);

    let a = builder.clone().build().unwrap();
    let b = builder.build().unwrap();

    assert_eq!(a.model(), b.model());
    assert_eq!(a.snapshot(), b.snapshot());
    assert!(!a.is_dirty());
    assert!(!b.is_dirty());
}

/// FORM-013 — FormVMBuilder<TM> field defaults applied when not set
#[test]
fn builder_defaults_are_applied() {
    let form = FormVm::builder()
        .initial(1)
        .persister(|_| Ok(()))
        .build()
        .unwrap();

    assert_eq!(form.snapshot(), 1);
    assert!(form.approve_command().can_execute());

    // The default hub is the null hub (`NullMessageHub::hub()`): an
    // already-disposed, inert hub. Subscribing completes immediately and no
    // message, the form's own or a direct send, ever reaches a handler.
    let hub = form.hub();
    let completed = Arc::new(AtomicBool::new(false));
    let received = Arc::new(AtomicUsize::new(0));
    let (completed_flag, received_count) = (completed.clone(), received.clone());
    let _subscription = hub.subscribe_with_completion(
        move |_| {
            received_count.fetch_add(1, Ordering::SeqCst);
        },
        move || completed_flag.store(true, Ordering::SeqCst),
    );
    assert!(
        completed.load(Ordering::SeqCst),
        "the default hub is already disposed"
    );
    form.set_model(2);
    hub.send(Message::Custom {
        sender_id: 0,
        sender_name: "probe".to_string(),
        name: "probe".to_string(),
    });
    assert_eq!(received.load(Ordering::SeqCst), 0);
}

/// FORM-014 — Disposed form is inert
#[test]
fn disposed_form_is_inert() {
    let persisted = Arc::new(Mutex::new(0));
    let persisted_inner = persisted.clone();
    let form = FormVm::with_options(
        "form",
        1,
        move |_| {
            *persisted_inner.lock().unwrap() += 1;
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    let errors_completed = Arc::new(AtomicUsize::new(0));
    let completed = Arc::clone(&errors_completed);
    let _errors_subscription = form.error_map_changes().subscribe_with_completion(
        |_| {},
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );
    form.set_model(2);
    form.dispose();
    assert_eq!(errors_completed.load(Ordering::SeqCst), 1);

    form.approve_command().execute();
    form.deny_command().execute();

    assert_eq!(*persisted.lock().unwrap(), 0);
    assert_eq!(form.model(), 2);
}

#[test]
fn form_commands_are_stable_handles() {
    let form = FormVm::new("form", 1);
    let first = form.approve_command();
    let second = form.approve_command();
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&notifications);
    let _subscription = second.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    first.raise_can_execute_changed();

    assert_eq!(notifications.load(Ordering::SeqCst), 1);
}

#[test]
fn form_dispose_closes_commands_and_owned_channels() {
    let form = FormVm::new("form", 1);
    let approve = form.approve_command();
    let deny = form.deny_command();
    let approve_changed = approve.can_execute_changed();
    let deny_changed = deny.can_execute_changed();
    let errors_changed = form.error_map_changes();
    let notifications = Arc::new(AtomicUsize::new(0));
    let mut subscriptions = Vec::new();
    for hub in [approve_changed.clone(), deny_changed.clone()] {
        let observed = Arc::clone(&notifications);
        subscriptions.push(hub.subscribe(move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
        }));
    }
    // The typed streams complete with the form and send nothing after it.
    let error_map_subscription = errors_changed.subscribe({
        let observed = Arc::clone(&notifications);
        move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
        }
    });
    let approve_error_subscription = form.approve_error_stream().subscribe({
        let observed = Arc::clone(&notifications);
        move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
        }
    });

    form.dispose();
    approve.raise_can_execute_changed();
    deny.raise_can_execute_changed();
    for hub in [approve_changed, deny_changed] {
        hub.send(Message::Custom {
            sender_id: 0,
            sender_name: "command".to_string(),
            name: "late-command-change".to_string(),
        });
    }
    errors_changed.send(BTreeMap::from([(
        "late".to_string(),
        "error-change".to_string(),
    )]));

    assert!(!approve.can_execute());
    assert!(!deny.can_execute());
    assert_eq!(notifications.load(Ordering::SeqCst), 2);
    drop(subscriptions);
    drop((error_map_subscription, approve_error_subscription));
}

#[test]
fn approved_callbacks_may_register_callbacks_reentrantly() {
    let form = FormVm::new("form", 1);
    let holder = Arc::new(Mutex::new(Some(form.clone())));
    let reentrant_holder = Arc::clone(&holder);
    let registered = Arc::new(Mutex::new(Vec::new()));
    let reentrant_registered = Arc::clone(&registered);
    let _registrar = form.subscribe_approved(move |_| {
        let form = reentrant_holder.lock().unwrap().clone().unwrap();
        reentrant_registered
            .lock()
            .unwrap()
            .push(form.subscribe_approved(|_| {}));
    });
    form.set_model(2);
    let (completed, completion) = mpsc::channel();

    std::thread::spawn(move || {
        completed.send(form.approve()).unwrap();
    });

    assert!(completion
        .recv_timeout(Duration::from_secs(1))
        .expect("approval deadlocked while invoking a callback")
        .is_ok());
}

#[test]
fn validators_may_register_validators_reentrantly() {
    let form = FormVm::new("form", 1);
    let holder = Arc::new(Mutex::new(Some(form.clone())));
    let reentrant_holder = Arc::clone(&holder);
    let first_call = Arc::new(AtomicBool::new(true));
    let reentrant_first_call = Arc::clone(&first_call);
    let (completed, completion) = mpsc::channel();

    std::thread::spawn(move || {
        form.with_field_validator("outer", move |_| {
            if reentrant_first_call.swap(false, Ordering::SeqCst) {
                let form = reentrant_holder.lock().unwrap().clone().unwrap();
                form.with_field_validator("inner", |_| None);
            }
            None
        });
        completed.send(()).unwrap();
    });

    completion
        .recv_timeout(Duration::from_secs(1))
        .expect("validation deadlocked while invoking a validator");
}

#[test]
fn snapshotter_may_read_snapshot_reentrantly() {
    let holder = Arc::new(Mutex::new(None::<FormVm<i32>>));
    let reentrant_holder = Arc::clone(&holder);
    let armed = Arc::new(AtomicBool::new(false));
    let reentrant_armed = Arc::clone(&armed);
    let form = FormVm::builder()
        .initial(1)
        .persister(|_| Ok(()))
        .snapshotter(move |model| {
            if reentrant_armed.load(Ordering::SeqCst) {
                let form = reentrant_holder.lock().unwrap().clone().unwrap();
                let _ = form.snapshot();
            }
            *model
        })
        .build()
        .unwrap();
    *holder.lock().unwrap() = Some(form.clone());
    armed.store(true, Ordering::SeqCst);
    form.set_model(2);
    let (completed, completion) = mpsc::channel();

    std::thread::spawn(move || {
        form.revert();
        completed.send(()).unwrap();
    });

    completion
        .recv_timeout(Duration::from_secs(1))
        .expect("revert deadlocked while invoking the snapshotter");
}

/// DISP-004 — interaction owners complete once and preserve their post-dispose contract
#[test]
fn repeated_form_and_modal_dispose_preserve_one_terminal_result() {
    let persisted = Arc::new(Mutex::new(0));
    let persisted_inner = persisted.clone();
    let form = FormVm::with_options(
        "form",
        1,
        move |_| {
            *persisted_inner.lock().unwrap() += 1;
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    form.set_model(2);
    form.dispose();
    form.dispose();
    form.approve_command().execute();
    assert_eq!(*persisted.lock().unwrap(), 0);

    let modal = ModalVm::new("cancel");
    modal.dismiss("first");
    modal.dispose();
    modal.dispose();
    assert_eq!(modal.completion().wait(), "first");
}

/// FORM-015 — ApproveCommand surfaces persister failure on ApproveErrors
#[test]
fn approve_command_surfaces_persister_failure_on_error_channel() {
    let form = FormVm::with_options(
        "form",
        1,
        |_| Err(VmxError::Other("boom".to_string())),
        false,
        MessageHub::new(),
    );
    let form_approve_errors_record = record_approve_errors(form.approve_error_stream());
    let approved = Arc::new(AtomicUsize::new(0));
    let approved_inner = approved.clone();
    let _approved = form.subscribe_approved(move |_| {
        approved_inner.fetch_add(1, Ordering::SeqCst);
    });
    form.set_model(2);

    form.approve_command().execute();

    // The stream delivers the persister's error `e` itself, not a substitute.
    assert_eq!(
        form_approve_errors_record.values(),
        vec![VmxError::Other("boom".to_string())]
    );
    assert_eq!(form.snapshot(), 1);
    assert!(form.is_dirty());
    assert_eq!(approved.load(Ordering::SeqCst), 0);
}

/// The deprecated `errors_changed()` hub keeps sending its name-only message,
/// once per effective change of the errors.
#[test]
#[allow(deprecated)]
fn deprecated_errors_changed_hub_still_sends_its_name() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", |model| {
        (*model == 1).then(|| "must not be one".to_string())
    });
    let errors_changed = form.errors_changed().record(64);

    // Each set is an effective change.
    form.set_model(1);
    form.set_model(2);

    let names: Vec<String> = errors_changed
        .messages()
        .into_iter()
        .map(|message| match message {
            Message::Custom { name, .. } => name,
            other => panic!("expected a Custom hub message, got {other:?}"),
        })
        .collect();
    assert_eq!(names, vec!["errors_changed", "errors_changed"]);
}

/// The deprecated `approve_errors()` hub keeps sending the error text, with
/// no error value.
#[test]
#[allow(deprecated)]
fn deprecated_approve_errors_hub_still_sends_the_error_text() {
    let form = FormVm::with_options(
        "form",
        0,
        |_| Err(VmxError::Other("boom".to_string())),
        false,
        MessageHub::new(),
    );
    let approve_errors = form.approve_errors().record(64);

    form.set_model(1);
    form.approve_command().execute();

    let names: Vec<String> = approve_errors
        .messages()
        .into_iter()
        .map(|message| match message {
            Message::Custom { name, .. } => name,
            other => panic!("expected a Custom hub message, got {other:?}"),
        })
        .collect();
    assert_eq!(names, vec!["boom"]);
}

/// `error_map()` returns the field keys of a failing validator, and
/// `error_map_changes()` delivers the same map once per change, and nothing
/// for an unchanged map.
#[test]
fn error_map_changes_delivers_the_committed_map_once_per_change() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", |model| {
        (*model > 0).then(|| "must be zero".to_string())
    });
    let record = record_error_maps(form.error_map_changes());
    let failing = BTreeMap::from([("amount".to_string(), "must be zero".to_string())]);

    form.set_model(1);
    assert_eq!(form.error_map(), failing);
    assert_eq!(record.values(), vec![failing.clone()]);

    // Still failing with the same map: no change, nothing delivered.
    form.set_model(2);
    assert_eq!(record.len(), 1);

    form.set_model(0);
    assert!(form.error_map().is_empty());
    assert_eq!(record.values(), vec![failing, BTreeMap::new()]);
}

/// FORM-016 — Field validator populates field error
#[test]
fn field_validator_populates_field_error() {
    let form = FormVm::new("form", "".to_string());
    form.with_field_validator("name", |model| {
        if model.is_empty() {
            Some("required".to_string())
        } else {
            None
        }
    });

    assert_eq!(form.field_error("name"), Some("required".to_string()));
    assert_eq!(form.error_map().get("name"), Some(&"required".to_string()));
}

/// FORM-017 — Model validator populates errors
#[test]
fn model_validator_populates_errors() {
    let form = FormVm::new("form", 0);
    form.with_model_validator(|model| {
        let mut errors = BTreeMap::new();
        if *model == 0 {
            errors.insert("amount".to_string(), "nonzero".to_string());
        }
        errors
    });

    assert_eq!(form.field_error("amount"), Some("nonzero".to_string()));

    // Spec chapter 20: a none value removes a field error.
    form.with_field_validator("limit", |_| Some("too high".to_string()));
    form.with_clearing_model_validator(|_| BTreeMap::from([("limit".to_string(), None)]));
    assert_eq!(form.field_error("limit"), None);
    assert!(!form.error_map().contains_key("limit"));
}

/// FORM-018 — IsValid reflects errors
#[test]
fn is_valid_reflects_errors() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", |model| {
        (*model == 0).then(|| "nonzero".to_string())
    });

    assert!(!form.is_valid());
    form.set_model(1);
    assert!(form.is_valid());
}

/// FORM-019 — Invalid form blocks approval
#[test]
fn invalid_form_blocks_approval() {
    let persisted = Arc::new(Mutex::new(0));
    let persisted_inner = persisted.clone();
    let form = FormVm::with_options(
        "form",
        0,
        move |_| {
            *persisted_inner.lock().unwrap() += 1;
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    form.with_field_validator("amount", |model| {
        (*model == 0).then(|| "nonzero".to_string())
    });

    assert!(!form.approve_command().can_execute());
    assert_eq!(form.approve(), Ok(()));
    assert_eq!(*persisted.lock().unwrap(), 0);
}

/// FORM-020 — Validation reruns after model mutation
#[test]
fn validation_reruns_after_model_mutation() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", |model| {
        (*model == 0).then(|| "nonzero".to_string())
    });

    form.set_model(1);

    assert!(form.error_map().is_empty());
    assert!(form.is_valid());
}

/// FORM-021 — ErrorsChanged fires only on effective changes
#[test]
fn errors_changed_fires_only_on_effective_changes() {
    let form = FormVm::new("form", 0);
    let form_errors_changed_record = record_error_maps(form.error_map_changes());
    form.with_field_validator("amount", |model| {
        (*model > 0).then(|| "must be zero".to_string())
    });
    let initial = form_errors_changed_record.values().len();
    assert!(form.error_map().is_empty());

    // Effective change: the error map gains "amount".
    form.set_model(1);
    assert_eq!(form_errors_changed_record.values().len(), initial + 1);
    let expected = BTreeMap::from([("amount".to_string(), "must be zero".to_string())]);
    assert_eq!(form.error_map(), expected);

    // The model changes but the effective error map is identical: no event.
    form.set_model(2);
    assert_eq!(form.model(), 2);
    assert_eq!(form_errors_changed_record.values().len(), initial + 1);
    assert_eq!(form.error_map(), expected);
}

/// FORM-022 — FormVMBuilder<TM> registers validators immutably
#[test]
fn builder_registers_validators_immutably() {
    let base = FormVm::builder().initial(0).persister(|_| Ok(()));
    let with_validator = base.clone().validator("amount", |model| {
        (*model == 0).then(|| "nonzero".to_string())
    });

    assert!(base.build().unwrap().is_valid());
    assert!(!with_validator.build().unwrap().is_valid());
}

/// FORM-023 — Clearing errors enables approval when other gates pass
#[test]
fn clearing_errors_enables_approval() {
    let form = FormVm::with_options("form", 0, |_| Ok(()), true, MessageHub::new());
    form.with_field_validator("amount", |model| {
        (*model == 0).then(|| "nonzero".to_string())
    });

    form.set_model(1);

    assert!(form.is_valid());
    assert!(form.approve_command().can_execute());
}

/// FORM-024 — Reset runs after persistence and OnApproved receives the captured model
#[test]
fn reset_runs_after_persist_and_approved_uses_captured_model() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let persist_order = order.clone();
    let reset_order = order.clone();
    let form = FormVm::builder()
        .initial("initial".to_string())
        .persister(move |model| {
            persist_order
                .lock()
                .unwrap()
                .push(format!("persist:{model}"));
            Ok(())
        })
        .reset_on_approved(move |model| {
            reset_order.lock().unwrap().push(format!("reset:{model}"));
            Ok("reset".to_string())
        })
        .build()
        .unwrap();
    let approved_order = order.clone();
    let observed_form = form.clone();
    let _approved = form.subscribe_approved(move |model| {
        assert_eq!(observed_form.model(), "reset");
        assert_eq!(observed_form.snapshot(), "reset");
        assert!(!observed_form.is_dirty());
        approved_order
            .lock()
            .unwrap()
            .push(format!("approved:{model}"));
    });
    form.set_model("saved".to_string());

    form.approve().unwrap();

    assert_eq!(
        *order.lock().unwrap(),
        vec!["persist:saved", "reset:saved", "approved:saved"]
    );
    assert_eq!(form.model(), "reset");
    assert_eq!(form.snapshot(), "reset");
    assert!(!form.is_dirty());
}

#[test]
fn reset_error_observer_mutation_runs_after_pristine_approval() {
    let form = FormVm::builder()
        .initial("saved".to_string())
        .persister(|_| Ok(()))
        .validator("value", |model| {
            model.is_empty().then(|| "required".to_string())
        })
        .reset_on_approved(|_| Ok(String::new()))
        .build()
        .unwrap();
    let reentrant_form = form.clone();
    let _subscription = form.error_map_changes().subscribe(move |_| {
        reentrant_form.set_model("reentrant".to_string());
    });
    let observed = Arc::new(Mutex::new(Vec::new()));
    let observed_inner = Arc::clone(&observed);
    let approval_form = form.clone();
    let _approved = form.subscribe_approved(move |approved| {
        observed_inner.lock().unwrap().push((
            approved,
            approval_form.model(),
            approval_form.snapshot(),
            approval_form.is_dirty(),
        ));
    });

    form.approve().unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![("saved".to_string(), String::new(), String::new(), false)]
    );
    assert_eq!(form.model(), "reentrant");
    assert_eq!(form.snapshot(), "");
    assert!(form.is_dirty());
}

#[derive(Clone, Debug)]
struct ResetModel {
    value: String,
    nested: Arc<Mutex<Vec<i32>>>,
}

impl PartialEq for ResetModel {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && *self.nested.lock().unwrap() == *other.nested.lock().unwrap()
    }
}

/// FORM-025 — Reset output is snapshotted twice, independent, revalidated, and strict-clean
#[test]
fn reset_is_snapshotted_twice_and_revalidated() {
    let calls = Arc::new(Mutex::new(0));
    let calls_inner = calls.clone();
    let form = FormVm::builder()
        .initial(ResetModel {
            value: "initial".into(),
            nested: Arc::new(Mutex::new(vec![])),
        })
        .persister(|_| Ok(()))
        .strict(true)
        .snapshotter(move |model| {
            *calls_inner.lock().unwrap() += 1;
            ResetModel {
                value: model.value.clone(),
                nested: Arc::new(Mutex::new(model.nested.lock().unwrap().clone())),
            }
        })
        .validator("value", |model| {
            model.value.is_empty().then(|| "required".to_string())
        })
        .reset_on_approved(|_| {
            Ok(ResetModel {
                value: String::new(),
                nested: Arc::new(Mutex::new(vec![1])),
            })
        })
        .build()
        .unwrap();
    *calls.lock().unwrap() = 0;
    let approve_command = form.approve_command();
    let approve_command_can_execute_changed_record =
        approve_command.can_execute_changed().record(1024);
    form.set_model(ResetModel {
        value: "saved".into(),
        nested: Arc::new(Mutex::new(vec![])),
    });
    let notifications_before_approve = approve_command_can_execute_changed_record.messages().len();

    form.approve().unwrap();

    assert_eq!(*calls.lock().unwrap(), 2);
    assert!(!Arc::ptr_eq(&form.model().nested, &form.snapshot().nested));
    let reset_value = ResetModel {
        value: String::new(),
        nested: Arc::new(Mutex::new(vec![1])),
    };
    assert_eq!(form.model(), reset_value);
    assert_eq!(form.snapshot(), reset_value);
    assert!(!form.is_dirty());
    assert_eq!(form.field_error("value"), Some("required".to_string()));
    assert!(!form.is_valid());
    assert!(!approve_command.can_execute());
    // One change on admission and exactly one on settlement (FORM-032); the
    // settlement change also announces the strict/validity transition.
    assert_eq!(
        approve_command_can_execute_changed_record.messages().len(),
        notifications_before_approve + 2
    );
}

/// FORM-026 — Post-persist reset failure is atomic and observed exactly once
#[test]
fn reset_failure_is_atomic_and_singly_observed() {
    let persisted = Arc::new(Mutex::new(0));
    let persisted_inner = persisted.clone();
    let direct = FormVm::builder()
        .initial("initial".to_string())
        .persister(move |_| {
            *persisted_inner.lock().unwrap() += 1;
            Ok(())
        })
        .reset_on_approved(|_| Err(VmxError::Other("reset failed".to_string())))
        .build()
        .unwrap();
    let direct_approve_errors_record = record_approve_errors(direct.approve_error_stream());
    let direct_approved = Arc::new(AtomicUsize::new(0));
    let direct_approved_inner = direct_approved.clone();
    let _direct_approved = direct.subscribe_approved(move |_| {
        direct_approved_inner.fetch_add(1, Ordering::SeqCst);
    });
    direct.set_model("saved".to_string());
    // The awaiter receives the reset callback's own error `e`.
    assert_eq!(
        direct.approve(),
        Err(VmxError::Other("reset failed".to_string()))
    );
    assert_eq!(*persisted.lock().unwrap(), 1);
    assert_eq!(direct.model(), "saved");
    assert_eq!(direct.snapshot(), "initial");
    assert_eq!(direct_approved.load(Ordering::SeqCst), 0);
    assert!(direct_approve_errors_record.values().is_empty());

    let command = FormVm::builder()
        .initial("initial".to_string())
        .persister(|_| Ok(()))
        .reset_on_approved(|_| Err(VmxError::Other("reset failed".to_string())))
        .build()
        .unwrap();
    let command_approve_errors_record = record_approve_errors(command.approve_error_stream());
    command.set_model("saved".to_string());
    let command_approved = Arc::new(AtomicUsize::new(0));
    let command_approved_inner = command_approved.clone();
    let _command_approved = command.subscribe_approved(move |_| {
        command_approved_inner.fetch_add(1, Ordering::SeqCst);
    });
    command.approve_command().execute();
    assert_eq!(
        command_approve_errors_record.values(),
        vec![VmxError::Other("reset failed".to_string())]
    );
    assert_eq!(command_approved.load(Ordering::SeqCst), 0);
}

/// FORM-027 — Reset is skipped without successful approval
#[test]
fn reset_is_skipped_without_successful_approval() {
    let calls = Arc::new(Mutex::new(0));
    let reset = {
        let calls = calls.clone();
        move |model: &i32| {
            *calls.lock().unwrap() += 1;
            Ok(*model)
        }
    };
    let invalid = FormVm::builder()
        .initial(0)
        .persister(|_| Ok(()))
        .validator("value", |model| {
            (*model == 0).then(|| "required".to_string())
        })
        .reset_on_approved(reset)
        .build()
        .unwrap();
    assert_eq!(invalid.approve(), Ok(()));
    let failed_calls = calls.clone();
    let failed = FormVm::builder()
        .initial(1)
        .persister(|_| Err(VmxError::Other("persist failed".to_string())))
        .reset_on_approved(move |model| {
            *failed_calls.lock().unwrap() += 1;
            Ok(*model)
        })
        .build()
        .unwrap();
    assert!(failed.approve().is_err());
    let denied_calls = calls.clone();
    let denied = FormVm::builder()
        .initial(1)
        .persister(|_| Ok(()))
        .reset_on_approved(move |model| {
            *denied_calls.lock().unwrap() += 1;
            Ok(*model)
        })
        .build()
        .unwrap();
    denied.set_model(2);
    denied.deny_command().execute();
    assert_eq!(*calls.lock().unwrap(), 0);
}

/// FORM-028 — Disposal during persistence suppresses reset and notification
#[test]
fn disposal_during_persist_suppresses_reset() {
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let persist_entered = entered.clone();
    let persist_release = release.clone();
    let resets = Arc::new(Mutex::new(0));
    let resets_inner = resets.clone();
    let form = FormVm::builder()
        .initial(1)
        .persister(move |_| {
            persist_entered.wait();
            persist_release.wait();
            Ok(())
        })
        .reset_on_approved(move |model| {
            *resets_inner.lock().unwrap() += 1;
            Ok(*model)
        })
        .build()
        .unwrap();
    form.set_model(2);
    let worker_form = form.clone();
    let worker = std::thread::spawn(move || worker_form.approve());
    entered.wait();
    form.dispose();
    release.wait();
    worker.join().unwrap().unwrap();

    assert_eq!(*resets.lock().unwrap(), 0);
    assert_eq!(form.model(), 2);
    assert_eq!(form.snapshot(), 1);
}

/// FORM-029 — Reset is authoritative over a racing model mutation
#[test]
fn reset_wins_racing_model_mutation() {
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let persist_entered = entered.clone();
    let persist_release = release.clone();
    let reset_inputs = Arc::new(Mutex::new(Vec::new()));
    let reset_inputs_inner = reset_inputs.clone();
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let persisted_inner = persisted.clone();
    let form = FormVm::builder()
        .initial("initial".to_string())
        .persister(move |model: &String| {
            persisted_inner.lock().unwrap().push(model.clone());
            persist_entered.wait();
            persist_release.wait();
            Ok(())
        })
        .validator("value", |model| {
            model.is_empty().then(|| "required".to_string())
        })
        .reset_on_approved(move |model| {
            reset_inputs_inner.lock().unwrap().push(model.clone());
            Ok(format!("reset:{model}"))
        })
        .build()
        .unwrap();
    let approve_command = form.approve_command();
    let approve_command_can_execute_changed_record =
        approve_command.can_execute_changed().record(1024);
    let approved = Arc::new(Mutex::new(Vec::new()));
    let approved_inner = approved.clone();
    let _approved =
        form.subscribe_approved(move |model| approved_inner.lock().unwrap().push(model));
    form.set_model("saved".to_string());
    let worker_form = form.clone();
    let worker = std::thread::spawn(move || worker_form.approve());
    entered.wait();
    form.set_model("racing".to_string());
    release.wait();
    worker.join().unwrap().unwrap();

    // m1 == "saved"; m2 == "racing".
    assert_eq!(*persisted.lock().unwrap(), vec!["saved"]);
    assert_eq!(*reset_inputs.lock().unwrap(), vec!["saved"]);
    assert_eq!(*approved.lock().unwrap(), vec!["saved"]);
    assert_eq!(form.model(), "reset:saved");
    assert_eq!(form.snapshot(), "reset:saved");
    assert!(!form.is_dirty());
    assert!(approve_command.can_execute());
    assert_eq!(
        approve_command_can_execute_changed_record.messages().len(),
        2
    );
}

#[test]
fn dropping_form_releases_cached_command_captures() {
    let marker = Arc::new(());
    let released = Arc::downgrade(&marker);
    let form = FormVm::with_options(
        "form",
        1,
        move |_| {
            let _keep_alive = &marker;
            Ok(())
        },
        false,
        MessageHub::new(),
    );
    drop(form.approve_command());
    drop(form.deny_command());

    drop(form);

    assert!(
        released.upgrade().is_none(),
        "cached commands must not strongly retain their form"
    );
}

// ---------------------------------------------------------------------------
// Clear-capable model validators (#333): flavor-local repair of the existing
// spec/20 rule that a none value removes a field error; no new conformance ID.
// ---------------------------------------------------------------------------

fn amount_below_ten(model: &i32) -> Option<String> {
    (*model < 10).then(|| "below ten".to_string())
}

fn updates(entries: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    entries
        .iter()
        .map(|(field, error)| (field.to_string(), error.map(str::to_string)))
        .collect()
}

fn approval_changes(recorder: &vmx::MessageRecorder) -> usize {
    recorder.len()
}

fn assert_surfaces(form: &FormVm<i32>, expected: &[(&str, &str)]) {
    let expected_map: BTreeMap<String, String> = expected
        .iter()
        .map(|(field, error)| (field.to_string(), error.to_string()))
        .collect();
    assert_eq!(form.error_map(), expected_map);
    for (field, error) in expected {
        assert_eq!(form.field_error(field), Some(error.to_string()));
    }
    assert_eq!(
        form.field_error("amount").is_some(),
        expected_map.contains_key("amount")
    );
    assert_eq!(form.is_valid(), expected.is_empty());
    assert_eq!(form.can_approve(), expected.is_empty());
    assert_eq!(form.approve_command().can_execute(), expected.is_empty());
}

#[test]
fn model_clear_removes_field_error_and_updates_admission_once() {
    let form = FormVm::new("form", 0);
    let form_errors_changed_record = record_error_maps(form.error_map_changes());
    let approval_record = form.approve_command().can_execute_changed().record(1024);
    form.with_field_validator("amount", amount_below_ten);
    form.with_clearing_model_validator(|model| {
        if *model == 5 {
            updates(&[("amount", None)])
        } else {
            BTreeMap::new()
        }
    });
    assert_surfaces(&form, &[("amount", "below ten")]);
    let admission = approval_changes(&approval_record);
    let events = form_errors_changed_record.values().len();

    form.set_model(5);

    assert_surfaces(&form, &[]);
    assert_eq!(approval_changes(&approval_record), admission + 1);
    assert_eq!(form_errors_changed_record.values().len(), events + 1);
}

#[test]
fn model_replacement_overrides_field_error() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", amount_below_ten);
    form.with_clearing_model_validator(|_| updates(&[("amount", Some("replaced"))]));

    assert_surfaces(&form, &[("amount", "replaced")]);
}

#[test]
fn omitted_model_entry_preserves_field_error() {
    let form = FormVm::new("form", 0);
    form.with_field_validator("amount", amount_below_ten);
    form.with_clearing_model_validator(|_| updates(&[("other", None)]));

    assert_surfaces(&form, &[("amount", "below ten")]);
}

#[test]
fn later_model_clear_is_not_collapsed_into_omission() {
    let form = FormVm::new("form", 0);
    form.with_clearing_model_validator(|_| updates(&[("amount", Some("first"))]));
    form.with_clearing_model_validator(|_| updates(&[("amount", None)]));
    assert_surfaces(&form, &[]);

    let reversed = FormVm::new("form", 0);
    reversed.with_clearing_model_validator(|_| updates(&[("amount", None)]));
    reversed.with_clearing_model_validator(|_| updates(&[("amount", Some("second"))]));
    assert_surfaces(&reversed, &[("amount", "second")]);
}

#[test]
fn empty_string_model_error_is_an_error() {
    let form = FormVm::new("form", 0);
    form.with_clearing_model_validator(|_| updates(&[("amount", Some(""))]));

    assert_surfaces(&form, &[("amount", "")]);
}

#[test]
fn clearing_an_unknown_field_is_a_noop() {
    let form = FormVm::new("form", 0);
    let form_errors_changed_record = record_error_maps(form.error_map_changes());
    let events = form_errors_changed_record.values().len();
    form.with_clearing_model_validator(|_| updates(&[("missing", None)]));

    assert_surfaces(&form, &[]);
    assert_eq!(form_errors_changed_record.values().len(), events);
}

#[test]
fn repeated_identical_effective_errors_emit_once() {
    let form = FormVm::new("form", 20);
    let form_errors_changed_record = record_error_maps(form.error_map_changes());
    form.with_field_validator("amount", amount_below_ten);
    form.with_clearing_model_validator(|model| {
        if *model == 5 {
            updates(&[("amount", None)])
        } else {
            BTreeMap::new()
        }
    });
    let events = form_errors_changed_record.values().len();

    form.set_model(1);
    form.set_model(2);
    form.set_model(3);

    assert_eq!(form_errors_changed_record.values().len(), events + 1);
    assert_surfaces(&form, &[("amount", "below ten")]);
}

#[test]
fn clears_hold_after_construction_deny_and_reset_on_approved() {
    let form = FormVm::builder()
        .initial(5)
        .persister(|_| Ok(()))
        .reset_on_approved(|_| Ok(5))
        .validator("amount", amount_below_ten)
        .clearing_model_validator(|model| {
            if *model == 5 {
                updates(&[("amount", None)])
            } else {
                BTreeMap::new()
            }
        })
        .build()
        .unwrap();
    assert_surfaces(&form, &[]);

    form.set_model(3);
    assert_surfaces(&form, &[("amount", "below ten")]);

    form.deny_command().execute();
    assert_surfaces(&form, &[]);

    form.set_model(12);
    assert_surfaces(&form, &[]);
    assert_eq!(form.approve(), Ok(()));
    assert_eq!(form.model(), 5);
    assert_surfaces(&form, &[]);
}

#[test]
fn builder_and_direct_configuration_express_the_same_clear() {
    let clear_at_five = |model: &i32| {
        if *model == 5 {
            updates(&[("amount", None)])
        } else {
            BTreeMap::new()
        }
    };
    let built = FormVm::builder()
        .initial(5)
        .persister(|_| Ok(()))
        .validator("amount", amount_below_ten)
        .clearing_model_validator(clear_at_five)
        .build()
        .unwrap();
    let direct = FormVm::new("form", 5);
    direct.with_field_validator("amount", amount_below_ten);
    direct.with_clearing_model_validator(clear_at_five);

    for model in [5, 3] {
        built.set_model(model);
        direct.set_model(model);
        assert_eq!(built.error_map(), direct.error_map());
        assert_eq!(built.is_valid(), direct.is_valid());
    }
}

#[test]
fn whole_model_validators_keep_each_others_errors() {
    let form = FormVm::new("form", 0)
        .with_validator(|_| vec!["first".to_string()])
        .with_validator(|_| vec!["second".to_string()]);

    assert_eq!(
        form.errors(),
        vec!["first".to_string(), "second".to_string()]
    );
}

#[test]
fn whole_model_validator_after_dispose_is_inactive() {
    let form = FormVm::new("form", 0);
    form.dispose();

    let form = form.with_validator(|_| vec!["late".to_string()]);

    assert!(form.is_valid());
    assert!(form.errors().is_empty());
}

/// #1046 — builds a form whose reset validation blocks once on the reset model
/// `-1`. It approves on one thread and runs `register` on another while that
/// validation waits, then returns the form after both threads finish.
fn reset_approval_with_concurrent_registration(
    register: impl FnOnce(FormVm<i32>) + Send + 'static,
) -> FormVm<i32> {
    let (entered, entered_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let gate = Mutex::new(Some((entered, release_rx)));
    let form = FormVm::builder()
        .initial(5)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved(|_| Ok(-1))
        // A model validator runs after the validation has read both validator
        // lists, so a registration while it waits is not in this run.
        .clearing_model_validator(move |model| {
            if *model == -1 {
                let taken = gate.lock().unwrap().take();
                if let Some((entered, release)) = taken {
                    entered.send(()).unwrap();
                    let _ = release.recv_timeout(Duration::from_secs(10));
                }
            }
            BTreeMap::new()
        })
        .build()
        .unwrap();

    let approver = std::thread::spawn({
        let form = form.clone();
        move || form.approve()
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let registrar = std::thread::spawn({
        let form = form.clone();
        move || register(form)
    });
    // Before the fix the registration finished at once, while the reset
    // validation still waited. Give it that chance, then release the gate. The
    // fixed form ends correct in either order.
    let deadline = std::time::Instant::now() + Duration::from_millis(200);
    while !registrar.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    release.send(()).unwrap();
    approver.join().unwrap().unwrap();
    registrar.join().unwrap();
    form
}

#[test]
fn reset_approval_applies_a_field_validator_registered_meanwhile() {
    let form = reset_approval_with_concurrent_registration(|form| {
        form.with_field_validator("neg", |model| (*model < 0).then(|| "negative".to_string()));
    });

    assert_eq!(form.model(), -1);
    assert_eq!(form.field_error("neg").as_deref(), Some("negative"));
    assert!(!form.is_valid());
}

#[test]
fn reset_approval_applies_a_model_validator_registered_meanwhile() {
    let form = reset_approval_with_concurrent_registration(|form| {
        let _ = form.with_validator(|model| {
            if *model < 0 {
                vec!["negative".to_string()]
            } else {
                Vec::new()
            }
        });
    });

    assert_eq!(form.model(), -1);
    assert_eq!(form.errors(), vec!["negative".to_string()]);
    assert!(!form.is_valid());
}

#[test]
fn reset_approval_applies_a_clearing_model_validator_registered_meanwhile() {
    let form = reset_approval_with_concurrent_registration(|form| {
        form.with_clearing_model_validator(|model| {
            BTreeMap::from([(
                "neg".to_string(),
                (*model < 0).then(|| "negative".to_string()),
            )])
        });
    });

    assert_eq!(form.model(), -1);
    assert_eq!(form.field_error("neg").as_deref(), Some("negative"));
    assert!(!form.is_valid());
}

/// #1046 — stress: reset approvals race validator registrations from another
/// thread. After each round, the committed errors are those of every
/// registered validator applied to the committed model.
#[test]
fn reset_approvals_racing_validator_registrations_commit_complete_errors() {
    const ROUNDS: i32 = 1_000;
    let form = FormVm::builder()
        .initial(1)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved(|model| Ok(-*model))
        .build()
        .unwrap();
    let mut expected = BTreeMap::new();
    for round in 0..ROUNDS {
        form.set_model(round + 1);
        let start = Arc::new(Barrier::new(2));
        let approver = std::thread::spawn({
            let (form, start) = (form.clone(), Arc::clone(&start));
            move || {
                start.wait();
                form.approve()
            }
        });
        let field = format!("neg{round:04}");
        let registrar = std::thread::spawn({
            let (form, start, field) = (form.clone(), Arc::clone(&start), field.clone());
            move || {
                start.wait();
                form.with_field_validator(field, |model| {
                    (*model < 0).then(|| "negative".to_string())
                });
            }
        });
        approver.join().unwrap().unwrap();
        registrar.join().unwrap();
        expected.insert(field, "negative".to_string());

        assert_eq!(form.model(), -(round + 1), "round {round}");
        assert_eq!(form.error_map(), expected, "round {round}");
    }
}

/// #1046 — a validator that registers another validator on the same thread
/// while the reset model validates: the committed errors include it.
#[test]
fn reset_approval_applies_a_validator_registered_reentrantly_during_its_validation() {
    let holder: Arc<Mutex<Option<FormVm<i32>>>> = Arc::new(Mutex::new(None));
    let armed = Arc::new(AtomicBool::new(true));
    let form = FormVm::builder()
        .initial(5)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved(|_| Ok(-1))
        .clearing_model_validator({
            let (holder, armed) = (Arc::clone(&holder), Arc::clone(&armed));
            move |model| {
                if *model == -1 && armed.swap(false, Ordering::SeqCst) {
                    let form = holder.lock().unwrap().clone().unwrap();
                    form.with_field_validator("neg", |model| {
                        (*model < 0).then(|| "negative".to_string())
                    });
                }
                BTreeMap::new()
            }
        })
        .build()
        .unwrap();
    *holder.lock().unwrap() = Some(form.clone());

    form.approve().unwrap();

    assert!(!armed.load(Ordering::SeqCst), "the registration ran");
    assert_eq!(form.model(), -1);
    assert_eq!(form.field_error("neg").as_deref(), Some("negative"));
    assert!(!form.is_valid());
    holder.lock().unwrap().take();
}

/// #1046 review — a chain of re-entrant registrations during the reset
/// validation: every validator in the chain applies to the committed model.
#[test]
fn reset_approval_applies_a_chain_of_validators_registered_reentrantly() {
    let holder: Arc<Mutex<Option<FormVm<i32>>>> = Arc::new(Mutex::new(None));
    let first_armed = Arc::new(AtomicBool::new(true));
    let second_armed = Arc::new(AtomicBool::new(true));
    let negative = |model: &i32| (*model < 0).then(|| "negative".to_string());
    let form = FormVm::builder()
        .initial(5)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved(|_| Ok(-1))
        .clearing_model_validator({
            let holder = Arc::clone(&holder);
            let (first_armed, second_armed) = (Arc::clone(&first_armed), Arc::clone(&second_armed));
            move |model| {
                if *model == -1 && first_armed.swap(false, Ordering::SeqCst) {
                    let form = holder.lock().unwrap().clone().unwrap();
                    let (holder, second_armed) = (Arc::clone(&holder), Arc::clone(&second_armed));
                    form.with_field_validator("x", move |model| {
                        if *model == -1 && second_armed.swap(false, Ordering::SeqCst) {
                            let form = holder.lock().unwrap().clone().unwrap();
                            form.with_field_validator("y", negative);
                        }
                        negative(model)
                    });
                }
                BTreeMap::new()
            }
        })
        .build()
        .unwrap();
    *holder.lock().unwrap() = Some(form.clone());

    form.approve().unwrap();
    holder.lock().unwrap().take();

    assert!(!first_armed.load(Ordering::SeqCst) && !second_armed.load(Ordering::SeqCst));
    assert_eq!(form.model(), -1);
    assert_eq!(
        form.error_map(),
        BTreeMap::from([
            ("x".to_string(), "negative".to_string()),
            ("y".to_string(), "negative".to_string()),
        ])
    );
}

/// #1046 review — a reset validator that disposes the form: the approval
/// commits nothing and publishes no approval (spec/20 §5.3).
#[test]
fn reset_approval_commits_nothing_when_its_validation_disposes_the_form() {
    let holder: Arc<Mutex<Option<FormVm<i32>>>> = Arc::new(Mutex::new(None));
    let approved = Arc::new(AtomicUsize::new(0));
    let form = FormVm::builder()
        .initial(5)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved(|_| Ok(-1))
        .validator("dispose", {
            let holder = Arc::clone(&holder);
            move |model: &i32| {
                if *model == -1 {
                    holder.lock().unwrap().clone().unwrap().dispose();
                }
                None
            }
        })
        .build()
        .unwrap();
    *holder.lock().unwrap() = Some(form.clone());
    let _subscriber = form.subscribe_approved({
        let approved = Arc::clone(&approved);
        move |_| {
            approved.fetch_add(1, Ordering::SeqCst);
        }
    });

    form.set_model(6);
    form.approve().unwrap();
    holder.lock().unwrap().take();

    assert_eq!(form.model(), 6);
    assert_eq!(form.snapshot(), 5);
    assert_eq!(approved.load(Ordering::SeqCst), 0);
}
