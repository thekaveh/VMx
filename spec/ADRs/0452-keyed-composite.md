# ADR 0452 — `KeyedCompositeVM` opens one child per key

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 06 §1, §10 and §11; chapter 12 §1 and §35; `KEYED-001`..`KEYED-005`)
- **Extends:** [ADR-0107](0107-atomic-container-ownership-transfer.md)
- **Related:** [ADR-0075](0075-discriminator-vm.md),
  [ADR-0084](0084-cross-cutting-disposal-invariant.md),
  [ADR-0097](0097-keyed-serviced-observable-collection.md),
  [ADR-0158](0158-current-selector-runs-on-every-construct.md),
  [ADR-0224](0224-failed-population-disposes-unowned-candidates.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  [ADR-0237](0237-construct-scoped-reactions.md),
  [ADR-0285](0285-disposed-containers-refuse-membership-changes.md),
  [ADR-0451](0451-keyed-reconcile-for-vm-collections.md), #618, #392, #593, #1616, #2177,
  §1.8.7 and question 7 of the
  [upstream-candidates plan](../proposals/2026-10-20-upstream-candidates-plan.md).

## 1. Context

A screen often has one view-model per key: a tab, a mode or a selected kind. It keeps the
child of the same key, creates one for a new key, and ends or keeps the old one. VMx had no
type for this, and `DiscriminatorVM` holds keys only (ADR-0075).

Three consumers wrote the container by hand, two of them in 112 and 114 lines (#618). Two
construct the new child first, so that a failed construct does not empty the screen. One
disposed its pages from `Constructed`. Their destruct hook then never ran, and two pages
leaked 5 and 10 hub subscriptions on each visit (ADR-0237 §1.2).

## 2. Decision

Every flavor adds `KeyedCompositeVM<TKey, VM>`, a composite with `Open(key, create)`,
`TryGet(key)`, `ActiveKey` and `Close(key)`. Its retention is `DisposeInactive`, the default,
or `RetainAll`. Chapter 06 §10 states the names of each flavor and the ten rules. In short:

1. One `Open` or `Close` of a container runs at a time.
1. `Open` of a key that has a child makes it current.
1. For a new key, `Open` creates, adds, constructs and selects the child. A failure keeps the
   previous child.
1. Under `DisposeInactive`, the child that was active before then leaves: removed, destructed
   when it is `Constructed`, and disposed.
1. Under `RetainAll`, nothing leaves.
1. `Close` ends the child of a key.
1. A child that leaves through another operation loses its key and is not disposed.
1. A construct selects the last active key again.
1. After disposal, no child has a key.
1. No message is added.

### 2.1 Points that needed a decision

1. **When a child gets its key.** The add admits the child and gives it the key in one step.
   A subscriber of the add can then find the child by its key. It can also select the child,
   and `ActiveKey` is right in the `Current` message of that selection.
1. **Where a child loses its key.** Each operation that takes a child out drops the key where
   the change commits. So no operation of a composite needs a refusal, and a rolled-back
   transfer keeps the key. The composite base of each flavor gets three internal hooks for
   this, and no public member.
1. **Who gets the key.** Only the add of the running `Open` assigns it, and only once. When a
   callback removes the new child and adds it again, the child comes back without a key, as
   after any other `Add`.
1. **Which child leaves.** It is the active child that rule 8 remembers, not the `Current` that
   `Open` finds. A destruct clears `Current` but does not end the active key. So an `Open`
   while the container is `Destructed` ends the child that was active before. The leave also
   follows an `Open` of an existing key, because that `Open` replaces the active child too.
   The child stays when a callback made it current again, such as a guard that goes back.
1. **Whose removal it is.** `Open` and `Close` end a child only when their own removal took it
   out. The removal reports that itself. A lost key is no proof, because another thread can
   have removed the child, and then rule 7 keeps it alive.
1. **A key that is lost after the lookup.** `Open` and `Close` find a child by its key and change
   it in a later step. Another thread can remove the child in between and add it again without
   a key. So the step that commits the change checks the key again. `Close` then returns false.
   `Open` goes on as for a key without a child, as if the removal had come first. This needs no
   new error. TypeScript needs no check, because no user code runs between the two steps.
1. **A refused child.** `Open` disposes a new child that the add refused, but only when nobody
   owns it, by the rule of ADR-0224. The keyed reconcile leaves such a child to its caller
   (ADR-0451 §2.1). `Open` differs because `create` builds the child of this key, and the
   consumers that construct first dispose a candidate that they reject.
1. **A refused selection.** The setter refuses a child that is `Disposed`, and any child once
   the disposal of the container is pending. The add has committed by then, so the child
   leaves again. When a callback of the add had already made it current, the switch has
   happened. The previous child then leaves instead, and `Open` raises the refusal.
1. **Failures after the add.** The switch completes, and then `Open` raises the first failure.
   Stopping halfway would leave the previous child alive and inactive.
1. **A child that disposed itself.** It stays a member and keeps its key, as in a reconcile
   (ADR-0451). `Open` of its key then raises the refusal of the setter. A silent replacement
   would hide that a child ended early. When it was `Current`, its disposal cleared `Current`,
   and rule 8 forgets it. An `Open` of another key then does not remove it. While the container
   is `Destructed`, there is no `Current` to clear, so the child stays the remembered one, and
   the next `Open` of another key removes it under `DisposeInactive`.
1. **The remembered key.** The recipe of ADR-0158 also restores a selection that the user
   cleared. This container forgets the key then, because it can tell that clear from the
   clear of a destruct.
1. **Disposal.** `Open` needs no check of its own. The add refuses, and rule 3 disposes the new
   child.
1. **Registered reactive state.** `Open` and `Close` are refused inside an evaluation frame
   before `create` runs, and they run untracked. `ActiveKey` reads the native node of
   `Current`, and `TryGet` the node of the membership. A construct hook can read that node
   between the change of the children and the change of the key. In C#, Python and Swift, the
   node therefore commits again where a key is assigned or dropped. In TypeScript and Rust,
   it commits only after the key changed. No message is added.

### 2.2 Differences between the flavors

1. **C#.** `ActiveKey` of a value-type key returns the default value when no key is active, so
   `TryGetActiveKey` exists beside it. The class is sealed, as `CompositeVM<VM>` is.
1. **Swift.** `close(_:)` throws, because rule 1 and a failed destruct need a channel. The
   re-entrant error is the new `KeyedCompositeError.operationInProgress`.
1. **Rust.** The type wraps a `CompositeVm`, as the modeled composite does. `create` returns a
   `VmxResult`, as in `reconcile`. The lookup is `get_by_key`, because `get` reads by index
   (ADR-0097). `as_composite()` returns the wrapped composite. The keys follow the changes
   made there, and `open` selects synchronously whatever its selection mode is. The
   retention is a required argument, because Rust has no default arguments. The key type is
   also `Sync`: the code of a key (`Hash`, `Eq`, `Clone` and `Drop`) runs on a shared handle
   outside every lock, so it may call the container.

### 2.3 Test prefix

The IDs use the new prefix `KEYED`, because catalog §1 gives a new primitive with a chapter
section its own prefix. The plan asked for this too.

## 3. Consequences

- The change is additive in every flavor. No existing member, message or ID changes.
- Both children exist for a moment during a switch. A page that holds an exclusive resource
  must release it before the next one opens, for example with `Close`.
- `Open` waits for no background hook. The disposal can supersede the destruct hook of a
  background child that has not started (chapter 02 §2.4). #1616 is about an awaited drain.
- `create` must not return a view-model that lives elsewhere without an owner. `Open` disposes
  it when the add refuses it.
- An inactive child can stay under `DisposeInactive` after a selection or a clear through the
  setter. A host that changes `Current` only through `Open` sees one only when the container
  refuses the removal, or after an `Open` while the container is `Destructing`.

## 4. Rejected alternatives

- **A slot type that is not a composite.** It needs a second set of ownership and rollback
  rules.
- **Dispose the old child first.** A failed construct then empties the container.
- **A `DestructInactive` policy.** Destructed children that stay need an activation rule, and
  no consumer asked for one. The held revision of #392 gives a recipe instead of a lease.
- **Refuse children without a key in `Add`.** It needs a public hook in the composite base and
  breaks code that takes any composite.
- **Dispose an inactive child when the setter selects another one.** A selection would then
  end a view-model that the caller may still hold, on every selection path.
- **A stack policy.** No consumer asked for it.
