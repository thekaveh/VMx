use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use vmx::{AsyncValue, Command, ModeledCrudCommands, NO_CONFIRM};

/// COMP-019 — CreateNewCommand invokes create-new action
#[test]
fn create_new_command_invokes_action() {
    let calls = Arc::new(Mutex::new(0));
    let seen = calls.clone();
    let crud = ModeledCrudCommands::<i32>::new(
        || None,
        move || *seen.lock().unwrap() += 1,
        |_| {},
        |_| {},
    );

    crud.create_new_command().execute();

    assert_eq!(*calls.lock().unwrap(), 1);
}

/// COMP-020 — UpdateCurrentCommand invokes update with current VM
#[test]
fn update_current_command_invokes_update_with_current() {
    let current = Arc::new(Mutex::new(Some(7)));
    let updated = Arc::new(Mutex::new(Vec::new()));
    let source = current.clone();
    let seen = updated.clone();
    let crud = ModeledCrudCommands::new(
        move || *source.lock().unwrap(),
        || {},
        move |item| seen.lock().unwrap().push(item),
        |_| {},
    );

    crud.update_current_command().execute();

    assert_eq!(updated.lock().unwrap().clone(), vec![7]);
}

/// COMP-021 — UpdateCurrentCommand.CanExecute false when current is null
#[test]
fn update_current_command_can_execute_false_without_current() {
    let crud = ModeledCrudCommands::<i32>::new(|| None, || {}, |_| {}, |_| {});

    assert!(!crud.update_current_command().can_execute());
}

/// COMP-022 — DeleteCurrentCommand invokes delete with current VM
#[test]
fn delete_current_command_invokes_delete_with_current() {
    let deleted = Arc::new(Mutex::new(Vec::new()));
    let seen = deleted.clone();
    let crud = ModeledCrudCommands::new(
        || Some(3),
        || {},
        |_| {},
        move |item| seen.lock().unwrap().push(item),
    );

    crud.delete_current_command().execute();

    assert_eq!(deleted.lock().unwrap().clone(), vec![3]);
}

/// COMP-023 — DeleteCurrentCommand.CanExecute false when current is null
#[test]
fn delete_current_command_can_execute_false_without_current() {
    let crud = ModeledCrudCommands::<i32>::new(|| None, || {}, |_| {}, |_| {});

    assert!(!crud.delete_current_command().can_execute());
}

/// COMP-024 — DeleteCurrentCommand confirm gate
#[test]
fn delete_current_command_confirm_gate_blocks_and_allows_delete() {
    let deleted = Arc::new(Mutex::new(Vec::new()));
    // The gate answers later, from another thread, as a dialog would.
    let answers = Arc::new(Mutex::new(vec![true, false]));
    let crud = {
        let deleted = deleted.clone();
        let answers = answers.clone();
        ModeledCrudCommands::with_options(
            || Some(2),
            || {},
            |_| {},
            move |item| deleted.lock().unwrap().push(item),
            NO_CONFIRM,
            Some(move || {
                let answer = answers.lock().unwrap().pop().expect("one answer per call");
                let decision = AsyncValue::pending();
                let resolver = decision.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(5));
                    resolver.resolve(answer);
                });
                decision
            }),
            None,
        )
    };
    let delete = crud.delete_current_command();

    let execution = delete.as_async().expect("a gated command is awaitable")();
    execution.wait().expect("the rejected execution completed");
    assert!(deleted.lock().unwrap().is_empty());

    let execution = delete.as_async().expect("a gated command is awaitable")();
    execution.wait().expect("the confirmed execution completed");
    assert_eq!(deleted.lock().unwrap().clone(), vec![2]);
}

/// Starts an approval-gated Update (`update`) or Delete (`!update`) while the
/// selection holds `1`, moves the selection to `2` while the prompt is pending,
/// approves the prompt, and returns the value the prompt named together with
/// the items the action received.
fn approve_after_selection_change(update: bool) -> (Vec<i32>, Vec<i32>) {
    let selection = Arc::new(Mutex::new(Some(1)));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let acted = Arc::new(Mutex::new(Vec::new()));
    let prompts: Arc<Mutex<Vec<AsyncValue<bool>>>> = Arc::new(Mutex::new(Vec::new()));

    let confirm = {
        let selection = selection.clone();
        let asked = asked.clone();
        let prompts = prompts.clone();
        move || {
            let named = selection
                .lock()
                .unwrap()
                .expect("a current item when the prompt opens");
            asked.lock().unwrap().push(named);
            let prompt = AsyncValue::pending();
            prompts.lock().unwrap().push(prompt.clone());
            prompt
        }
    };
    let source = selection.clone();
    let action = {
        let acted = acted.clone();
        move |item: i32| acted.lock().unwrap().push(item)
    };
    let crud = if update {
        ModeledCrudCommands::with_options(
            move || *source.lock().unwrap(),
            || {},
            action,
            |_: i32| {},
            Some(confirm),
            NO_CONFIRM,
            None,
        )
    } else {
        ModeledCrudCommands::with_options(
            move || *source.lock().unwrap(),
            || {},
            |_: i32| {},
            action,
            NO_CONFIRM,
            Some(confirm),
            None,
        )
    };
    let command = if update {
        crud.update_current_command()
    } else {
        crud.delete_current_command()
    };

    let execution = command.as_async().expect("a gated command is awaitable")();
    *selection.lock().unwrap() = Some(2);
    let prompt = prompts.lock().unwrap().pop().expect("the prompt opened");
    prompt.resolve(true);
    execution.wait().expect("the execution completed");

    let asked = asked.lock().unwrap().clone();
    let acted = acted.lock().unwrap().clone();
    (asked, acted)
}

/// COMP-056 — a selection change while the confirmation is pending skips the action
#[test]
fn update_selection_change_while_confirmation_is_pending_skips_the_action() {
    let (asked, acted) = approve_after_selection_change(true);

    assert_eq!(
        asked,
        vec![1],
        "the prompt named the item current when it opened"
    );
    assert!(
        acted.is_empty(),
        "the selection changed while the prompt was open"
    );
}

/// COMP-056 — a selection change while the confirmation is pending skips the action
#[test]
fn delete_selection_change_while_confirmation_is_pending_skips_the_action() {
    let (asked, acted) = approve_after_selection_change(false);

    assert_eq!(
        asked,
        vec![1],
        "the prompt named the item current when it opened"
    );
    assert!(
        acted.is_empty(),
        "the selection changed while the prompt was open"
    );
}
