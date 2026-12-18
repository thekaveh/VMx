# 6.2.9.3. DiscriminatorVM

## 6.2.9.3.1. When To Use It

Use `DiscriminatorVM<TKey>` when one VM needs a single source of truth for an
active pane, editor mode, route, focus target, or modal precedence stack.

It is intentionally small: state coordination, not child ownership.

## 6.2.9.3.2. Shape And Ownership

`DiscriminatorVM` owns one `ActiveKey` plus an internal modal stack used by
`ModalOpen(...)` and `ModalClose()`. It does not own the panes, routes, or
modal VMs themselves. Those remain external.

Core members:

- `ActiveKey`
- `ActiveChanged`
- `ModalDepth`
- `IsActive(key)`
- `SetActiveKey(key)`
- `ModalOpen(modalKey)`
- `ModalClose()`
- `ClearModals()`

## 6.2.9.3.3. Lifecycle And Messaging

The behavior is straightforward and important:

- every non-modal active-key set abandons saved modal history
- setting the same key remains notification-free while releasing history
- setting a different key updates state and emits one change
- modal opens push the prior active key
- modal closes restore keys in LIFO order
- explicit clear releases history without changing the active key
- dispose releases history, completes the change stream, and makes later
  mutations inert

## 6.2.9.3.4. Cross-Language Surface

| Concept       | C#               | Python            | TypeScript       | Swift            | Rust                   |
| ------------- | ---------------- | ----------------- | ---------------- | ---------------- | ---------------------- |
| Active key    | `ActiveKey`      | `active_key`      | `activeKey`      | `activeKey`      | `active_key()`         |
| Change stream | `ActiveChanged`  | `active_changed`  | `activeChanged`  | `activeChanged`  | `active_key_changes()` |
| Modal depth   | `ModalDepth`     | `modal_depth`     | `modalDepth`     | `modalDepth`     | `modal_depth()`        |
| Open modal    | `ModalOpen(...)` | `modal_open(...)` | `modalOpen(...)` | `modalOpen(...)` | `modal_open(...)`      |
| Clear history | `ClearModals()`  | `clear_modals()`  | `clearModals()`  | `clearModals()`  | `clear_modals()`       |

Rust's `active_key_changes()` is a `ReadOnlyValueStream<K>` that carries each
new key. Its `active_changed()` hub still signals each change, but its messages
carry no key.

## 6.2.9.3.5. Example

The Notes Workspace editor mode is the concrete showcase feature:

- C#: [NoteFormVM.cs](../../../../../examples/csharp/avalonia/NotesShowcase/ViewModels/NoteFormVM.cs)
- Python: [note_form_vm.py](../../../../../examples/python/textual/notes_showcase/src/notes_showcase/viewmodels/note_form_vm.py)
- TypeScript: [noteFormVM.ts](../../../../../examples/typescript/react/notes-showcase/src/viewmodels/noteFormVM.ts)
- Swift: [NoteFormVM.swift](../../../../../examples/swift/notes-showcase/Sources/NotesShowcaseCore/ViewModels/NoteFormVM.swift)
- Rust: `EditorModeVm` in [viewmodels.rs](../../../../../examples/rust/tui/notes-showcase/src/viewmodels.rs)

Each editor keeps `"edit"` and `"preview"` in a `DiscriminatorVM` instead of
spreading active-mode booleans across unrelated properties.

=== "C#"

    ```csharp
    private readonly DiscriminatorVM<string> _editorMode = new("edit");
    public string EditorMode => _editorMode.ActiveKey;
    public bool IsPreviewMode => _editorMode.IsActive("preview");
    ```

=== "Python"

    ```python
    self._editor_mode: DiscriminatorVM[str] = DiscriminatorVM("edit")

    @property
    def is_preview_mode(self) -> bool:
        return self._editor_mode.is_active("preview")
    ```

=== "TypeScript"

    ```ts
    readonly #editorMode = new DiscriminatorVM<EditorMode>("edit");

    get isPreviewMode(): boolean {
      return this.#editorMode.isActive("preview");
    }
    ```

=== "Swift"

    ```swift
    private let _editorMode = DiscriminatorVM<String>(initial: "edit")

    public var isPreviewMode: Bool {
        _editorMode.isActive("preview")
    }
    ```

=== "Rust"

    ```rust
    discriminator: DiscriminatorVm::new("edit".to_string()),

    pub fn mode(&self) -> String {
        self.discriminator.active_key()
    }
    ```

## 6.2.9.3.6. Routes And Leave Guards

The host router owns history, URLs and back handling. A `DiscriminatorVM`
holds the active route key. The app's route table owns the view-models of its
routes; the discriminator owns none.

A router event calls `leaveTo`. A view-model asks for navigation with an
application request message (see
[Application Request Messages](../../services-messages-dispatching.md#6631-application-request-messages)),
and the host router handles it.

<!-- checked-snippet: langs/typescript/tests/unit/routeGuardRecipe.test.ts#route-leave-guard -->

```typescript
// The app keeps its route table. The discriminator holds the active route key.
async function leaveTo<TKey>(
  route: DiscriminatorVM<TKey>,
  next: TKey,
  form: { readonly isDirty: boolean },
  dialogs: IDialogService,
): Promise<boolean> {
  if (route.isActive(next)) return true;
  if (form.isDirty && !(await dialogs.confirm("Discard unsaved changes?"))) {
    return false; // Denied: the active key and the router stay as they are.
  }
  route.setActiveKey(next);
  return route.isActive(next); // False when the route was disposed meanwhile.
}
```

The router writes the URL only after `leaveTo` returns `true`. A denial leaves
both the key and the URL unchanged. A leave is a non-modal set, so it abandons
saved modal frames; call `modalClose()` first when they must be restored.

VMx ships no router adapter or navigation stack. The
[navigation decision](../../../../../spec/ADRs/0386-navigation-stays-an-application-concern.md)
records why.

## 6.2.9.3.7. Common Pitfalls

- Using a discriminator as a container. It coordinates keys; it does not own
  child VMs.
- Duplicating the same active-mode state in multiple booleans and then having
  to reconcile them manually. The
  [patterns catalog](../../patterns-and-anti-patterns.md#6107-a-mode-field-with-boolean-getters)
  shows the replacement.
- Forgetting that modal precedence is stack-based; nested modal restore order is
  LIFO by contract.
- Treating a non-modal set as a modal close. It deliberately abandons every
  saved frame; use `ModalClose()` when restoration is intended.

## 6.2.9.3.8. Related Primitives

- Alternatives: [`CompositeVM`](../composite-family.md) when the panes are child
  view-models with one current child; [`ModalVM`](modal-vm.md) for a modal with a
  typed result.
- [FormVM](form-vm.md)
- [ModalVM](modal-vm.md)
- [Services, Messages & Dispatching](../../services-messages-dispatching.md)
