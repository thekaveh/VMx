# 19 — `IDialogService` (host modal interactions)

A **host-side service contract for modal interactions**: file pick, confirm prompt,
and severity-tagged notify. See [ADR-0029](ADRs/0029-dialog-service-in-core.md) for
the decision rationale.

## 1. Overview

`IDialogService` provides a single, testable seam for all interactions that require
the host (OS, UI framework) to block until the user responds. It lives in core — not
in an opt-in sub-package — because the contract surface is small and
the null implementation is always needed in tests.

Contrast with `INotificationHub` (chapter 16), which shows non-modal in-app
notifications and confirmations that the user may answer later. See §5 for the
responsibility-split diagram.

## 2. Contract surface

```
IDialogService:
    PickFileToOpen(filter?, title?) -> Task<string?>
    PickFileToSave(filter?, title?, suggestedName?) -> Task<string?>
    Confirm(message, title?) -> Task<bool>
    Notify(message, title?, severity?) -> Task
    Present(modalVM) -> Task<Result>     # where supported; see §3
```

Supporting types:

```
FileFilter:
    description : string          # human-readable label (e.g., "Image files")
    extensions  : list<string>    # wildcard patterns: "*." + extension, e.g. ["*.png", "*.tar.gz"];
                                  # an empty list means no restriction, as with no filter

NotificationSeverity:
    Info | Warning | Error
```

A host adapter converts each `extensions` pattern to the form that its framework
takes. A framework that takes bare extensions gets the pattern without the leading
`*.` (ADR-0444).

### 2.1 Method semantics

- **`PickFileToOpen`** — presents a host file-open dialog. Returns the selected path
  as a string, or `null` if the user cancels or no file is chosen.
- **`PickFileToSave`** — presents a host file-save dialog. Returns the selected path,
  or `null` on cancel.
- **`Confirm`** — presents a host confirmation prompt. Returns `true` when the user
  confirms, `false` when the user cancels or dismisses.
- **`Notify`** — presents a host notification with the given severity. Returns when
  the notification is acknowledged or dismissed. Severity defaults to `Info`.
- **`Present`** — presents a VM-backed modal and returns its typed result. Host
  services can use a registry or framework-specific adapter to map the modal VM to
  a widget/window. Python and Swift put `present` on the dialog service with a
  default that dismisses the modal with its cancellation result. C# and
  TypeScript cannot add the method source-compatibly, so they expose the
  modal-capable `IModalDialogService` extension interface. C# also ships the
  `DialogServiceModalExtensions.Present` fallback helper, which delegates to
  `IModalDialogService` when the service implements it and otherwise dismisses
  with the cancellation result. TypeScript ships no fallback helper; a caller
  checks for `IModalDialogService` itself.

Rust puts `present` on the `DialogService` trait as a provided generic
method with a `where Self: Sized` bound, as Python and Swift put it on the
service. Its default dismisses the `ModalVm` with its cancellation result, and
a host adapter overrides it. Existing implementations need no `present` of
their own, and `dyn DialogService` stays usable for the other four methods.
`present` cannot be called through `dyn DialogService`, so code that presents
modals holds a concrete or generic service type (ADR-0210).

The dismissal signal of §3 adds no member to `IDialogService`. The service
surface above is unchanged, so `DIA-013` holds without change.

All five methods are `async` (return an awaitable). Callers must `await` them.
Rust maps these awaitables to the executor-neutral `AsyncValue<T>` facade. It
implements `Future` and supports blocking `wait()` for non-async hosts; a custom
dialog adapter can return a pending handle and resolve it later without choosing
Tokio, async-std, or another runtime (ADR-0106).

## 3. VM-backed modals

`Present` is the escape hatch for dialogs that do not fit the closed
file/confirm/notify set: multi-step first-run flows, crash/resume decisions,
choice prompts with more than two options, or domain-specific modal VMs.

VMx ships no choice modal type. An N-way choice is an application view-model that
holds a `ModalVM<T>` and one parameterized select command. The predicate of the
command refuses a dismissed modal and an unknown or disabled option, and its task
dismisses the modal with the chosen value. The dismissal signal triggers the
command, so a bound control follows every dismissal (ADR-0453).

A modal VM exposes:

```
ModalVM<Result>:
    cancellationResult : Result
    result             : Result?      # absent before dismissal
    isDismissed        : bool
    completion         : awaitable<Result>
    dismissed          : stream<Result>

    Dismiss(result : Result) -> void
    Dispose() -> void                 # resolves with cancellationResult
```

Rust `ModalVm::completion()` returns the same `AsyncValue<Result>` handle on
every call. Before dismissal it is pending; the first dismiss or disposal
resolves it exactly once.

`Dismiss` is idempotent: the first result wins. `Dispose` is also idempotent and
completes the modal with `cancellationResult`, so awaiters never hang. The null
dialog implementation uses the same rule: presenting an undismissed modal
through the null service dismisses it at once and resolves with
`cancellationResult`. A modal that is already dismissed keeps its result, and
the null service returns that result.

