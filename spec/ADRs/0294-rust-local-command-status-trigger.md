# ADR 0294 — Rust built-in commands refresh from a VM-local status trigger

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (no chapter change)
- **Related:** spec/05 §5 (built-in commands), spec/02 §2.4 (per-VM serializer), #1608, #2504. Builds on ADR-0242 (selection inputs stay on a private hub).

## 1. Context

Chapter 05 §5 requires the five built-in commands to raise `CanExecuteChanged` on each relevant `Status`
change, "via a trigger derived from `Status`". The chapter does not require a hub subscription.

The Rust flavor used one. `ComponentCommands::with_liveness` subscribed each command set to the view-model's
message hub and refreshed the commands on every `ConstructionStatusChanged` whose sender was the view-model.
Components, groups, composites, hierarchical nodes and fixed-arity aggregates all built that subscription.
The hub calls every subscriber for every message, so N view-models on one shared hub cost N handler calls per
message, and a tick that changes all N of them costs N² calls (the RTS-scale study, #2498). On this harness,
`vm.batch_set/subscribers=1` (1,000 component view-models on one hub, ten `hub.batch` transactions) measured
7,180 ns per assignment before this change and 160 ns after it.

The hub subscription also made the commands miss status changes on a null hub. `NullMessageHub::hub()` is
already disposed, so the subscription never fires, and a `reconstruct_command` on a component with a null hub
never refreshes. Inside a hub batch, delivery is deferred until the batch ends, so the commands refreshed
after the batch rather than at the status change. The C#, Python, TypeScript and Swift flavors raise from a
private status trigger fired after the hub send and the local notifications, so a batch and a null hub do
not change their commands.

Checked at develop `9fab28cb`: ADR-0009 (cross-flavor divergence catalogue), ADR-0037, ADR-0053 and
`docs/maintenance/2026-10-18-open-cross-flavor-decisions.md` record no command batch-timing or null-hub
divergence. The Rust parity ledger (`docs/maintenance/2026-07-16-rust-capability-parity.md`) records no
command subscription either. This is a Rust-only defect, not a documented divergence.

## 2. Decision

- `ComponentCore` holds a private status trigger, a `PropertyChangedStream` that is never a hub subscriber.
  `send_status` fires it with `"status"` once a status was published, after the hub send and after the local
  `status` and `is_constructed` notifications.
- `ComponentCommands::with_liveness` subscribes the five built-in commands to that trigger and drops its hub
  subscription. Each command raises `CanExecuteChanged` once per trigger.
- The trigger is disposed with the core's local property stream, on both the direct and the deferred disposal
  paths, so it never fires after disposal.
- `MessageHub::subscriber_count_for_testing` exists under the non-default `test-seams` feature only, so tests
  can check a hub's subscriber count. It is `#[doc(hidden)]` and not part of the default public API.

No spec text, conformance ID, or hub message changes. The hub messages and their order stay the same.

## 3. Consequences

- A view-model adds no hub subscriber for its built-in commands. On a shared hub, the cost of one
  notification does not grow with the number of idle view-models: `property.set/idle_components=1000` measured
  169 ns per assignment after this change, against 7,090 ns before it, and `property.set` measured 175 ns.
- Each built-in command notifies once per status change, inside a same-thread hub batch (the trigger is
  synchronous, so the notification is not deferred), and on a null hub as on a live hub. The conformance tests
  are in `langs/rust/tests/conformance/command_status_trigger.rs`.
- `send_status` also fires the trigger on a disposed hub, because it sets `published` before delivery checks
  the hub's state. Commands therefore notify there too, as in the other flavors. The null-hub test pins it.
- A handler that reads hub state during a batch now sees the batch still open when a command notifies. The
  hub's messages still arrive at the end of the batch.
- Commands are still built eagerly; #2504 will build them on first read. The tests read every command before
  they count hub subscribers, so they hold for both orders.
- No public API change. `cargo semver-checks` 0.51.0 passes on the default feature set.

## 4. Rejected alternatives

- **Keep the hub filter.** It costs N handler calls per message on a shared hub, which is the N² cost in §1.
- **One hub handler that maps each sender to its commands.** It still runs per message: every message copies
  the subscriber list and looks up the sender. The cost remains proportional to the number of messages times
  the number of subscribers.
- **Move the notification into the hub's batch-deferred delivery.** Commands would wait for the batch, and a
  null hub would still never deliver. That keeps the two defects this ADR removes.
