# ADR 0264 — Nested structural calls during container publication

- **Status:** Accepted
- **Date:** 2026-12-02
- **Spec version:** 3.30.0 (chapter 06 §4.2; chapter 07 §1.1)
- **Related:** [ADR-0118](0118-isolate-container-membership-transactions.md),
  [ADR-0142](0142-vm-collections-publish-collection-changes-on-the-hub.md),
  [ADR-0173](0173-selection-commits-without-a-membership-transaction.md),
  [ADR-0187](0187-membership-changes-never-wait-for-another-thread.md), #1915.

## 1. Context

A `CompositeVM` or `GroupVM` publishes each committed structural change in two
steps. Its local `CollectionChanged` subscribers run first, and then one
`CollectionChangedMessage` is sent to its hub (ADR-0142, rules 1 and 2). A local
subscriber can call a structural mutator on the same container while that
publication is still running. Whether that nested call is accepted depends on
whether the outer mutator still holds the container's membership transaction.

Several mutators do not hold it. The nested change is then applied, and its hub
message is sent before the outer message. Traced at `origin/develop` 718aa41a
for `GroupVM.removeAt` in TypeScript:

- `removeAt` calls `requireAdmission()`, which refuses only while a disposal is
  pending or a transaction is already open. It does not open one.
- It splices the list and then calls `_emitCollectionChanged`. The shared
  `deliverCollectionChanged` in `langs/typescript/src/components/vmContainer.ts`
  calls `subject.next(event)` first, so local subscribers run, and only then
  `container.hub.send(...)`.
- A subscriber that calls `remove(W)` runs the same path inside that `next` call,
  so the nested hub message is sent first.

Python (`deliver_collection_changed`) and C# (`ContainerMembership.DeliverCollectionChanged`)
use the same order. The ticket reports the resulting hub order from a local
TypeScript and Python run at `df169610`. This ADR re-traced the sources at
`origin/develop` and did not run them again.

### 1.1 Current state, by mutator

The lines below cover the mutators this ADR traced. The sources are under
`langs/typescript/src/groups/groupVM.ts`, `langs/typescript/src/composites/compositeVMBase.ts`,
`langs/python/src/vmx/groups/group_vm.py`, `langs/python/src/vmx/composites/composite_vm.py`,
`langs/csharp/src/VMx/Groups/GroupVMBase.cs`, `langs/csharp/src/VMx/Composites/CompositeVMBase.cs`,
`langs/swift/Sources/VMx/Groups/GroupVM.swift`, `langs/swift/Sources/VMx/Composites/CompositeVM.swift`,
`langs/rust/src/groups.rs`.

- Holds the transaction through publication: group `add`, `insert` and index
  replacement in TypeScript, Python and C#. Composite `add`, `insert`, `remove`,
  `removeAt` and `clear` in TypeScript, Python and C#, and index replacement in
  TypeScript. The ticket's table reports the same for the other lines, which this
  ADR did not trace. The composite `removeAt` is the pattern for the rest.
- Does not open it, so a nested call is accepted: group `remove`, `removeAt`,
  `clear` and `move` in TypeScript, Python and C#. Composite `move` in TypeScript,
  Python and C#. In Swift, group and composite `move`.
- Holds it: Swift group `remove`, `removeAt` and `clear`, and Swift composite
  `remove`, `removeAt` and `clear`. Rust group `remove_at`, `move_item` and `clear`
  (traced).
- Not traced: the Rust composite mutators, the C# and Swift composite mutators
  other than the ones named above, and the batch-exit path in C#, Swift and Rust
  (section 5).

### 1.2 Spec position

- Chapter 06 §4.2 keeps the destination and any staged old parent "under an
  exclusive membership transaction through hooks and commit or rollback". It then
  says a concurrent flavor "MAY retain a logical structural transaction without
  its mutex during publication". Holding through publication is optional today.
- The membership-change list in chapter 06 §4.2 and in ADR-0187 §2.2 rule 1 omits
  `Move`. Chapter 07 §1.1 applies the same list to groups.
- ADR-0118 ends the transaction at "commit or rollback" and says nothing about
  publication.
- ADR-0187 §2.3 says "A transaction runs consumer code: attachment and construct
  hooks, and its `CollectionChanged` publication". It also says "`Remove`,
  `RemoveAt` and `Clear` open the same exclusive transaction". The group
  `remove`, `removeAt` and `clear` paths above do not do that, so the accepted
  text and the code disagree for those mutators.
- ADR-0142 rule 2 orders local before hub, and its Decision 1 requires that "the
  hub sees the same sequence the local stream sees". Chapter 03 §3.2 requires
  send order per producer. The defect here is in when a container sends. The hub
  itself is correct.
- Chapter 21 §2.13 and §4.2 relax the global order of nested events, but only for
  the keyed collection and the dictionary key views. Chapter 21 §2.5 requires local
  before hub for each mutation.
- `COMP-048` and `GRP-016` cover calls from another thread while a transaction is
  open inside an attachment or construct hook. Neither covers a nested call from a
  publication. The ticket's Evidence notes that no hub test makes a nested
  structural call.

## 2. Options

### 2.1 Option A: refuse a nested structural call during publication

Every structural mutator of `GroupVM` and `CompositeVM` opens the container's
membership transaction before its first change and ends it after its last
publication step, in every flavor. A structural call on the same container that
is made during that publication fails before it changes anything, with the
flavor's "membership transaction in progress" error (ADR-0187 §2.2 rule 4).
Calls on other containers, and selection (chapter 06 §4.3), are unaffected.