The library modal exposes a dismissal stream. It emits the accepted result once
and then completes. It emits inside `Dismiss` or `Dispose`, on the calling
thread, after `Result` and `IsDismissed` are set, after any internal lock is
released, and before the call returns. A later `Dismiss` emits nothing. A
subscriber that joins after the dismissal receives the stored result at once,
then completion. A failing subscriber follows the stream-fed route of chapter 03
§3.6, and `Dismiss` returns normally. C# exposes the stream through the
`IDismissalNotifyingModalVM<T>` extension interface and Swift through the
`DismissalNotifyingModalVM` protocol, so existing implementers stay
source-compatible. Rust exposes no separate member: a `ModalVm::completion().map`
callback meets every rule above.

## 4. `NullDialogService`

`NullDialogService` is the null-object implementation per ADR-0017. It is the default
for tests and headless environments:

| Method           | Return value | Rationale                                                  |
| ---------------- | ------------ | ---------------------------------------------------------- |
| `PickFileToOpen` | `null`       | No host available; treat as user cancel                    |
| `PickFileToSave` | `null`       | No host available; treat as user cancel                    |
| `Confirm`        | `false`      | Safest default — avoids triggering destructive ops         |
| `Notify`         | _(no-op)_    | Notifications have no side-effects in null impl            |
| `Present`        | cancellation | Safest declared result; a dismissed modal keeps its result |

## 5. `IDialogService` vs `INotificationHub`

```mermaid
graph TB
    subgraph "Host-side services"
        D["IDialogService (modal)"]
        N["INotificationHub (in-app toast, banner, or confirmation)"]
    end
    subgraph "User interaction model"
        D -->|"blocks until user responds (request/response)"| User
        N -->|"non-modal — user may respond or dismiss later"| User
    end
    User[User]
```

The rule of thumb:

- **Awaiting a decision in a host modal dialog?** Use `IDialogService`
  (`Confirm`, `PickFile*`).
- **Asking in the application's own non-modal UI, or informing without
  waiting?** Use `INotificationHub` (`Post`, or `make_confirm` for a
  confirmation gate; chapter 16 §5).
- **Both can be injected** into the same ViewModel; they are orthogonal.

See also `spec/16-notifications.md §5` for the companion distinction paragraph.

## 6. Reentrancy

Reentrancy is **implementation-defined**. A host adapter may:

- Queue reentrant calls (show one dialog at a time, queue the rest), or
- Reject reentrant calls immediately (return `null` / `false` synchronously), or
- Allow overlapping dialogs if the host supports it.

`NullDialogService` is trivially reentrant (stateless).

Conformance test `DIA-006` verifies that both queueing and rejecting implementations
conform to the contract; neither is normatively required.

## 7. Cancellation

When a pending dialog call is cancelled via a `CancellationToken` (where supported):

- The awaitable **completes** with the cancellation result (`null` for `PickFile*`,
  `false` for `Confirm`, and for `Present` the modal's `cancellationResult`: the
  implementation dismisses the modal with it, and a modal that is already dismissed
  keeps its result, §3).
- The awaitable does **not** throw `OperationCanceledException` unless the
  host adapter explicitly opts into that behavior.

This keeps callers simple: when an implementation surfaces cancellation, the
awaited `PickFile*` returns `null` and `Confirm` returns `false` on cancel
rather than requiring a try/catch.

The base `IDialogService` contract carries **no** cancellation parameter, so this
clause is **conditionally normative**: cancellation support is opt-in (an
implementation MAY add a `CancellationToken` / `AbortSignal` overload, or none at
all), but **any implementation that does surface cancellation MUST complete with
the safe default rather than throw**, unless it explicitly documents an
opt-in throwing mode. `DIA-007` verifies this conditionally — it applies only to
implementations that provide a cancellation channel and is vacuously satisfied by
implementations (such as `NullDialogService`) that do not. The non-throwing rule
is therefore not universal across all `IDialogService` implementations (some
expose no cancellation at all); it is universal *within* the set that opts into
cancellation. Making non-throwing completion an unconditional requirement of every
implementation was rejected (ADR-0051): a host with no cancellation channel has
nothing to make non-throwing.

## 8. `ConfirmationDecoratorCommand` integration

`IDialogService.Confirm` composes naturally with `ConfirmationDecoratorCommand`
(chapter 04 §8 / ADR-0012), which accepts a `Func<Task<bool>>` guard delegate:

```
// Pseudo-code (per-flavor idiomatic)
var safeDelete = deleteCommand.Confirm(() => dialogService.Confirm("Delete this item?"));
```

The fluent overload `cmd.Confirm(dialogService, prompt)` (ADR-0027 / ADR-0029) is
syntactic sugar for the above and is tested in `DIA-008`.

## 9. Conformance

Chapter 12 §26 holds the `DIA` IDs, and §30 holds the `DISP` IDs. The table
maps each ID to the rules of this chapter, and chapter 12 states the behavior
of each ID.

| IDs                  | Rules                                         |
| -------------------- | --------------------------------------------- |
| `DIA-001`..`DIA-004` | §2.1 method semantics                         |
| `DIA-005`            | §4 `NullDialogService`                        |
| `DIA-006`            | §6 reentrancy                                 |
| `DIA-007`            | §7 cancellation                               |
| `DIA-008`            | §8 `ConfirmationDecoratorCommand` integration |
| `DIA-009`..`DIA-012` | §3 VM-backed modals                           |
| `DIA-013`            | §2 contract surface                           |
| `DIA-014`..`DIA-015` | §3 dismissal signal                           |
| `DISP-004`           | §3 repeated modal disposal                    |
