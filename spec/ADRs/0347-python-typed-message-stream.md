# ADR 0347 — Python typed stream of one message class

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (chapter 03 §7.5, Python flavor only)
- **Related:** [ADR-0032](0032-property-value-changed-messages.md) (informative helpers), [ADR-0094](0094-typescript-raw-message-predicates.md) (no new RxJS operators), [ADR-0237](0237-construct-scoped-reactions.md) (no subscription member), #1582.

## 1. Context

A subscriber to one application message class writes an `isinstance` test in
every handler. At `fed196ea` the aws-tui application made 24 raw
`hub.messages.subscribe` calls and wrote 35 `isinstance` tests over 12
application message classes.

reactivex has no `of_type` operator. Its `filter` keeps the source element type,
so `hub.messages.pipe(ops.filter(...))` stays `Observable[Message]`, and a handler
typed with the message class fails `mypy --strict` without a `cast`. The locked
reactivex 5.1.0 types `filter` as `Predicate[_T] -> Observable[_T]`.

The other flavors already narrow the stream with their own idiom (spec 03 §7.5),
so the gap is Python's alone.

## 2. Decision

1. Add `messages_of(hub, message_type)` to `vmx.messages` and `vmx`. It returns
   the hub's `messages` stream filtered to the instances of `message_type`,
   including subclasses, typed as `Observable[message_type]`. The `cast` lives
   inside the helper, so a handler needs none.
1. The helper is informative (ADR-0032). It adds no conformance ID. The hub's
   `messages` stream stays the tested contract, and no message semantics,
   delivery, ordering or lifecycle change.
1. The helper is Python only. The other flavors keep their idioms: C#
   `OfType<T>()`, TypeScript a type guard in RxJS `filter`, Swift
   `compactMap { $0 as? T }`. Spec 03 §7.5 records the table. ADR-0094 §4 and
   spec 03 §7.3 say that type ergonomics create no requirement for other flavors.
1. The helper adds no subscription member. A view-model passes the subscription
   to `_own`, as ADR-0237 §2.4 rule 4 requires.

## 3. Consequences

- A host subscribes to one application message class and its handler is typed
  with that class, with no `isinstance` test and no `cast`.
- The Python API baseline gains one function in `vmx.messages` and one in `vmx`.
- The helper is hot, as `hub.messages` is: a subscriber sees only the messages
  sent after it subscribes.
- Rust application messages carry no payload (#673), so the Rust form is not
  defined.

## 4. Rejected alternatives

- **A TypeScript `messagesOf(hub, Ctor)` or a Swift `messages(of:)`.** The
  other flavors narrow with their own idiom, and ADR-0094 §4 rejected new
  cross-flavor helpers for type ergonomics.
- **A `TypeGuard` predicate passed to `filter`.** The type of the stream does
  not narrow, so the handler still needs a `cast`.
- **A base-class method that subscribes and owns the subscription.** ADR-0237
  §2.4 rule 4 adds no subscription member; the view-model owns the subscription
  with `_own`.