- The hub order equals the commit order of every accepted call, so no replay rule
  is needed.
- The code change repeats the shape of composite `removeAt` (open, publish, end).
  Rust already has it.
- Spec changes: chapter 06 §4.2 makes the publication-time hold a rule for every
  flavor instead of a `MAY`. The membership list adds `Move`, and chapter 07 §1.1
  follows. ADR-0118 is amended, because its interval ends at commit. ADR-0187 is
  extended with `Move`.
- Consumer effect: a subscriber that changes its own container during that
  publication gets the refusal error. Such code must defer the change until the
  outer call returns.
- Cross-thread effect: while a container publishes, a structural call from another
  thread fails at once (ADR-0187 §2.2 rule 2). Group `remove`, `removeAt`, `clear`
  and `move` from another thread succeed today, because the gate is released
  before publication. Composite `add` already refuses in this window. The ticket's
  out-of-scope note covers changes from another thread, so the maintainer must
  accept this effect explicitly.
- Disposal requested from a subscriber is deferred until the transaction ends. Chapter
  06 already says that a disposal requested from a current-change callback starts
  "after the publication and any open membership transaction end".

### 2.2 Option B: allow nested calls and define a replayable hub order

A nested structural call succeeds, and the hub receives every committed change in
commit order. No flavor does this today, so B needs new machinery in each flavor.
There are two routes:

- A per-container publication queue. The outer change's hub message is queued at
  commit, and the nested change's message is queued after it. The queue drains in
  order after the outer local delivery.
- The hub transaction of chapter 03 §3.3. It is a hub-wide FIFO, so it would also
  defer the messages of other senders on the same hub.

Either route amends ADR-0142 rule 2. The local stream changes as well. In
TypeScript, `Subject.next` fans out synchronously, so a later local subscriber
receives the nested event before the outer one (inferred from the code, not run;
the same fan-out is inferred for the other flavors). B therefore needs the local
order relaxation that chapter 21 §2.13 gives the keyed collection, and not only a
hub rule.

- Every composite path that refuses a nested call today would accept it: TypeScript,
  Python, C# and Swift composites, and the Rust group and composite mutators that
  hold the transaction through publication.
- B contradicts ADR-0187 §2.3, which says removal opens the transaction and the
  transaction covers publication. ADR-0187 would need to be amended.
- New conformance IDs would need to define the replay order, and each flavor's
  tests would need to check it.

## 3. Recommendation

Recommend Option A. The cross-flavor-uniform rule and the ticket's criteria both
point to it:

1. One rule for every flavor. Rust's traced group mutators, the composite paths in
   TypeScript, Python and C#, and Swift's group and composite `remove`, `removeAt`
   and `clear` already refuse a nested call during publication. Option A adds that refusal to the
   remaining group and composite `move` paths. Option B would change every flavor's
   composite and Rust paths, and add a queue to each.
1. It matches the accepted text. ADR-0187 §2.3 already says removal opens the
   exclusive transaction and that the transaction covers publication. Option A
   brings the code to that text. Option B contradicts it.
1. It is the smaller change to check. Option A repeats the open, publish, end shape
   that composites already use, and its refusal reuses the error that each flavor
   already defines (ADR-0187 §2.2 rule 4). Option B needs a new replay order in the
   spec and in every flavor's tests.
1. It fails loudly. Under Option A the caller sees a refusal. Today a nested call
   succeeds, the hub mirror is wrong, and nothing signals it.

The costs in section 2.1 are real. A subscriber that changes its own container
must defer the change, and cross-thread calls fail during publication for the
group paths listed above. The maintainer must accept both, or choose Option B.

## 4. Decision status

**Decision: Option A.** The owner chose the recommended option on 2026-12-04
under the standing instruction to proceed as recommended. A structural mutator
holds the container's membership transaction through its publication, so a
nested call on the same container fails before it mutates anything. A subscriber
that changes its own container during publication defers that change, and
cross-thread structural calls fail during publication for the group paths listed
in section 2. Ticket #1915 stays open until the implementation pull request
lands.

Relationship: Option A amends ADR-0118 and extends ADR-0187. The affected ADRs
and their registry `Status` cells carry the back-links. The chapter edits,
conformance IDs and tests follow in the implementation pull request.

**Gap decision (2026-12-05).** The batch-exit gap of section 5 is decided in ADR-0266: the outermost batch completion holds the membership transaction, and a `Reset` that finds a transaction open waits for it to end.

## 5. Gaps that the chosen option must close

- Batch-exit Reset. TypeScript (`ContainerBatch.exit` in `vmContainer.ts`) and
  Python (`exit_batch` in `_container_helpers.py`) deliver a batch's `Reset` with no
  transaction open. A nested structural call from a subscriber of that `Reset` has
  the same inversion. The ticket's table does not list this path. Under Option A,
  the outermost batch exit must hold the transaction too. The decision must also
  say what happens when a transaction is already open at exit. The simplest rule is
  to defer the `Reset` until that transaction ends, as disposal is deferred.
- Flavors not traced. The Rust composite mutators, the C# and Swift composite
  mutators other than those named, and the batch-exit path in C#, Swift and Rust
  have not been traced. The implementation must trace them before it claims that
  every mutator is covered.
