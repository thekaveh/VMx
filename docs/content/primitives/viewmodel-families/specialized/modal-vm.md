# 6.2.9.6. ModalVM

## 6.2.9.6.1. When To Use It

Use `ModalVM` when a modal interaction should be represented as a VM-backed
result that host services can present and await. It fits domain-specific modal
flows that do not belong in the fixed `PickFile*`, `Confirm`, or `Notify`
methods on `IDialogService`.

## 6.2.9.6.2. Shape And Ownership

The core contract is small:

- cancellation result
- eventual result
- dismissed flag
- awaitable completion
- idempotent dismiss and dispose

Swift exposes the contract as `ModalVM` plus the concrete `BasicModalVM<Result>`
helper; the other flavors ship `ModalVM<T>` directly.

## 6.2.9.6.3. Lifecycle And Messaging

Modal completion is single-winner and host-driven:

- `Dismiss(result)` completes the modal exactly once
- the dismissal signal fires before `Dismiss` returns; use it to remove a modal from a presenter's stack
- `Dispose()` completes it with the cancellation result, unless it is already
  dismissed
- null dialog presentation dismisses an undismissed modal with the cancellation
  result at once; an already-dismissed modal keeps its result
- awaiters never hang if the modal is disposed instead of explicitly dismissed
- when dismissal and disposal race, only the first result is accepted; Swift
  `BasicModalVM` also registers waiters atomically

Repeated disposal never replaces a prior result or resumes awaiters twice. See
the [Disposal Contract](../../disposal-contract.md).

## 6.2.9.6.4. Cross-Language Surface

| Concept          | C#             | Python          | TypeScript     | Swift                  | Rust                         |
| ---------------- | -------------- | --------------- | -------------- | ---------------------- | ---------------------------- |
| Concrete helper  | `ModalVM<T>`   | `ModalVM[T]`    | `ModalVM<T>`   | `BasicModalVM<Result>` | `ModalVm<T>`                 |
| Awaitable result | `Completion`   | `wait_result()` | `completion`   | `waitResult()`         | `completion()` → `AsyncValue` |
| Dismissal signal | `Dismissed` (`IDismissalNotifyingModalVM<T>`) | `dismissed` | `dismissed` | `dismissed` (`DismissalNotifyingModalVM`) | `completion().map(...)` |
| Dismiss method   | `Dismiss(...)` | `dismiss(...)`  | `dismiss(...)` | `dismiss(...)`         | `dismiss(...)`               |

## 6.2.9.6.5. Example

The Notes Workspace adapters mostly use the closed `Confirm` and `Notify`
dialog-service methods, but the modal primitive is the extension point behind
`IDialogService.Present(...)`.

Relevant shipped surfaces:

- C#: `VMx.Dialogs.ModalVM<T>` and `NullDialogService.Present(...)`
- Python: `vmx.dialogs.ModalVM`
- TypeScript: `src/dialogs/modalVM.ts`
- Swift: `ModalVM` protocol plus `BasicModalVM<Result>`
- Rust: `ModalVm<T>` with executor-neutral `AsyncValue<T>` completion, and
  `DialogService::present(...)`, a provided trait method that a host adapter
  overrides; it cannot be called through `dyn DialogService` (ADR-0210)

Use this primitive when you need a VM-backed modal result instead of a fixed
host dialog verb.

=== "C#"

    ```csharp
    var modal = new ModalVM<string>("cancel");
    modal.Dismiss("save");
    var result = await modal.Completion;
    ```

=== "Python"

    ```python
    modal = ModalVM[str]("cancel")
    modal.dismiss("save")
    result = await modal.wait_result()
    ```

=== "TypeScript"

    ```ts
    const modal = new ModalVM("cancel");
    modal.dismiss("save");
    const result = await modal.completion;
    ```

=== "Swift"

    ```swift
    let modal = BasicModalVM<String>(cancellationResult: "cancel")
    modal.dismiss("save")
    let result = await modal.waitResult()
    ```

=== "Rust"

    ```rust
    let modal = ModalVm::new("cancel");
    let completion = modal.completion();
    modal.dismiss("save");
    let result = completion.await;
    ```

## 6.2.9.6.6. Choosing Among Several Options

VMx ships no choice modal type
([ADR-0453](../../../../../spec/ADRs/0453-no-choice-modal-type.md)). A prompt with more than
two options is an application view-model with a `ModalVM<T>`, a list of options and one select
command:

<!-- checked-snippet: langs/typescript/tests/unit/choiceModalRecipe.test.ts#choice-modal -->

```typescript
type Choice = "save" | "discard" | "cancel";

interface PromptOption {
  readonly value: Choice;
  readonly label: string;
  readonly enabled: boolean;
}

class UnsavedChangesVM {
  readonly prompt = "Unsaved changes";
  readonly modal = new ModalVM<Choice>("cancel");
  readonly options: readonly PromptOption[];
  readonly select: RelayCommandOf<Choice>;

  constructor(options: readonly PromptOption[]) {
    this.options = options;
    this.select = RelayCommandOf.builder<Choice>()
      .predicate(
        (choice) =>
          !this.modal.isDismissed &&
          this.options.some((option) => option.value === choice && option.enabled),
      )
      .task((choice) => this.modal.dismiss(choice))
      // The host, a cancel or a disposal can also dismiss the modal.
      .triggers(this.modal.dismissed)
      .build();
  }

  dispose(): void {
    this.modal.dispose(); // Without a choice, the result is "cancel".
    this.select.dispose();
  }
}

/** Presents the prompt, and disposes the view-model after the result. */
async function askUnsavedChanges(
  vm: UnsavedChangesVM,
  dialogs: IModalDialogService,
): Promise<Choice> {
  try {
    return await dialogs.present(vm.modal); // No dialog service: vm.modal.completion
  } finally {
    vm.dispose();
  }
}
```

- Choose: call `select.execute(value)`. The first choice is the result.
- Cancel: call `modal.dismiss(modal.cancellationResult)` or dispose the view-model. A Cancel
  button calls the same `dismiss`, because `"cancel"` is not in `options`.
- `select` refuses a second choice, an unknown value and a disabled option.
- A disposal after a choice keeps the choice.
- `canExecuteChanged` fires when the modal is dismissed, by a choice or by the host, so bound
  buttons turn off.
- When the state of an option can change while the prompt is open, read that state in the
  predicate and call `select.raiseCanExecuteChanged()` after each change.
- The dialog service receives only `vm.modal`. Tell your host which view-model belongs to it, or
  show `vm` in your own view and await `vm.modal.completion`.

The other flavors use the same members and the dismissal signal of the table above. C# and Swift
map that signal to the unit type of a trigger. Rust calls `raise_can_execute_changed()` from
`completion().map(...)`.

Use `ChoiceState` (ADR-0449) for a value that the user can change again, such as a segmented
control. It has no awaited result and no cancel result.

## 6.2.9.6.7. Common Pitfalls

- Reaching for a modal VM when `Confirm`, `PickFileToOpen`, `PickFileToSave`, or
  `Notify` already matches the interaction.
- Forgetting that disposal is a completion path, not just cleanup.
- Assuming Swift's concrete helper is named exactly like the protocol. The
  helper is `BasicModalVM`.

## 6.2.9.6.8. Related Primitives

- [DiscriminatorVM](discriminator-vm.md)
- [Services, Messages & Dispatching](../../services-messages-dispatching.md)
- [ConfirmationVM](confirmation-vm.md)
