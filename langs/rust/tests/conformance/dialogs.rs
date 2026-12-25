use std::sync::{Arc, Mutex};

use vmx::{
    AsyncValue, DialogService, FileFilter, ModalVm, NotificationSeverity, NullDialogService,
    RelayCommand,
};

/// DIA-001 — PickFileToOpen contract
#[test]
fn pick_file_to_open_contract_allows_optional_arguments() {
    let service = NullDialogService;

    assert_eq!(service.pick_file_to_open(None, None).wait(), None);
    assert_eq!(
        service
            .pick_file_to_open(
                Some(FileFilter {
                    description: "Rust".to_string(),
                    extensions: vec!["*.rs".to_string()],
                }),
                Some("Open"),
            )
            .wait(),
        None
    );
}

/// DIA-002 — PickFileToSave contract
#[test]
fn pick_file_to_save_contract_allows_optional_arguments() {
    let service = NullDialogService;

    assert_eq!(service.pick_file_to_save(None, None, None).wait(), None);
    assert_eq!(
        service
            .pick_file_to_save(None, Some("Save"), Some("vmx.rs"))
            .wait(),
        None
    );
}

/// DIA-003 — Confirm contract
#[test]
fn confirm_contract_returns_boolean_safe_default() {
    let service = NullDialogService;

    assert!(!service.confirm("Proceed?", None).wait());
}

/// DIA-004 — Notify contract
#[test]
fn notify_contract_accepts_default_and_explicit_severity() {
    let service = NullDialogService;

    assert_eq!(NotificationSeverity::default(), NotificationSeverity::Info);
    service
        .notify("Info", None, NotificationSeverity::Info)
        .wait();
    service
        .notify("Warn", Some("Title"), NotificationSeverity::Warning)
        .wait();
    service
        .notify("Error", Some("Title"), NotificationSeverity::Error)
        .wait();
}

/// DIA-005 — NullDialogService null-object behavior
#[test]
fn null_dialog_service_returns_safe_defaults() {
    let service = NullDialogService;

    assert_eq!(service.pick_file_to_open(None, None).wait(), None);
    assert_eq!(service.pick_file_to_save(None, None, None).wait(), None);
    assert!(!service.confirm("anything", None).wait());
    service
        .notify("anything", None, NotificationSeverity::Info)
        .wait();
}

