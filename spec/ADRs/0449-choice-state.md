# ADR 0449 — `ChoiceState` holds one value among N, with a select command and option rows

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 14 §5; chapter 12 §34; chapter 03 §3.6;
  `CHOICE-001`..`CHOICE-005`)
- **Related:** [ADR-0015](0015-expand-collapse-state.md),
  [ADR-0072](0072-vm-backed-modal-presentation.md),
  [ADR-0075](0075-discriminator-vm.md),
  [ADR-0159](0159-expandable-state-commands.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md),
  [ADR-0324](0324-selection-set.md), #619, #2181.

## 1. Context

A segmented control or a group of option cards shows one value among N. VMx had no state
helper for it. For each choice, an author wrote a command with a parameter, a trigger on the
whole view-model and a builder for the rows.

The existing helpers do not fit. `DiscriminatorVM` holds one active key and modal frames, and
it knows no list of values (ADR-0075). `SelectionSet` holds several selected keys (ADR-0324).
`ExpandableState` holds one Boolean, but its shape is the right model: one value, a change
stream, commands that the helper owns, and no hub publication (ADR-0015, ADR-0159).

## 2. Decision

Chapter 14 §5 adds `ChoiceState<T>` and its row type `ChoiceOption<T>` in all five flavors.
`DiscriminatorVM` does not change.

### 2.1 Shape

| Flavor     | Construction                                                                                                                       | Invalid construction             | Stream                                        | Command                             | Rows                                        |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------- | -------------------------------- | --------------------------------------------- | ----------------------------------- | ------------------------------------------- |
| C#         | `new ChoiceState<T>(values, label = null, enabled = null)` and `new ChoiceState<T>(values, initial, label = null, enabled = null)` | `ArgumentException`              | `IObservable<T> CurrentChanged`               | `RelayCommand<T> SelectCommand`     | `IReadOnlyList<ChoiceOption<T>>`, a record  |
| Python     | `ChoiceState(values, *, initial, label=None, enabled=None)`                                                                        | `ValueError`                     | `current_changed: Observable[T]`              | `select_command: RelayCommandOf[T]` | a tuple of frozen data classes              |
| TypeScript | `new ChoiceState<T>(values, { initial, label, enabled })`                                                                          | `RangeError`                     | `currentChanged: Observable<T>`               | `selectCommand: RelayCommandOf<T>`  | `readonly ChoiceOption<T>[]`, plain objects |
| Swift      | `ChoiceState(values, label:, enabled:)` and `ChoiceState(values, initial:, label:, enabled:)`                                      | throws `ChoiceStateError`        | `currentChanged: AnyPublisher<T, Never>`      | `selectCommand: RelayCommandOf<T>`  | an array of `Equatable` structs             |
| Rust       | `ChoiceState::new(values)`, then `with_initial(value)`, `with_label(f)` and `with_enabled(f)`                                      | `Err(VmxError::InvalidArgument)` | `current_changed() -> ReadOnlyValueStream<T>` | `select_command()`, a clone         | a `Vec` of `PartialEq` structs              |

The other members are `Values`, `Current`, `CanSelect(value)`, `Select(value)` and `Dispose()`,
in each flavor's naming style (ADR-0006).

1. `null`, `None`, `undefined` and `nil` can be a value. So a missing `initial` is not the
   same as such a value: C# and Swift use an overload, Python a private marker, and TypeScript
   looks for the key.
1. C# exposes the concrete `RelayCommand<T>`, not `ICommand`, because the owner calls its
   `RaiseCanExecuteChanged()`.
1. Each Rust `with_` method returns a choice of its own. It shares nothing with a clone that
   was made before.

### 2.2 Rules

Chapter 14 §5 states the rules. These points were open, or a simpler reading was wrong:

1. **Order.** A change that a subscriber makes waits until the first value has reached every
   subscriber, as in `SelectionSet`. With a plain subject, a later subscriber got the new value
   first and the old value last, and then it showed the old one.
1. **Position.** The helper stores the position of the current value, not the value. `Current`
   and every emitted value are elements of `Values`, and exactly one row is current.
1. **Equality.** C# uses `EqualityComparer<T>.Default`, Python compares as `in` does,
   TypeScript uses `Object.is`, Swift `Equatable` and Rust `PartialEq`. C# and TypeScript can
   select a NaN. In Swift and Rust a NaN is in no list, so nothing selects it. Python finds only
   the same NaN object.
1. **Disabled values.** `enabled` guards a selection only. A disabled value can be `initial`,
   and a current value that becomes disabled stays current. Its row is then current and not
   enabled.
1. **"Before" and "after".** They mean the direct neighbours of the current row, and they do
   not wrap. The study behind #2181 named these fields and did not define them.
1. **Failures.** A failing subscriber follows the stream-fed route of chapter 03 §3.6, as for
   `ExpandableState`: `Select` and the select command return normally. A failure of `enabled`
   or of the equality reaches the caller of `Select` before anything changes.
1. **Labels.** The default label is the text form of the value. Rust uses its `Debug` text, and
   the text itself for a string, so that the label of `"day"` has no quotation marks.
1. **Threads.** The Rust helper is `Send + Sync`, and its values need only `Send`. The other
   flavors use the helper from one thread.

### 2.3 Test prefix

The IDs use the new prefix `CHOICE` and not `CAP`. Catalog §1 gives a new primitive with a
chapter section its own prefix, and `ChoiceState` is no capability interface.

## 3. Consequences

- The change is additive in every flavor. No existing member, message or ID changes.
- The owner still writes one forwarder from `CurrentChanged` to its own property names, and it
  raises the command when an input of `enabled` changes.
- `SelectCommand` is a command that a library class builds for itself (ADR-0235 §2.2 rule 2).
  Swift and Rust, which track predicates, run its predicate untracked. The command joins the
  list of library commands in chapter 24 when #1580 adds that chapter.
- `current` and `options` are native nodes of the internal reactive state, as the nodes of the
  other helpers are. #2168 adds them to the table of R15.1.
- A `Dispose()` during a delivery completes the stream once. A subscriber that has not yet
  received the value in progress may miss it, as with `SelectionSet` (ADR-0324). In Rust it
  receives the value.

## 4. Rejected alternatives

- **A select command and rows on `DiscriminatorVM`.** It holds keys only, and ADR-0075 §4
  rejected a container form.
- **An N-way `Confirm`.** ADR-0072 §4 rejected it. A modal choice stays a `ModalVM`, and its
  view-model can own a `ChoiceState` (#619).
- **A modal choice type.** The plan of #619 rejects it for the same reason.
- **A list that can change.** An owner whose values change creates a new `ChoiceState`. No
  known consumer needs more.
- **Rejecting a value that does not equal itself.** It adds a construction rule for a case that
  no consumer has. Such a value is only never selectable.
