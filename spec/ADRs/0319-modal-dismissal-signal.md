# ADR 0319 — ModalVM: add a dismissal signal that fires inside Dismiss

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 19 §2, §3 and §9; chapter 12 `DIA-014`, `DIA-015`)
- **Extends:** [ADR-0072](0072-vm-backed-modal-presentation.md). Related:
  [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md), #1638,
  #1665, #619.

## 1. Context

ADR-0072 gives `ModalVM` a cancellation result, a result, a dismissed flag, an
awaitable completion, `Dismiss(result)` and `Dispose()`. The first result wins,
and `Dispose` dismisses with the cancellation result (chapter 19 §3). A modal
reports its dismissal only through that completion. In C#, Python, TypeScript
and Swift the completion resumes its waiters after the state is set, so a
waiter runs later: C# continuations run asynchronously, and TypeScript's run in
a later microtask.

A presenter is host code that keeps the open modals, for example a stack, and
draws them. A presenter that learns of a dismissal only through completion still
lists a dismissed modal when a view renders in the same turn. The TypeScript
reproduction in #1638 shows a completion-driven stack with length 1 until the
next microtask after `dismiss`. The vmx-react modal host (#1665) and a private
TypeScript consumer need a synchronous signal, and that consumer subclasses
`ModalVM` to get one.

Rust already has this signal. `AsyncValue::map` runs its mapper on the thread
that resolves the handle, or at once when the handle is already resolved. It
isolates a panicking mapper from the resolver. So `modal.completion().map(...)`
runs before `dismiss` returns.

Chapter 03 §3.6 sets the subscriber-failure rules of library channels, and
ADR-0191 keeps delivery going when a subscriber fails.

## 2. Decision

Each library modal class gains a one-shot dismissal stream. It emits the
accepted result once, inside `Dismiss` after the state is set, and then
completes. A subscriber that joins after the dismissal receives the stored
result at once, then completion. Chapter 19 §3 states the rules, and chapter 12
`DIA-014` and `DIA-015` test them.

- **C#:** a new extension interface `IDismissalNotifyingModalVM<T> : IModalVM<T>`
  with `IObservable<T> Dismissed`. `ModalVM<T>` implements it. `IModalVM<T>`
  gains no member.
- **Swift:** a refining protocol `DismissalNotifyingModalVM: ModalVM` with
  `dismissed: AnyPublisher<Result, Never>`. `BasicModalVM` conforms. The `ModalVM`
  protocol gains no requirement.
- **Python and TypeScript:** a `dismissed` member on `ModalVM`, an observable of
  the result.
- **Rust:** no new member. `ModalVm::completion().map(...)` is the form.

The stream replays the stored result to a late subscriber, so a presenter that
subscribes after a fast dismissal still sees it. A failing subscriber follows the
stream-fed route of chapter 03 §3.6, so `Dismiss` and `Dispose` do not throw
because of a subscriber. `IDialogService` gains no member.

Why:

- A stream is the way a presenter learns of a dismissal in the same turn, and
  the completion cannot give that. Today the only workaround is a subclass.
- Chapter 19 §2.1 already uses an extension interface where C# and TypeScript
  could not add `Present` source-compatibly. `IModalVM<T>` is in
  `PublicAPI.Shipped.txt`, and the Swift `ModalVM` protocol shipped in Swift 3.x.
- A replay stream avoids a race between a fast dismissal and a late presenter.
- Chapter 03 §3.6 keeps `Dismiss` and `Dispose` from throwing because of a
  subscriber. `Dispose` runs during teardown.

Decided in the readiness revision of 2026-12-03; the owner confirms or changes
it when reviewing the ADR in the pull request.

## 3. Consequences

- A presenter removes a dismissed modal from its stack in the same turn, with no
  subclass and no rewrite of `ModalVM`.
- Existing `IModalVM<T>` and `ModalVM` implementers stay source-compatible. Each
  flavor's public API baseline records the additions where the flavor keeps one.
- The first result still wins, `Dispose` still completes with the cancellation
  result, and the completion members do not change. `DIA-009` to `DIA-013` pass
  unchanged.
- Rust gains no surface. Its tests of `DIA-014` and `DIA-015` use
  `completion().map`.
- Swift subscribers cannot fail, so the failing-subscriber clause of `DIA-015`
  does not apply there.
- The spec version stays at 3.30.0.
- Out of scope: a modal-stack service in core, the vmx-react modal host (#1665),
  and `ChoiceVM` (#619), which can adopt the same completion rules later.

## 4. Rejected alternatives

- A required member on `IModalVM<T>` and on the Swift `ModalVM` protocol. It
  breaks every existing implementer.
- A callback or a C# event. It is a second notification idiom where VMx exposes
  streams, for example `DerivedProperty.ValueChanged` and
  `NotificationHub.Pending`.
- A hot stream without replay. A late presenter never learns of the dismissal.
- A new Rust `dismissed()` member. It duplicates `completion().map`.
- No change. Every presenter subclasses or rewrites `ModalVM`.