/// DIA-006 — Reentrancy is implementation-defined
#[test]
fn immediate_rejecting_reentrant_service_returns_safe_default() {
    #[derive(Clone, Default)]
    struct RejectingService;

    impl DialogService for RejectingService {
        fn pick_file_to_open(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn pick_file_to_save(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
            _suggested_name: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn confirm(&self, _message: &str, _title: Option<&str>) -> AsyncValue<bool> {
            AsyncValue::ready(false)
        }

        fn notify(
            &self,
            _message: &str,
            _title: Option<&str>,
            _severity: NotificationSeverity,
        ) -> AsyncValue<()> {
            AsyncValue::ready(())
        }
    }

    let service = RejectingService;

    assert!(!service.confirm("second", None).wait());
}

/// Dialog service whose `confirm` either rejects reentrant calls immediately
/// (`queueing == false`) or serialises them behind the pending one.
#[derive(Clone)]
struct ReentrantConfirmService {
    queueing: bool,
    pending: Arc<Mutex<Vec<AsyncValue<bool>>>>,
}

impl ReentrantConfirmService {
    fn new(queueing: bool) -> Self {
        Self {
            queueing,
            pending: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Host resolves the oldest outstanding dialog.
    fn resolve_next(&self, value: bool) {
        let next = self.pending.lock().unwrap().remove(0);
        assert!(next.resolve(value));
    }
}

impl DialogService for ReentrantConfirmService {
    fn pick_file_to_open(
        &self,
        _filter: Option<FileFilter>,
        _title: Option<&str>,
    ) -> AsyncValue<Option<String>> {
        AsyncValue::ready(None)
    }

    fn pick_file_to_save(
        &self,
        _filter: Option<FileFilter>,
        _title: Option<&str>,
        _suggested_name: Option<&str>,
    ) -> AsyncValue<Option<String>> {
        AsyncValue::ready(None)
    }

    fn confirm(&self, _message: &str, _title: Option<&str>) -> AsyncValue<bool> {
        let mut pending = self.pending.lock().unwrap();
        if !self.queueing && !pending.is_empty() {
            return AsyncValue::ready(false);
        }
        let decision = AsyncValue::pending();
        pending.push(decision.clone());
        decision
    }

    fn notify(
        &self,
        _message: &str,
        _title: Option<&str>,
        _severity: NotificationSeverity,
    ) -> AsyncValue<()> {
        AsyncValue::ready(())
    }
}

/// DIA-006 — an immediate-rejecting service resolves a second `confirm` made
/// while the first is pending with `false` at once, and the first call
/// continues to completion unaffected.
#[test]
fn immediate_rejecting_service_rejects_second_while_first_pending() {
    let service = ReentrantConfirmService::new(false);
    let first = service.confirm("first", None);
    assert_eq!(first.try_get(), None);

    let second = service.confirm("second", None);
    assert_eq!(second.try_get(), Some(false));
    assert_eq!(first.try_get(), None);

    service.resolve_next(true);
    assert!(first.wait());
}

/// DIA-006 — a queueing service serialises concurrent `confirm` calls and
/// both eventually resolve with valid values without raising.
#[test]
fn queueing_service_serialises_concurrent_confirms() {
    let service = ReentrantConfirmService::new(true);
    let callers = (0..2)
        .map(|index| {
            let service = service.clone();
            std::thread::spawn(move || service.confirm(&format!("call-{index}"), None).wait())
        })
        .collect::<Vec<_>>();
    while service.pending.lock().unwrap().len() < 2 {
        std::thread::yield_now();
    }
    service.resolve_next(true);
    service.resolve_next(false);
    let mut results = callers
        .into_iter()
        .map(|caller| caller.join().expect("confirm must not panic"))
        .collect::<Vec<_>>();
    results.sort_unstable();
    assert_eq!(results, vec![false, true]);
}

#[test]
fn dialog_contract_can_remain_pending_until_host_resolution() {
    #[derive(Clone)]
    struct PendingService {
        decision: AsyncValue<bool>,
    }

    impl DialogService for PendingService {
        fn pick_file_to_open(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn pick_file_to_save(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
            _suggested_name: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn confirm(&self, _message: &str, _title: Option<&str>) -> AsyncValue<bool> {
            self.decision.clone()
        }

        fn notify(
            &self,
            _message: &str,
            _title: Option<&str>,
            _severity: NotificationSeverity,
        ) -> AsyncValue<()> {
            AsyncValue::ready(())
        }
    }

    let decision = AsyncValue::pending();
    let service = PendingService {
        decision: decision.clone(),
    };
    let confirmation = service.confirm("Proceed?", None);
    assert_eq!(confirmation.try_get(), None);
    decision.resolve(true);
    assert!(confirmation.wait());
}

/// DIA-007 — Cancellation completes with safe default, does not throw
#[test]
fn cancellation_style_defaults_are_safe() {
    let service = NullDialogService;

    assert_eq!(service.pick_file_to_open(None, None).wait(), None);
    assert!(!service.confirm("cancelled", None).wait());
}

/// DIA-008 — ConfirmationDecoratorCommand integration
///
/// Rust has no `confirm(dialog_service, message)` overload; the delegate form
/// `inner.confirm(|| dialog.confirm("Proceed?", None))` is the integration.
#[test]
fn confirmation_decorator_uses_dialog_confirm_gate() {
    struct ScriptedDialog {
        prompts: Mutex<Vec<String>>,
        decision: Mutex<Option<AsyncValue<bool>>>,
    }

    impl DialogService for ScriptedDialog {
        fn pick_file_to_open(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn pick_file_to_save(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
            _suggested_name: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn confirm(&self, message: &str, _title: Option<&str>) -> AsyncValue<bool> {
            self.prompts.lock().unwrap().push(message.to_string());
            let decision = AsyncValue::pending();
            *self.decision.lock().unwrap() = Some(decision.clone());
            decision
        }

        fn notify(
            &self,
            _message: &str,
            _title: Option<&str>,
            _severity: NotificationSeverity,
        ) -> AsyncValue<()> {
            AsyncValue::ready(())
        }
    }

    let called = Arc::new(Mutex::new(0));
    let called_inner = called.clone();
    let enabled = Arc::new(Mutex::new(true));
    let enabled_inner = enabled.clone();
    let inner = RelayCommand::new(move || *called_inner.lock().unwrap() += 1)
        .with_can_execute(move || *enabled_inner.lock().unwrap());
    let dialog = Arc::new(ScriptedDialog {
        prompts: Mutex::new(Vec::new()),
        decision: Mutex::new(None),
    });
    let service = dialog.clone();
    let confirmed = inner.confirm(move || service.confirm("Proceed?", None));

    // CanExecute delegates to the inner command.
    assert!(confirmed.can_execute());
    *enabled.lock().unwrap() = false;
    assert!(!confirmed.can_execute());
    *enabled.lock().unwrap() = true;
    assert!(confirmed.can_execute());

    for (answer, expected_calls) in [(true, 1), (false, 1), (true, 2)] {
        let execution = confirmed.execute_async();
        // Execute first awaits the dialog's Confirm result.
        assert_eq!(
            *called.lock().unwrap(),
            expected_calls - usize::from(answer)
        );
        let decision = dialog
            .decision
            .lock()
            .unwrap()
            .take()
            .expect("dialog asked");
        decision.resolve(answer);
        execution.join().unwrap();
        assert_eq!(*called.lock().unwrap(), expected_calls, "answer = {answer}");
    }
    assert_eq!(
        *dialog.prompts.lock().unwrap(),
        vec!["Proceed?", "Proceed?", "Proceed?"]
    );

    // The null dialog's safe `false` never runs the inner command. The gate
    // stays pending until the test settles it with the null dialog's answer,
    // so the continuation runs on this thread inside `resolve` (ADR-0195)
    // before the count is read.
    let blocked_calls = Arc::new(Mutex::new(0));
    let blocked_inner = blocked_calls.clone();
    let gate = AsyncValue::<bool>::pending();
    let pending = gate.clone();
    let blocked = RelayCommand::new(move || *blocked_inner.lock().unwrap() += 1)
        .confirm(move || pending.clone());
    blocked.execute();
    gate.resolve(NullDialogService.confirm("Proceed?", None).wait());
    assert_eq!(*blocked_calls.lock().unwrap(), 0);
}

/// Presents `modal` through the `DialogService` trait, as view-model code
/// that is generic over its dialog service does.
fn present_through<S: DialogService, T: Clone + Send + 'static>(
    service: &S,
    modal: &ModalVm<T>,
) -> AsyncValue<T> {
    service.present(modal)
}

/// DIA-009 — VM-backed modal presentation returns the modal result
#[test]
fn modal_presentation_returns_host_result() {
    /// A host adapter whose user picks `choice` in every presented modal.
    struct ChoosingHost {
        choice: &'static str,
        presented: Mutex<usize>,
    }

    impl DialogService for ChoosingHost {
        fn pick_file_to_open(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn pick_file_to_save(
            &self,
            _filter: Option<FileFilter>,
            _title: Option<&str>,
            _suggested_name: Option<&str>,
        ) -> AsyncValue<Option<String>> {
            AsyncValue::ready(None)
        }

        fn confirm(&self, _message: &str, _title: Option<&str>) -> AsyncValue<bool> {
            AsyncValue::ready(false)
        }

        fn notify(
            &self,
            _message: &str,
            _title: Option<&str>,
            _severity: NotificationSeverity,
        ) -> AsyncValue<()> {
            AsyncValue::ready(())
        }

        fn present<T: Clone + Send + 'static>(&self, modal: &ModalVm<T>) -> AsyncValue<T> {
            *self.presented.lock().unwrap() += 1;
            // A real host maps the modal's result type to a view. This one
            // answers `&'static str` modals with its scripted choice.
            let choice = (&self.choice as &dyn std::any::Any)
                .downcast_ref::<T>()
                .cloned();
            let completion = modal.completion();
            // The user answers later, from the host's UI thread.
            let modal = modal.clone();
            std::thread::spawn(move || {
                if let Some(choice) = choice {
                    modal.dismiss(choice);
                }
            });
            completion
        }
    }

    let host = ChoosingHost {
        choice: "accepted",
        presented: Mutex::new(0),
    };
    let modal = ModalVm::new("cancel");

    let result = present_through(&host, &modal);

    assert_eq!(result.wait(), "accepted");
    assert_eq!(modal.result(), Some("accepted"));
    assert_eq!(*host.presented.lock().unwrap(), 1);

    // The provided generic method keeps the trait dyn-compatible (ADR-0210).
    let services: Vec<Box<dyn DialogService>> = vec![Box::new(host), Box::new(NullDialogService)];
    assert!(services
        .iter()
        .all(|service| !service.confirm("?", None).wait()));
}

/// DIA-010 — Null modal presentation resolves with cancellation result
#[test]
fn null_modal_presentation_uses_cancellation_result() {
    let service = NullDialogService;
    let modal = ModalVm::new("cancel");

    let result = present_through(&service, &modal);

    assert_eq!(result.wait(), "cancel");
    assert_eq!(modal.result(), Some("cancel"));
}

/// DIA-010 — Null modal presentation keeps an already-dismissed modal's result
#[test]
fn null_modal_presentation_keeps_an_earlier_result() {
    let service = NullDialogService;
    let modal = ModalVm::new("cancel");
    modal.dismiss("chosen");

    let result = present_through(&service, &modal);

    assert_eq!(result.wait(), "chosen");
    assert_eq!(modal.result(), Some("chosen"));
}

/// DIA-011 — Modal disposal completes with cancellation result
#[test]
fn modal_disposal_completes_with_cancellation_result() {
    let modal = ModalVm::new("cancel");

    modal.dispose();

    assert_eq!(modal.completion().wait(), "cancel");
    assert!(modal.is_dismissed());
}

/// DIA-012 — Modal dismissal is idempotent
#[test]
fn modal_dismissal_is_idempotent() {
    let modal = ModalVm::new("cancel");

    modal.dismiss("first");
    modal.dismiss("second");

    assert_eq!(modal.completion().wait(), "first");
    assert_eq!(modal.result(), Some("first"));
}

/// DIA-012 — Reopening a dismissed modal cannot replace its first result
#[test]
fn reopening_a_dismissed_modal_keeps_the_first_result() {
    let modal = ModalVm::new("cancel");

    modal.dismiss("first");
    modal.open();
    modal.dismiss("second");

    assert!(modal.is_dismissed());
    assert_eq!(modal.completion().wait(), "first");
    assert_eq!(modal.result(), Some("first"));
}

/// DIA-012 — A dismissed modal always reports its stored result
#[test]
fn a_dismissed_modal_always_reports_its_result() {
    for _ in 0..200 {
        let modal = ModalVm::new("cancel");
        let dismisser = {
            let modal = modal.clone();
            std::thread::spawn(move || modal.dismiss("done"))
        };
        loop {
            if modal.is_dismissed() {
                assert_eq!(modal.result(), Some("done"));
                break;
            }
            std::hint::spin_loop();
        }
        dismisser.join().unwrap();
    }
}

/// DIA-013 — Existing dialog methods remain source-compatible
#[test]
fn null_dialog_service_exposes_existing_method_names() {
    let service = NullDialogService;

    drop(service.pick_file_to_open(None, None));
    drop(service.pick_file_to_save(None, None, None));
    drop(service.confirm("Proceed?", None));
    service
        .notify("Done", None, NotificationSeverity::Info)
        .wait();
}

/// Subscribes to the dismissal signal of `modal`, which Rust spells
/// `completion().map` (ADR-0319), and records each result it delivers. The
/// returned handle completes when delivery does.
fn dismissal_signal(
    modal: &ModalVm<&'static str>,
) -> (Arc<Mutex<Vec<&'static str>>>, AsyncValue<()>) {
    let deliveries = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&deliveries);
    let signal = modal.completion().map(move |result| {
        sink.lock().unwrap().push(result);
    });
    (deliveries, signal)
}

/// DIA-014 — The dismissal signal fires inside Dismiss, once, with the result set
#[test]
fn dismissal_signal_fires_inside_dismiss_with_state_set() {
    let modal = ModalVm::new("cancel");
    // The presenter's stack lists the modal until its dismissal signal removes it.
    let stack = Arc::new(Mutex::new(vec![modal.clone()]));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber_modal = modal.clone();
    let subscriber_stack = Arc::clone(&stack);
    let subscriber_seen = Arc::clone(&seen);
    drop(modal.completion().map(move |result| {
        // Runs on this thread inside `dismiss`, after the state is set.
        subscriber_seen.lock().unwrap().push((
            result,
            subscriber_modal.is_dismissed(),
            subscriber_modal.result(),
        ));
        subscriber_stack
            .lock()
            .unwrap()
            .retain(|open| !open.is_dismissed());
    }));

    modal.dismiss("accepted");

    assert!(
        stack.lock().unwrap().is_empty(),
        "the presenter drops the modal before dismiss returns"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("accepted", true, Some("accepted"))]
    );
}

/// DIA-014 — The signal completes after its one result, and a later Dismiss or Dispose delivers nothing
#[test]
fn dismissal_signal_completes_and_later_dismiss_or_dispose_delivers_nothing() {
    let modal = ModalVm::new("cancel");
    let (deliveries, signal) = dismissal_signal(&modal);

    modal.dismiss("first");
    modal.dismiss("second");
    modal.dispose();

    assert_eq!(*deliveries.lock().unwrap(), vec!["first"]);
    assert_eq!(signal.try_get(), Some(()));
}

/// DIA-014 — Dispose on an undismissed modal delivers the cancellation result
#[test]
fn dispose_on_undismissed_modal_delivers_cancellation_result() {
    let modal = ModalVm::new("cancel");
    let (deliveries, _signal) = dismissal_signal(&modal);

    modal.dispose();

    assert_eq!(*deliveries.lock().unwrap(), vec!["cancel"]);
    assert!(modal.is_dismissed());
}

/// DIA-015 — A subscriber that joins after the dismissal receives the stored result at once, then completion
#[test]
fn late_dismissal_subscriber_receives_stored_result_then_completion() {
    let modal = ModalVm::new("cancel");
    modal.dismiss("chosen");

    let (deliveries, signal) = dismissal_signal(&modal);

    assert_eq!(*deliveries.lock().unwrap(), vec!["chosen"]);
    assert_eq!(signal.try_get(), Some(()));
}

/// DIA-015 — A failing dismissal subscriber does not stop the next one
#[test]
fn failing_dismissal_subscriber_does_not_stop_the_next_one() {
    let modal = ModalVm::new("cancel");
    let failing = modal
        .completion()
        .map(|_: &'static str| panic!("dismissal subscriber fails"));
    let (deliveries, _signal) = dismissal_signal(&modal);

    modal.dismiss("accepted");

    assert_eq!(*deliveries.lock().unwrap(), vec!["accepted"]);
    assert_eq!(modal.result(), Some("accepted"));
    assert!(matches!(failing.try_result(), Some(Err(_))));
}
