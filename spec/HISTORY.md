# Spec release history

This file records how each spec release changed the chapters and the
conformance catalog. [`README.md`](README.md) lists the current chapters. The
ADRs in [`ADRs/`](ADRs/README.md) hold the rationale for each change.

## 1. v1.0.0 to v2.1.0 releases

### 1.1 v1.0.0

v1.0.0 is the first spec release. It holds chapters `00-overview.md` to
`12-conformance.md` and 68 conformance IDs: `LIFE-001..013`, `HUB-001..007`,
`PROP-001..004`, `CMD-001..007`, `CVM-001..006`, `COMP-001..011`,
`GRP-001..004`, `AGG-001..005`, `FWD-001..003`, `BLD-001..004` and
`THR-001..004`.

See ADR-0001 through ADR-0007.

### 1.2 v1.0.0 → v2.0.0 changes

v2.0.0 adds chapters `13-tree-utilities.md`, `14-capabilities.md`,
`15-derived-properties.md`, `16-notifications.md` and `17-localization.md`. Its
84 new conformance IDs bring the catalog to 152: `COMP-012..024`,
`GRP-005..010`, `UTIL-001..003`, `CAP-001..020`, `NULL-001..003`,
`LOC-001..003`, `EXP-001..005`, `NOTIF-001..010`, `CMDD-001..009` and
`DPROP-001..012`.

See ADR-0008 through ADR-0019. ADR-0008 and ADR-0009 carry the label 1.1.0, a
version with no tag.

### 1.3 v2.0.0 → v2.1.0 changes

v2.1.0 adds chapters `18-hierarchical-vm.md`, `19-dialogs.md`, `20-form-vm.md`
and `21-collections.md`. Its 67 new conformance IDs bring the catalog to 219:
`CMD-008..011`, `CAP-021..022`, `NOTIF-011..016`, `COL-001..023`,
`HIER-001..014`, `DIA-001..008` and `FORM-001..010`.

It also extends these chapters:

- `03-messages.md` — §7 Convenience helpers (ADR-0032, informative):
  `PropertyValueChangedMessagesFor` batch publisher.
- `04-commands.md` — §9 "Fluent composition" (ADR-0027): four fluent extension
  methods (`Confirm`, `PrecedeWith`, `SucceedWith`, `WrapWith`) over `ICommand`.
- `14-capabilities.md` — §2.6 `IFilterable<TItem>` (ADR-0022, CAP-021) and §2.10
  `IPageable` (ADR-0023, CAP-022).
- `15-derived-properties.md` — §8 Recipe for avoiding double-subscription on
  lazy initialization.
- `16-notifications.md` — §6–§7 render-side VMs `NotificationVM` and
  `ConfirmationVM` (ADR-0031, NOTIF-011..016) with auto-dismiss lifecycle.

See ADR-0020 through ADR-0033.

## 2. v2.1.x → v2.2.0 changes

v2.2.0 is a minor, non-breaking spec bump motivated by the
[Notes Workspace flagship example portfolio](proposals/2026-05-29-notes-showcase-scenario.md)
(see also `examples/notes-showcase-parity.md`). All v2.1.x consumers continue
to work unchanged.

- **ADR-0034** — extends `AggregateVM` arity to 6. Supersedes ADR-0007 §4's
  "future major" stance on grounds of additivity.
- `08-aggregate-vm.md` — now covers arities 1–6 (was 1–5); adds the arity-6
  row to the members table and extends builder semantics.
- `12-conformance.md` — adds `AGG-006` (arity-6 construction / destruction
  ordering); catalog total goes from 219 to 220.

## 3. v2.2.x → v2.3.0 changes

v2.3.0 is a minor, non-breaking spec bump motivated by a comprehensive
builder-pattern audit (see ADR-0035). All v2.2.x consumers continue to work
unchanged; the one behaviour change (C# / Python `CompositeVMBuilder` and
`GroupVMBuilder` now validate `Children` at `Build()`) brings those flavors
into compliance with the existing spec §3 contract and matches TypeScript's
existing behaviour.

- **ADR-0035** — builder pattern audit follow-through: `FormVMBuilder<TM>`
  and `HierarchicalVMBuilder<TModel, TVM>` added across the three v2.3
  flavors (C# / Python / TypeScript — pre-Swift; both are deferred in the
  v2.4 Swift skeleton, see `langs/swift/README.md` §5);
  Children validation for `CompositeVMBuilder` / `GroupVMBuilder` aligned
  with spec; Python + TS gain `with_null_services()` / `withNullServices()`
  Wither parity with C#; Python gains typed-arity
  `DerivedProperty.from_one..from_five` factories.
- `10-builders.md` — §3 table gains rows for `HierarchicalVM<M, VM>` and
  `FormVM<TM>` with required-field contracts; §2 documents `BLD-005`
  additive-retention invariant.
- `12-conformance.md` — adds `BLD-005` (additive setter retention),
  `FORM-011..013` (FormVM builder validate / repeat / defaults), and
  `HIER-015..017` (HierarchicalVM builder validate / repeat / defaults);
  catalog total goes from 220 to 227.

## 4. v2.3.x → v2.4.0 changes

v2.4.0 is a minor, non-breaking spec bump that coordinates a publication-readiness pass, a Swift flavor skeleton, an example-app theming scenario contract, and example-app edge-case coverage backfill (see ADR-0036). All v2.3.x consumers continue to work unchanged.

- **ADR-0036** — umbrella for the v2.4.0 release: (a) C# / Python / TS
  publication-readiness (TS npm rename `vmx` → `@thekaveh/vmx` because the
  unscoped name was unavailable; CI workflow polish); (b) Swift flavor
  skeleton at `langs/swift/` covering LIFE / CVM / COMP / GRP / AGG / CMD /
  BLD subsets; (c) Theme as a VM concern — a scenario contract for
  example-app theming wiring `ComponentVM` + `DerivedProperty` +
  `RelayCommand` + `MessageHub` into a `ThemeVM` (no new core types); (d)
  test-coverage backfill (C# Forwarding decorators, Python aggregates,
  edge cases across the three flagship Notes-Showcase apps).
- `12-conformance.md` — adds the `THEME-NNN` family with five scenarios
  (`THEME-001..005`) under §28 (now §29); catalog total goes from 227 to 232. The
  ThemeVM contract proper lives in `proposals/2026-06-02-theme-vm-scenario.md`.
- Chapter count stays at 22 (no new chapters); the ThemeVM contract is a
  scenario proposal, not a new chapter.

## 5. v2.4.x → v2.5.0 changes

v2.5.0 is a minor, non-breaking maintenance bump (see ADR-0037). All
v2.4.x consumers continue to work unchanged.

- **ADR-0037** — maintenance clarifications and additions: hub
  `PropertyName` casing follows the flavor idiom (ch03 §2.1); `Clear()`
  emits `Count` after `Reset` (ch21 §3.3); `ReparentChild` rejects
  self/ancestor cycles (ch18 §5, **HIER-018**); `NotificationHub` dispose
  semantics are normative (ch16 §9, **NOTIF-017**); the Swift lifecycle
  trap is a documented divergence (ch02 §2); the Swift conformance subset
  is recounted 53 → 39 (corrects ADR-0036 §2.E); fixture-prose and
  `NULL-*` listing corrections (ch15 §7, ch03 §8, ch11 §6).
- **ADR-0038** — spec-accuracy corrections (ch. 14 / 16 / 20 / 21) and the
  FormVM approve/deny round-trip clarification (ch20, **FORM-014**).
- `12-conformance.md` — adds `HIER-018` + `NOTIF-017` (ADR-0037) and
  `FORM-014` (ADR-0038); catalog total goes from 232 to 235 (230 library +
  5 THEME scenario IDs).
- Chapter count stays at 22.

## 6. v2.5.x → v2.6.0 changes

v2.6.0 is a minor, non-breaking maintenance bump from the absorption-audit
follow-up (see ADRs 0039 / 0040 / 0041 / 0042 and
`proposals/2026-06-13-vmx-absorption-audit-followup.md`). All v2.5.x
consumers continue to work unchanged.

- **ADR-0039** — `INotifyPropertyChanging` not supported (teaching note;
  no code change).
- **ADR-0040** — `IProperty<T>` reactive backing-field not adopted
  (teaching note; no code change).
- **ADR-0041** — Single disposable lifecycle, no two-tier bags (teaching
  note; no code change).
- **ADR-0042** — `CompositeVMBuilder.Current(selector)` +
  `OnCurrentChanged(callback)` declarative selection hooks on the
  composite builders (behavior change, additive). Implemented across C# /
  Python / TypeScript on both modeled and non-modeled builders; Swift
  ships on the non-modeled builder (modeled composite is outside Swift's
  documented subset).
- **ADR-0044** — v2.6 spec-accuracy clarifications for the chapter 02 hooks
  and the chapter 15 distinct-until-changed rule.
- `06-composite-vm.md` — §3.2 documents the builder selection hooks.
- `12-conformance.md` — adds `COMP-025` (`current(selector)` invariants)
  and `COMP-026` (`onCurrentChanged(callback)` invariants); catalog total
  goes from 235 to 237 (232 library + 5 THEME scenario IDs).
- Chapter count stays at 22.

## 7. v2.6.x → v3.0.0 changes

v3.0.0 was a **breaking** major bump: the framework overhaul hardened the
lifecycle/dispose concurrency path and reconciled the spec with it (see ADR-0047
and `docs/audit/2026-06-27-vmx-merged-critique.md`). For that release,
`spec/VERSION` was `3.0.0` and every active flavor bumped to `3.0.0` in lockstep
(per the README §6.1 SemVer policy: a spec major triggers a major in every
flavor). The entries below describe the spec-level changes; the per-flavor
public-surface breaks are catalogued in ADRs 0052/0053/0054 and each flavor's
`CHANGELOG.md`.

- **ADR-0047** — v3 lifecycle/threading semantics: status transitions are atomic
  and dispose-safe behind a per-VM guard (`02 §2.4`); background lifecycle
  completions marshal their terminal emission onto `IDispatcher.Foreground`
  (`11 §3/§4`); the `LIFE-008` enforcement primitive is named; a post-dispose
  `IsCurrent` change is a silent no-op (`02` invariant 3); and a throwing
  `OnConstruct`/`OnDestruct` hook rolls `Status` back to the prior settled state
  (`02 §2.5`, the new **`LIFE-014`**).

- `02-lifecycle.md` and `11-threading.md` are revised accordingly.

- `12-conformance.md` — adds `LIFE-014` (transactional hook-failure rollback);
  catalog total goes from 237 to 238 (233 library + 5 THEME scenario IDs).

- Chapter count stays at 22.

- **ADR-0048** — v3 FormVM semantics: `IsDirty` uses an injectable structural
  equality (TypeScript default is a deep-equal, not `JSON.stringify`; C#/Python
  use the model's own value equality); the default snapshot is a deep value-copy
  (`System.Text.Json` round-trip / `copy.deepcopy` / `structuredClone`) with the
  snapshotter still injectable; `ApproveCommand.Execute()` is fire-and-forget and
  surfaces persister failures on a new `ApproveErrors` observable instead of
  swallowing them; and `OnApproved` is pinned to the persisted value across flavors
  (`20 §2/§3/§4/§7/§9`).

- `20-form-vm.md` is revised accordingly.

- `12-conformance.md` — adds `FORM-015` (approve command-path error channel);
  catalog total goes from 238 to 239 (234 library + 5 THEME scenario IDs).

- Chapter count stays at 22.

- **ADR-0049** — v3 command semantics: `ConfirmationDecoratorCommand`'s
  synchronous fire-and-forget `Execute()` surfaces a rejecting `confirm` delegate
  or a throwing inner command on a new `errors` observable instead of swallowing
  them — normative in every flavor that ships the decorator (C#/Python/TypeScript;
  the C# swallow is fixed for parity); the awaitable `ExecuteAsync()` keeps its
  throw behavior (`04 §8.3.1`). `ModeledCrudCommands` Update/Delete `CanExecute`
  becomes reactive to current-selection change via an optional `current_changed`
  trigger so bound buttons refresh (`04 §4.2`, `06 §7`; VMX-011).

- `04-commands.md` and `06-composite-vm.md` are revised accordingly.

- `12-conformance.md` — adds `CMDD-010` (confirmation-decorator error channel);
  catalog total goes from 239 to 240 (235 library + 5 THEME scenario IDs).

- Chapter count stays at 22.

- **ADR-0050** — v3 spec reconciliation (no runtime change): `whenPropertyChanged`
  is documented as the canonical typed cross-VM subscription helper (`03 §7.2`,
  informative — no conformance ID); the `Parent` back-reference is declared as a VM
  member with its type/nullability/set-on-add/clear-on-remove/non-observable contract
  (`01 §1.3`, `05 §2/§6.1`); `SelectNext`/`SelectPrevious` are documented as
  always-`false`/no-op on the base leaf (`05 §5`); and the initial-current selector is
  reconciled to a non-raising validated assignment, not the raising `select_component`
  path (`06 §3.2`).

- `01-concepts.md`, `03-messages.md`, `05-component-vm.md`, and `06-composite-vm.md`
  are revised accordingly.

- `12-conformance.md` — adds `COMP-027` (`Add` sets a child's `Parent`, `Remove`
  clears it); catalog total goes from 240 to 241 (236 library + 5 THEME scenario IDs).

- Chapter count stays at 22.

- **ADR-0052** — v3 flavor public-surface breaking removals (no spec-chapter or
  conformance-ID change): the Python `RelayCommandOfT`/`AggregateVMBuilderN`
  deferred aliases (ADR-0009) are removed in favor of the canonical
  `RelayCommandOf`/`AggregateVM1Builder` names; the C# off-domain `LinqHelpers`
  is dropped; `HierarchicalVM` requires explicit `hub`/`dispatcher` (matching the
  builder and ADR-0003); and `null_message_hub_of` is demoted from the top-level
  `vmx` export to `vmx.services` (VMX-095/068/080/081).

- **ADR-0056** — v3 async command cancellation: an additive `IAsyncCommand` /
  `AsyncRelayCommand` flows the idiomatic cancellation channel
  (`CancellationToken` / asyncio task cancellation / `AbortSignal`) into a
  long-running task and adds a `Cancel()` method, closing the gap where the
  synchronous `RelayCommand` task had no cancellation while `IDialogService`
  already did (`DIA-007`). Cancellation is non-throwing to the caller by default
  with an opt-in throwing mode — aligned with the dialog contract; fire-and-forget
  task faults route to an `errors` observable (`04 §10`). `RelayCommand` is
  unchanged. Full-parity (C#/Python/TypeScript); Swift deferred (VMX-052).

- `04-commands.md` is revised: §10 (new — async command cancellation), with the
  prior §10 Conformance renumbered §11.

- `12-conformance.md` — adds `CMD-012` (cancel cancels an in-flight async task;
  the command returns to a non-executing state; no exception surfaces by default);
  catalog total goes from 241 to 242 (237 library + 5 THEME scenario IDs).

- Chapter count stays at 22.

- **ADRs 0051 / 0053 / 0054 / 0055 / 0057 / 0058** — the remaining v3 decisions
  add no new conformance ID. **ADR-0051** reconciles the tree / collections /
  capability chapters and the proposal-as-normative-scenario-contract wording
  (`13`/`14`/`21`, and the spec README's supporting-artefacts section). **ADR-0053** converges the Swift flavor to
  throw on illegal lifecycle transitions and a non-child `current` (documented as
  the divergence-resolution to ch. 02 §2; names `LIFE-008` in the Swift subset).
  **ADR-0054** renames the TypeScript `senderObject` field to the canonical
  `sender` for ADR-0006 parity (ch. 03 §2.1, informative). **ADR-0055** adds the
  positional-options `Create`/`create` construction path alongside the builders
  (ch. 10, informative). **ADR-0057** holds capability micro-interface granularity
  as-is, and **ADR-0058** holds the explicit `AggregateVM1..6` arity surface — both
  are "no change" decisions (teaching notes).

- **ADR-0059 through ADR-0067** — Swift Phase-3 divergence and parity records,
  the Swift conformance cutover to full-catalog enforcement, Swift
  `ComponentVMBase` cross-module subclassing visibility, and the Swift
  notes-showcase flagship.

- The catalog therefore ends v3.0 at **242 total (237 library + 5 THEME scenario
  IDs)**; chapter count stays at 22.

## 8. v3.0.0 → v3.1.0 changes

v3.1.0 is an additive minor bump driven by upstream consumer adoption feedback.
It keeps the active full-parity flavors at total parity and raises the conformance
catalog from 242 to 286 total IDs (281 library + 5 THEME scenario IDs).

- **ADR-0045** — v2.6 spec-accuracy clarifications for chapters 06, 20 and 21.
- **ADR-0046** — v2.6 clarification of `IPageable.PageCount` (chapter 14).
- **ADR-0068** — disposed `RelayCommand` instances are inert (`CMD-013`).
- **ADR-0069** — token/cursor pagination via `TokenPagedComposition`
  (`COL-024..031`).
- **ADR-0070** — filtered and scored composite views
  (`COMP-028..037`).
- **ADR-0071** — declarative `FormVM` field/model validation
  (`FORM-016..023`).
- **ADR-0072** — VM-backed modal presentation
  (`DIA-009..013`).
- **ADR-0073** — explicit hierarchical child-cache invalidation
  (`HIER-019..022`).
- **ADR-0074** — documentation clarifications for serviced collection
  ownership and per-instance property-change surfaces.
- **ADR-0075** — `DiscriminatorVM` active-key/modal stack coordinator
  (`DISC-001..006`) and new chapter `22-discriminator-vm.md`.
- **ADR-0076** — Swift `AsyncRelayCommand` parity documentation correction.
- **ADR-0077** — Swift `FormVM` snapshot default documentation correction.
- **ADR-0078** — `TokenPagedComposition` post-dispose load/refresh completion
  clarification.
- **ADR-0079** — Swift options-value factories and non-selectable group
  children add `BLD-006` and `GRP-011`.

## 9. v3.1.0 → v3.2.0 changes

v3.2.0 adds lossless, synchronous message-hub transactions and iterative
re-entrant delivery across all five flavors. The six `HUB-008..013` scenarios
raise the catalog from 286 to 292 total IDs (287 library + 5 THEME scenario
IDs).

- **ADR-0082** — adds an optional transaction capability implemented by every
  shipped real and null message hub. Nested scopes defer every typed message in
  FIFO order, callback errors drain before rethrow, subscriber sends join an
  iterative drain, concurrent producers serialize without losing their
  calling-thread guarantee, and development builds diagnose suspected publish
  cycles without imposing a release-mode limit.

## 10. v3.2.0 → v3.3.0 changes

v3.3.0 adds one dual-channel property notification helper without adopting a
property wrapper. The three `CVM-007..009` scenarios raise the catalog from 292
to 295 total IDs (290 library + 5 THEME scenario IDs).

- **ADR-0083** — ordinary equality-gated setters assign state, then call one
  idiomatic helper that publishes exactly one shared-hub
  `PropertyChangedMessage` followed by exactly one VM-local binding
  notification. Calls after disposal are inert. Rust gains the missing
  per-instance property-name stream so the contract applies to all five
  flavors.

## 11. v3.3.0 → v3.4.0 changes

v3.4.0 makes disposal idempotency a cross-cutting invariant and publishes a
public-surface inventory for every flavor. The six `DISP-001..006` scenarios
raise the catalog from 295 to 301 total IDs (296 library + 5 THEME scenario
IDs).

- **ADR-0084** — classifies disposable surfaces into six ownership families,
  requires repeated disposal to be safe in every state, limits terminal
  publication and owned teardown to one observable occurrence, and preserves
  each type's documented post-dispose behavior. Thread-safe hubs and lifecycle
  owners additionally prove concurrent disposal.

## 12. v3.4.0 → v3.5.0 changes

v3.5.0 introduces one shared VM child-collection capability for groups and
composites, keeps selection in a composite-only extension, and adds atomic
identity-preserving move semantics. The eight `COL-032..039` scenarios raise
the catalog from 301 to 309 total IDs (304 library + 5 THEME scenario IDs).

- **ADR-0085** — defines the five idiomatic shared capability names, complete
  mutation surface, explicit move bounds/final-index semantics, one `Move`
  event, batch coalescing, and preservation of identity, parent, lifecycle,
  subscriptions, selection, and auto-construction state.

## 13. v3.5.0 → v3.6.0 changes

v3.6.0 adds an imperative command re-evaluation notification to concrete
synchronous, parameterized, and async relay commands while keeping trigger
wiring as the declarative path. The six `CMD-014..019` scenarios raise the
catalog from 309 to 315 total IDs (310 library + 5 THEME scenario IDs).

- **ADR-0086** — defines the five idiomatic raise names, exact one-call/one-event
  behavior without delegate invocation, additive trigger and async-state
  notifications, post-dispose inertness, concrete relay ownership, and Rust's
  source-compatible legacy alias.

## 14. v3.6.0 → v3.7.0 changes

v3.7.0 adds declarative post-persist reset semantics to `FormVM` in all five
flavors. The callback derives the next pristine model from the captured
persisted value; VMx snapshots it twice, revalidates, commits before
`OnApproved`, and routes post-persist reset failures through the existing
single-observer approval error split. `FORM-024..029` raise the catalog from
315 to 321 total IDs (316 library + 5 THEME scenario IDs).

See ADR-0087 and chapter 20 §5.1.

## 15. v3.7.0 → v3.8.0 changes

v3.8.0 adds consumer-keyed batch hydration to `HierarchicalVM` in all five
flavors. Stable fixpoint scans resolve child-before-parent windows without
forcing lazy subtrees; duplicates never replace an existing VM; missing parents
can park across batches or reject immediately; cycles and failures return typed
per-item results. `HIER-023..030` raise the catalog from 321 to 329 total IDs
(324 library + 5 THEME scenario IDs).

See ADR-0088 and chapter 18 §6.

## 16. v3.8.0 → v3.9.0 changes

v3.9.0 adds atomic whole-list replacement to `ObservableList` in all five
flavors. Input is snapshotted before mutation; every effective replacement
emits one Reset and cardinality-dependent `Count`; identical non-empty contents
do not require element equality; and nested or exceptional batch exits preserve
one outer notification. `COL-040..047` raise the catalog from 329 to 337 total
IDs (332 library + 5 THEME scenario IDs).

See ADR-0089 and chapter 21 §3.6.

## 17. v3.9.0 → v3.10.0 changes

v3.10.0 adds one disposal-lifetime ownership helper and makes the injected hub
a public read-only, non-owned baseline member. Cleanup is exactly once in LIFO
order, failures are isolated, post-dispose registration cleans immediately,
and reconstruct leaves registrations intact. `DISP-007..013` raise the catalog
from 337 to 344 total IDs (339 library + 5 THEME scenario IDs).

The NNx Studio pilot removed 16 inherited hub getters, two subscription fields,
two manual disposal overrides, and its two-case framework getter regression
test; the package remained type-clean and all 319 remaining tests passed.

See ADR-0090 and chapters 02 §2.3 and 05 §2.2.

## 18. v3.10.0 → v3.11.0 changes

v3.11.0 makes modeled assignment that begins after disposal inert before
candidate equality, retained-state mutation, hinting, validation, command-state
work, callbacks, or notification. TypeScript and Swift forms join the existing
C#, Python, and Rust form behavior; modeled components converge in all five
flavors. `DISP-014` raises the catalog from 344 to 345 total IDs (340 library +
5 THEME scenario IDs).

See ADR-0091 and chapters 02 §7, 05 §3, and 20 §5/§10.

## 19. v3.11.0 → v3.12.0 changes

v3.12.0 makes an accepted unequal FormVM model edit observable on the injected
hub after model, validation/errors, and approve-command state settle. Equal
candidates are complete no-ops under each flavor's configured or idiomatic
equality. Deny retains one ordered reverted/model pair, while approval reset
does not publish a model message; Rust's prior early/duplicate component leaks
are removed. `FORM-030` raises the catalog from 345 to 346 total IDs (341
library + 5 THEME scenario IDs).

See ADR-0092 and chapter 20 §5.2/§8.

## 20. v3.12.0 → v3.13.0 changes

v3.13.0 adds an explicit allocation-free modeled-component republish operation
to writable, read-only, and forwarding leaves. It retains model identity/value
and observable hint state, skips assignment/hinter/callback work, and emits one
ordinary idiomatic hub/local model pair. `CVM-010` raises the catalog from 346
to 347 total IDs (342 library + 5 THEME scenario IDs).

See ADR-0093 and chapter 05 §3.3/§4.

## 21. v3.13.0 → v3.14.0 changes

v3.14.0 adds three non-normative TypeScript predicates for classifying existing
property, collection, and construction-status messages in mixed raw-message
arrays and streams. This TypeScript-only type-narrowing surface does not change
message semantics or create an other-flavor requirement, so the catalog remains
347 total IDs (342 library + 5 THEME scenario IDs).

See ADR-0094 and chapter 03 §7.3.

## 22. v3.14.0 → v3.15.0 changes

v3.15.0 adds the cross-flavor `subscribeValue` imperative selected-state bridge
for one fixed VM, with idiomatic equality, optional immediate delivery,
current/previous callback values, deterministic teardown, and existing hub
ordering and failure isolation. `SUBV-001..004` raise the catalog from 347 to
351 total IDs (346 library + 5 THEME scenario IDs).

See ADR-0095 and chapter 03 §7.4/§8.

## 23. v3.15.0 → v3.16.0 changes

v3.16.0 completes the serviced observable collection mutation surface across
all five flavors. Value and indexed removal, replacement, snapshot-based
whole-list replacement, move, and clear now share precise position payloads,
no-op rules, local-before-hub delivery, and caller-owned item lifecycle. Rust
gains a distinct serviced collection rather than aliasing `ObservableList`.
`COL-048..055` raise the catalog from 351 to 359 total IDs (354 library + 5
THEME scenario IDs).

See ADR-0096 and chapter 21 §2/§8.

## 24. v3.16.0 → v3.17.0 changes

v3.17.0 adds a distinct keyed serviced observable collection across all five
flavors. The primitive preserves ordered sequence behavior and standard
local-before-hub collection messages while adding captured-key lookup,
duplicate prevention, upsert, key removal, indexed rekeying, and atomic bulk
validation. `COL-056..064` raise the catalog from 359 to 368 total IDs (363
library + 5 THEME scenario IDs).

See ADR-0097 and chapter 21 §2.2/§8.

## 25. v3.17.0 → v3.18.0 changes

v3.18.0 adds a dynamic aggregate change stream across all five flavors. The
primitive follows committed membership in composites, groups, serviced
collections, and keyed serviced collections while subscribing once per
distinct current member. Provenance envelopes distinguish initial readiness,
membership, item, and explicit batch changes; selectors may observe nested
state, and component conveniences select the standard property stream.
`AGCH-001..010` raise the catalog from 368 to 378 total IDs (373 library + 5
THEME scenario IDs).

See ADR-0098 and chapter 21 §9.

## 26. v3.18.0 → v3.19.0 changes

v3.19.0 makes `SearchableState` source-reactive without breaking the existing
lazy supplier or explicit-refresh path. An optional source-change signal now
recomputes immediately with the current term, remains independent of term
debounce, preserves upstream batch boundaries, isolates signal termination, and
owns only its subscription. Consumers needing member-property invalidation map
the ADR-0098 aggregate stream instead of creating another dynamic registry.
`SRCH-001..007` raise the catalog from 378 to 385 total IDs (380 library + 5
THEME scenario IDs).

See ADR-0099 and chapter 06 §8.

## 27. v3.19.0 → v3.20.0 changes

v3.20.0 adds `AsyncResourceVM<T>` as a UI- and transport-neutral component for
one asynchronously acquired value. Immutable idle/loading/ready/error state,
existing async relay command cancellation, monotonic latest-start-wins
admission, discard-by-default or retained previous values, and acquisition-based
optional cleanup replace repeated consumer-owned race policy. `ARES-001..011`
raise the catalog from 385 to 396 total IDs (391 library + 5 THEME scenario
IDs).

See ADR-0100 and chapter 23.

ADR-0101 records the standards posture for TC39 Signals without changing the
3.20.0 behavior contract: Rx remains the five-flavor reactive primitive, no
Signal adapter or dependency is added at Stage 1, and any future reconsideration
must satisfy objective standards, implementation, and consumer-evidence gates.

ADR-0102 defines the non-normative consumer conformance adapter schema and the
TypeScript factory runner. It adds no behavior chapter, spec version bump, or
conformance ID; the supporting schema versions independently.

ADR-0103 uses the VMx-owned Rust hot-stream facade directly, and ADR-0104
completes Rust async-command parity.

## 28. v3.20.0 → v3.20.1 changes

v3.20.1 makes hierarchical attachment atomic across preflight, old-parent
detach, destination commit, rejection, and rollback. It also replaces Rust's
interaction snapshots with executor-neutral futures for notifications, dialogs,
modals, and confirmation. No conformance IDs are added.

See ADR-0105, ADR-0106, and chapter 18.

## 29. v3.20.1 → v3.21.0 changes

v3.21.0 gives every component one authoritative owning parent. Composite and
group attachment transfer ownership atomically, reject duplicates and cycles
without mutation, and restore exact state if destination attachment fails.
`COMP-038..041` raise the catalog from 396 to 400 total IDs (395 library + 5
THEME scenario IDs).

See ADR-0107 and chapters 05–07.

## 30. v3.21.0 → v3.22.0 changes

v3.22.0 makes terminal disposal best-effort across complete child and owned
resource cascades before surfacing the first failure. The same source line
clarifies C# async lifecycle failure propagation, Swift strict-concurrency
boundaries, callback-safe lifecycle publication, isolated container membership
transactions, cycle-aware cross-hub coordination, and the intentional Rust
ID-based sender identity. It also records targeted TypeScript and documentation
contract corrections, current five-flavor catalog clarifications, and stable
membership ordering for disposal racing ownership transfer. The aggregate
reconstruction transaction rule (ADR-0125) adds `AGG-007`, and the final
forwarding-ownership clarification adds `FWD-004`, bringing the current catalog
to 397 library IDs plus 5 scenario IDs.

See ADR-0108 through ADR-0126 and the affected behavior chapters.

## 31. v3.22.0 → v3.22.1 changes

v3.22.1 makes hierarchy factory hydration an atomic snapshot/preflight/commit
operation. Invalid duplicate, cyclic, or already-parented output cannot mutate
the tree and remains retryable (`HIER-031`). Structural operations re-entered
on the same receiver during factory evaluation reject atomically and leave the
factory retryable (`HIER-032`). The release also gives admitted lifecycle hook
coordination an explicit cross-flavor scenario (`LIFE-015`), bringing the catalog
to 400 library IDs plus 5 scenario IDs.

See ADR-0127 and chapters 02 and 18.

## 32. v3.22.1 → v3.23.0 changes

v3.23.0 makes modal-history ownership explicit on `DiscriminatorVM`.
`ModalDepth` reports retained frames, `ClearModals` releases them without
changing the active key, and every public non-modal active-key set abandons
history while nested modal close preserves LIFO restoration (`DISC-007..009`).
The catalog now contains 403 library IDs plus 5 scenario IDs.

See ADR-0128 and chapter 22.

ADR-0080 adopts Rust as a planned fifth flavor. ADR-0081 promotes Rust to full
library conformance in source: Rust carries behavioral tests for every library
ID, and the conformance coverage gate requires them. crates.io publication
remains a separate release-channel task.

## 33. v3.23.0 → v3.24.0 changes

v3.24.0 makes disposed command wrappers inert. A disposed `CompositeCommand`,
`DecoratorCommand`, or `ConfirmationDecoratorCommand` reports
`CanExecute == false` and runs no inner work; disposal observed during
execution stops further inner work while a decorator's admitted pre/post pair
stays balanced; and a confirmation that resolves after disposal runs nothing
(`CMDD-011..013`). The catalog now contains 406 library IDs plus 5 scenario
IDs.

See ADR-0134 and chapter 04.

ADR-0135 compares TypeScript `Error` form values by what structured cloning
keeps.

## 34. v3.24.0 → v3.25.0 changes

v3.25.0 keeps the token-paging refresh cursor aligned with the retained
accumulator. A refreshed first page that matches a longer accumulator keeps the
prior continuation, so the next load never refetches or duplicates a retained
page; a matching page as long as the accumulator adopts the refreshed token; and
an empty or terminal page shorter than the accumulator replaces it. Stale loads
and refreshes commit nothing, and chapter 21 now states the notification order
for each branch (`COL-065`). The catalog now contains 407 library IDs plus 5
scenario IDs.

See ADR-0136 and chapter 21.

ADR-0137 through ADR-0141 record Rust behavior. ADR-0137 delivers command
failures as the original `VmxError`. ADR-0138 settles an `AsyncValue` whose
continuation panics. ADR-0139 gives `FormVm` approval callbacks a detachable
subscription. ADR-0140 starts command workers only for admitted work and wakes
resource waits on signals. ADR-0141 retains hub messages only through an
opt-in bounded recorder.

## 35. v3.25.0 → v3.26.0 changes

v3.26.0 makes `CompositeVM` and `GroupVM` publish their collection changes on
the message hub. Each effective local collection-change event is followed by
one `CollectionChangedMessage` sent by the container; a batch publishes one
`Reset` on outermost completion; an ownership transfer publishes the old
container's `Remove` before the new container's `Add`; and a failed mutation,
a disposed container, or a forwarding wrapper publishes nothing
(`COMP-042..045`, `GRP-012..013`). Rust already published these changes and
now stops publishing once a container is disposed. The catalog now contains 413 library IDs plus 5 scenario IDs.

See ADR-0142 and chapters 01, 06, 07, and 21.

## 36. v3.26.0 → v3.27.0 changes

v3.27.0 makes `FormVM` admit one approval at a time. While an approval is in
flight, `ApproveCommand.CanExecute` is false and any other approve call through
either entry point does nothing: no persister call, state change, exception, or
signal. Settlement clears the in-flight mark before publishing, so an approval
started by an outcome observer is admitted; `SetModel` and `DenyCommand` are not
blocked (`FORM-031..034`). The catalog now contains 417 library IDs plus 5
scenario IDs.

See ADR-0143 and chapter 20 §5.3.

## 37. v3.27.0 → v3.28.0 changes

v3.28.0 makes `FormVM` model updates failure-atomic. `SetModel` and
`DenyCommand` run the equality comparison, the validators, and (for deny) the
snapshotter on the candidate before committing. A failing callback propagates
with the model, snapshot, errors, dirty and valid state, and command state
unchanged and nothing published; a preparation made stale by disposal or a
nested commit commits nothing (`FORM-035..038`). The catalog now contains 421
library IDs plus 5 scenario IDs.

See ADR-0144 and chapter 20 §5.4.

## 38. v3.28.0 → v3.29.0 changes

v3.29.0 makes an awaited `ConfirmationDecoratorCommand.ExecuteAsync` complete
when an asynchronous inner command's operation completes. The inner is invoked
exactly once, through its awaitable entry point, and its failure reaches the
awaiter only; a nested confirmation wrapper is awaited end to end. The
fire-and-forget `Execute` starts an asynchronous inner through the inner's own
`Execute`, so its failures stay on the inner's error channel. The decorator adds
no admission, cancellation, or ownership of its own (`CMDD-014..017`). Rust's
`Command` trait gains a provided method exposing a command's awaitable entry
point. The catalog now contains 425 library IDs plus 5 scenario IDs.

See ADR-0145 and chapter 04 §8.3.2.

ADR-0129 through ADR-0133 first ship in spec-v3.29.0. ADR-0129 clarifies
terminal stream and command teardown order. ADR-0130 covers Rust paired
dispatch and background lifecycle. ADR-0131 allows idiomatic batch scopes.
ADR-0132 makes asyncio foreground delivery thread-safe in Python. ADR-0133
preserves Python async resource operation-loop ownership.

## 39. v3.29.0 → v3.30.0 changes

v3.30.0 adds supported API in every flavor. A forwarding decorator's
owned-resource helper registers on the wrapped component's ownership identity,
and C# decorators gain protected `Own` overloads (`FWD-005`). `ExpandableState`
exposes expand, collapse and toggle commands (`EXP-006`..`EXP-008`).
`whenPropertyChanged` accepts several property names. `GroupVM` and
`CompositeVM` accept an opt-in reverse destruct order (`GRP-014`, `COMP-046`).
The child-transition helper is supported API for leaf view-models
(`LIFE-016`..`LIFE-020`). TypeScript adds the `isTreeStructureChanged`
predicate. A new `TreeSelection` helper tracks one current node of a hierarchy
(`HIER-033`..`HIER-040`). Every flavor gains `DelayedTask`, which holds at most
one pending action (`DLY-001`..`DLY-005`). The scheduler is the one clock for
delayed work: it has `now` and a cancellable delayed `schedule`, each flavor
names one virtual-time test scheduler, and delayed work never goes through
`IDispatcher`. Python and TypeScript `ModeledCrudCommands` accept the
`current_changed` trigger, so all five flavors do. Swift `NotificationVM` and
`ConfirmationVM` accept any `NotificationScheduler`, so an app drives them in
real time. The `ObservableDictionary` key views are read-only
`ReadOnlyObservableList` facades in C#, Python, TypeScript and Swift
(`COL-070`). Swift `FilteredCompositeVM` gains the catchable
`setCurrentResult(_:)`. Rust gains a `Scheduler` trait, `SystemScheduler` and
`VirtualTimeScheduler`. Rust `SearchableState` debounces its term, and Rust
notification VMs take a scheduler in place of `advance_by_ms`. Rust
`NotificationVm` and `ConfirmationVm` gain `dispose()`. A Rust hierarchy node
carries consumer node data, and a Rust token read holds no lock while
`Token::clone` runs. A built Rust `CompositeVm` or `GroupVm` runs its children
factory on the first construct, and Rust containers own their registered
members. v3.30.0 also adds a no-expiry `NotificationVM` factory in every flavor
(`NOTIF-026`, ADR-0320, #1640). TypeScript `whenPropertyChanged` and
`isPropertyChanged` gain typed property-name overloads for editor completion
(ADR-0344). TypeScript also adds `asCapability`, a typed check over the
capability marker, and ADR-0345 records why VMx ships no capability projection. Python view-models support the `with` statement; leaving the block disposes the view-model (ADR-0346). The TypeScript conformance subpath uses a validator compiled at build time; `ajv` is no longer a runtime dependency (ADR-0349).

ADR-0262 bounds a notification's remaining time by its lifespan and clamps its opacity to [0, 1] in every flavor. The Python threading rule takes Option A, which locks the resolution claim and the remaining-time read.

ADR-0264 decides how a structural call on a container during its own publication behaves. Option A is chosen: the call fails before it mutates anything, and the publication is not changed.

ADR-0265 writes the reconstruct failure channel of ADR-0263 into the spec. Chapter 05 §5 and the new `CVM-012` ID state it, and ADR-0009 §2.38 records the flavor difference. The spec version stays at 3.30.0.

ADR-0266 decides the batch-exit gap of ADR-0264: the outermost batch completion holds the membership transaction, and a `Reset` that finds a transaction open waits for it to end. Chapters 06 and 07 and the `GRP-018` and `COMP-055` IDs state the rule.

ADR-0267 states that an externally cancelled async execution stays in flight until its body ends (chapter 04 §10.2, `CMD-022`, #1618). The Python awaiter now waits for the body before it re-raises the cancellation.

v3.30.0 also clarifies lifecycle and container behavior. A cross-thread
container disposal that would close a wait cycle defers to the transaction
owner, and each threaded flavor records its blocking waits in one wait-for
graph. A lifecycle call that starts during the inline dispose cascade fails
with the error of a call on a `Disposed` view-model, even where it would be a
no-op. It publishes no status, runs no hook and calls no slot factory, and the
member cascade follows the same rules (`LIFE-021`). A foreign dispose publishes
`Disposed` first. Each lifecycle failure reaches exactly one reporting route,
including a cycle-deferred terminal cleanup and every failure of a
shared-scheduler flush. Container walks and the child-transition helper skip a
`Disposed` child, so the container still destructs, constructs and
reconstructs (`LIFE-022`). The construct walk of a composite or group counts
members only: a child that a removal or a failed add takes out during the walk
does not roll the container back, and a walk that disposal stopped or a raising
hook abandoned commits nothing (`COMP-047`, `GRP-015`). A membership change
fails at once while another thread holds the container's membership
transaction, and only disposal still waits; Rust `clear()` now returns
`VmxResult<()>` (`COMP-048`, `GRP-016`). A rollback error gives access to the
original failure and to the first compensation failure; Swift adds
`ContainerRollbackError` and Rust adds `VmxError::ContainerRollback`. A walk
that resumed after a wait continues on its own foreground dispatcher. An add
ends its start attempt after its membership transaction. A container that a
foreign `dispose()` superseded calls no children factory. A walk or an
auto-construct add joins or leaves a child transition that started in its
check-then-start window, and a failed add returns a background child to
`Destructed` once its construct settles (`COMP-054`, `GRP-017`). A population
that fails before its commit disposes each candidate it built that nobody
owns, in all five flavors (`AGG-008`), and a filtered view whose first
recompute throws detaches from its source.

v3.30.0 also clarifies selection and hierarchy behavior. Selection and the
initial `Current` assignment never wait for a membership transaction.
`Current(selector)` runs on every construct phase and reads the live
membership (`COMP-053`), and first access to lazy children does not construct
them. A refused child `select()` or `deselect()`, and a non-null selection
while a composite is `Destructing`, change nothing and raise nothing, so
`destruct()` always returns with `Current` null (`COMP-051`, `COMP-052`). For a
non-null selection, the disposal refusal applies before the non-member
refusal. A `Disposed` child is not selectable, and the composite clears
`Current` when its current child disposes itself (`COMP-050`). A disposed
`HierarchicalVM` node refuses every structural call, also where the call would
do nothing (`HIER-041`). `attachMany` indexes the materialized subtree of each
attached item, so a later item in the batch can name any node of it as its
parent, and a descendant key collision rejects the item
(`HIER-042`..`HIER-044`). Tree walks report invalid factory output as a
recoverable error, which is a source break for Swift and Rust callers
(`UTIL-004`). Python tree walks stop catching a `TypeError` from `iter(node)`.
`InvalidateSubtree` applies its invalidation to this node and every currently
materialized descendant, at any depth. The traversal is not specified
(ADR-0247). An explicit `AddChild` or reparent checks for a cycle through a
stored tree root, so only a move within one tree walks the receiver's ancestors
(ADR-0248, which amends ADR-0247 §2.2, §2.9 and §3). A released stored tree
root answers by the parent links, so the cycle check still finds the top of a
surviving chain (ADR-0249, which amends ADR-0248 §2.1, §2.2, §2.3 and §3). The
scope of the change, and the correction of ADR-0247 section 1 on the scope of
issue #1912, are recorded in ADR-0250.
A page move clamps a stale stored index before it chooses a target, so the
previous and next moves stay in range after an unobserved source shrink
(ADR-0251, which amends ADR-0168 section 2 and chapter 21 section 5.2). The
conformance ID COL-074 pins that behavior in all five flavors.

After `dispose()`, a Rust `PagedComposition` paging or source call changes no
state and publishes nothing, as in the other four flavors. Chapter 21 §5.6
states the rule (ADR-0254, which corrects the Rust premise of ADR-0214 rule 1).

v3.30.0 also makes an admitted dispose from a container's own construct hook skip
its children factory, and `construct()` return without an error, in every flavor.
A dispose that a membership transaction or current publication defers during the
hook does not supersede the hook (ADR-0252, `LIFE-015`).

v3.30.0 also makes TypeScript form equality compare `Blob`, `File` and `CryptoKey`
values by the state their clone keeps, so a replacement that differs in that state
is a change. Their bytes and key material are not compared (ADR-0253).

v3.30.0 also makes a child-transition walk that would wait on itself fail. A walk
that lists its own view-model, or that would join a child whose walk waits back on
it, raises the flavor's usage error and starts no child, so no view-model is left
`Constructing` (ADR-0255, `LIFE-023`, `LIFE-024`).

v3.30.0 also makes the Python development drain bound opt-in. An interpreter run
without `-X dev`, with or without `-O`, no longer bounds a drain, so a finite
transaction of any length is delivered whole. `MessageHub(development_diagnostics=True)`
enables the bound, and `python -X dev` enables it by default (ADR-0256).

v3.30.0 also defines failing subscribers and notification order. A delivery on
a library channel reaches every attached subscriber once, even when an earlier
one fails, and no failure detaches a subscriber or the library's own source
subscription. A call-fed failure is rethrown in C# and Python after delivery,
and a failing `SearchableState` predicate keeps the last snapshot (`HUB-007`,
`DPROP-013`, `SRCH-009`, `CMD-021`, `COL-069`). A `SearchableState` whose
post-subscribe reconcile fails releases its signal subscription before the
failure reaches the caller (`SRCH-010`, ADR-0232). A failing local subscriber
does not suppress the hub message (`COL-066`) and skips no later notification step
of a committed collection change (`COL-072`). The subscribers of one
`AggregateChangeStream` envelope receive it in subscription order, and the
stream calls the source, the selector and subscriptions with no gate held
(`AGCH-011`, `AGCH-012`). A `CompositeVM` or `GroupVM` sends no
`CollectionChangedMessage` once its disposal is requested or deferred
(`COMP-049`), and its collection messages carry the container's `Name`
(`COMP-042`, `GRP-012`). `ObservableDictionary` updates its entries, `Count`
and key views before its events and hub message (`COL-067`). Its Remove and
Replace hub messages carry the entry's position (`COL-068`), and a duplicate
`Add` fails with the keyed-collection duplicate-key type and changes nothing
(`COL-071`). Python's unkeyed `reverse()` sends one Reset, and Python keyed
`extend` and `+=` are atomic slice assignments at the end. C# serviced
collections accept a nested mutation from a `CollectionChanged` handler. After
`dispose()`, `PagedComposition` paging calls change no state and emit nothing.
`PagedComposition` states which flavors keep a live source, and a token-paged
load that finds no more pages fetches nothing. A forwarding decorator's
notification helpers emit through the wrapped component (`FWD-006`), and the
local-only raise primitive is a no-op after disposal, so C#
`RaisePropertyChanged` now matches the other flavors (`CVM-009`).

v3.30.0 also settles form, command, notification and async-resource rules.
`FormVM` queues updates made during approval publication and replays them after
`OnApproved` (`FORM-039`, `FORM-040`). Its publication waits join the wait-for
graph, and an update nested in a form callback notifies at the outermost
update, with no form lock held (`FORM-041`, `FORM-042`). A failed send of the
update queue stops the queue and releases each nested approval whose persister
has not started (`FORM-044`). An update raises
`ApproveCommand.CanExecuteChanged` exactly once when its gates change
(`FORM-043`) and runs the dirty comparisons only in strict mode (`FORM-045`).
Form callbacks run with no form lock held, and TypeScript form equality
compares a `DOMException` by name and message. The fire-and-forget `Execute()`
of `ConfirmationDecoratorCommand` never invokes the inner command inside its
own call (`CMDD-018`), and its awaited `ExecuteAsync()` awaits the inner
command. A fire-and-forget `AsyncRelayCommand` fault reaches `errors` after the
completion `CanExecuteChanged` (`CMD-020`), and VMx does not marshal the work
that follows an awaited step. Disposing a live command wrapper notifies its own
`CanExecuteChanged` subscribers exactly once (`CMDD-019`). From the start of
`NotificationVM` or `ConfirmationVM` disposal, every command of the VM reports
`CanExecute == false` (`NOTIF-018`). The notification render state stops at the
first terminal step (`NOTIF-019`). Hub dispose sends no final `Pending`
snapshot and completes `Pending` once (`NOTIF-017`, `DISP-003`), and a
`Pending` subscription made after dispose receives completion only
(`NOTIF-020`). `SearchableState` construction starts no term debounce
(`SRCH-008`). A current `AsyncResourceVM` loader that ends with its own
cancellation restores the saved stable state, as `Cancel` does (`ARES-012`).

v3.30.0 also contains a `NotificationVM` timer or decay-tick failure. A failing
`Pending` subscriber or `PropertyChanged` handler at auto-dismiss or on a decay tick
never reaches the scheduler, auto-dismiss raises `IsResolved` even when the hub
resolve raises, and a decay tick reschedules after a handler failure (ADR-0257,
`NOTIF-021`).

v3.30.0 also states the cancellation baseline of a discard reload. A
`DiscardPrevious` reload that starts from a value-less `Error` relinquishes no
value, so a cancel returns to that `Error`. The baseline is `Idle` only after a
value was relinquished. Swift now matches the other flavors (`ARES-013`). See
ADR-0228 and chapter 23 §7 and §8.

v3.30.0 also fixes seven smaller behaviors and catalog clauses. The sender-filter
hub helpers match a forwarding decorator by its canonical ownership identity
(ADR-0233, `FWD-007`). A failing token-paging subscriber skips no later
notification step (ADR-0239, `COL-073`). A TypeScript aggregate reconciliation
that sees disposal releases what it staged (ADR-0240). The derived-property
fixture scenarios record their `ValueChanged` emissions (ADR-0241).
`SelectCommand` and `DeselectCommand` re-raise `CanExecuteChanged` on their
selection inputs (ADR-0242, `CVM-011`). A load or reload from an observer of the
`Disposed` publication starts no loader (ADR-0244). The catalog clauses of
`UTIL-002` and `HIER-012` match the spec, and `LIFE-004` asserts `Disposed` in
every flavor (ADR-0245).

v3.30.0 also corrects spec prose that disagreed with the code and names all
five flavors where ADR-0121 requires it. It moves the spec release history from
`spec/README.md` to this file. These changes add no behavior.

v3.30.0 also states that a disposed composite or group refuses `add`, `remove`, `clear` and `move`, with the result of each flavor (chapter 06 §4.4, chapter 07 §1.2, ADR-0285, `COMP-057`). No library code changes.

The new conformance IDs are named above. `spec/12-conformance.md` is the catalog of
all IDs. The chapter count is unchanged.

v3.30.0 also records five decisions on registered reactive state for
view-models, which no flavor implements yet. They add no conformance ID.
ADR-0234 adopts state and computed properties that a view-model registers,
with dependencies that VMx tracks, and one announcement per changed value for
each accepted write. It supersedes ADR-0040 §2, the INPC-pattern clause of §4
item 1 and §4 item 2 for registered state, amends ADR-0083 §4.1, and extends
ADR-0172 with the wait of a foreign write for the reactive drain. ADR-0235
adds command helpers that create and own a command, makes every command that a
consumer builds track its predicate, and amends ADR-0086 §2 and ADR-0012 §4.
ADR-0236 adds members registered with an owner, owner-scoped injection and
walks that visit members; it extends ADR-0162 §2.2, ADR-0107 §2 and ADR-0105
§2. ADR-0237 adds construct-scoped reactions and amends ADR-0041 §4 and
ADR-0090 §2 item 4. ADR-0238 adds a keyed driver for `AsyncResourceVM` that
the owner declares, and it extends ADR-0100. Chapter 05 §2.3 records the
direction. Chapter 24 and its conformance IDs land with the implementations.

See ADR-0146 through ADR-0180, ADR-0184 through ADR-0232 (ADR-0231 is the
Python hub type default, a Python-only record), the decision records ADR-0234
through ADR-0238, and the affected behavior
chapters. No ADR uses the numbers 0181 to 0183.

v3.30.0 also states the case-ID rule of the consumer conformance schema and
publishes a JSON Schema for each of the four spec fixtures in
`spec/schemas/fixtures/` (ADR-0243). These are non-normative supporting
contracts, and they add no behavior and no conformance ID.

v3.30.0 also makes eager `HierarchicalVM` construction use the chapter 02 §6.1
child-transition walk (chapter 18 §3, ADR-0258, `HIER-045`). An eager node skips
a disposed child, joins a child that is already `Constructing`, waits for a child
whose construct is still in flight, and rolls back with that child if it fails.
The Swift eager loop did not do these, and the other four flavors already did.

v3.30.0 also gives the Rust `HierarchicalVM` the component baseline: the
selection members, `is_constructed`, the five built-in commands,
`background_errors`, and inherent `destruct` and `reconstruct`. The node
forwards the current flag through `VmNode`, so a composite selection reaches
it (ADR-0259, #1853). The other four flavors already had these members through
the component base class, so their behavior does not change. No conformance ID
is added.

v3.30.0 also makes the Rust serviced collections, the token pager, and the
children materialization of `HierarchicalVM` join the wait-for graph (ADR-0260,
#1923). A wait cycle through them no longer hangs. A refused serviced mutation
queues its change for the delivering thread, and the other refused waits take
the results that chapter 03 §4.1 names. The other four flavors do not change,
and no conformance ID is added.

v3.30.0 also makes a token pager's load or refresh fail and roll back when a
construct under auto-construction fails (ADR-0261, #1907, `COL-075`). Each
flavor destructs the items that the operation constructed, in reverse order,
publishes no notification, and reports the failure once through its command. A
failed compensation is the rollback failure. Rust's pager had committed the page
and dropped the error; it now returns the error.

v3.30.0 also records how a nested structural call during a container's publication
behaves (ADR-0264, #1915). Option A is chosen: the call fails before it mutates
anything. No behavior changes in this release on account of it.
v3.30.0 also records how a failed built-in reconstruct reaches its caller in Swift and
Rust (ADR-0263, #1920). Option B is chosen: a command-level error channel. No behavior
changes in this release on account of it, because the implementation lands later.
v3.30.0 also gives the hub one subscriber-failure rule, chapter 03 §3.6, and states the
development drain bound of 10,000 deliveries with its abandoned queue (ADR-0268, #1761,
`HUB-014`).
v3.30.0 also states that a `CompositeCommand` runs its children in constructor order and
stops at a child whose `Execute` throws, and that a decorator's post-action runs when its
inner command throws (ADR-0269, #1760, `CMDD-020`).
v3.30.0 also corrects the chapter 20 summaries to match §5.1 to §5.5 (ADR-0270, #1771).
The `CanExecute` formulas include the in-flight gate, `ApproveErrors` names every
command-path failure, and `Dispose()` also completes `ErrorsChanged`, which `FORM-014`
now asserts. No behavior changes.

v3.30.0 also states the `PagedComposition` property-change sequences in chapter 21 §5.7 and
adds the property-changed member to the §5.1 shape (ADR-0271, #1782, `COL-076`). No flavor's
behavior changes.

v3.30.0 also states the `DerivedProperty` value before the first value, the write-back
configurations, the empty-source-list outcomes and one disposal rule in chapter 15 (ADR-0272,
#1767, `DPROP-014`).

v3.30.0 also records that the caller owns the items of a token pager: the pager never
disposes an item (ADR-0273, #2282, `COL-077`).

v3.30.0 also states that a failing `Pending` subscriber drops no snapshot: the chapter 03 §3.6
channel list covers `Pending`, and the C# and Python hubs deliver every queued snapshot
(ADR-0274, #1876, `NOTIF-022`).

v3.30.0 also lists `ExpandableState.IsExpandedChanged` as a stream-fed channel of chapter 03
§3.6 (ADR-0275, #1882, `EXP-009`). A failing subscriber no longer stops the expansion
commands' triggers in C# and Python.

v3.30.0 also makes the start notifications of a run stream-fed (ADR-0276, #1909, `CMD-023`):
a failing `CanExecuteChanged` observer no longer cancels an `AsyncRelayCommand` run, an
`AsyncResourceVM` load or a `FormVM` approval in C# and Python.

v3.30.0 also adds `TreeSelection.CurrentChanged` to the library channels whose failing subscriber
stops no delivery (ADR-0277, #2302, `HIER-046`). C# and Python now reach every subscriber.

v3.30.0 also records the subscriber-failure route of command disposal and of
`NotificationHub` `Post`, `Resolve` and `Dispose` (ADR-0278, #1847, `NOTIF-023`). Both are
call-fed, as C# and Python already behaved. `CMD-021` gains a disposal step, and C# and
Python `ConfirmationVM` raise their resolution changes even when `Resolve` throws.

v3.30.0 also gives the Python stream-fed subscriber-failure log records a stable
`vmx_channel` attribute (ADR-0279, #1636). A redaction filter matches the channel, not
the message text.

v3.30.0 also makes a cross-thread notification-hub wait join the wait-for graph (ADR-0280,
#1877, `NOTIF-024`). A cyclic wait is refused and returns at once; its snapshot is delivered
later, in order. The C# members that `VMx.Notifications` calls stay internal and frozen.

v3.30.0 also fixes batch attachment: a structural root that gains a parent hands its parked
items to the new structural root, and a resent parked instance is reported once (ADR-0281,
#1880, `HIER-047`, `HIER-048`).

v3.30.0 also makes a modeled leaf's setter prepare the hint, commit `Model` and `ModeledHint`
together, and then notify (ADR-0282, #1879, `CVM-013`). A failing hinter changes nothing, and a
nested assignment supersedes the outer call's hint notification and callback.

v3.30.0 also makes a confirmed modeled-CRUD Update or Delete run only on the item that was
current when the prompt opened (ADR-0283, #1906, `COMP-056`). A selection change while the prompt
is open skips the action. Rust's helper requires `VM: PartialEq`.

v3.30.0 also orders the two messages of a structural tree call: the `TreeStructureChangedMessage`
first, then the moved child's `Parent` message (ADR-0284, #1908, `HIER-049`). A change that a `Parent`
subscriber makes is now published after the call's own structure message.

v3.30.0 also makes a refused `CompositeVMOf` projection dispose its unowned candidates in every flavor (ADR-0286, #2299, `COMP-058`). A failure after a child's construct starts still rolls back and stays retryable.

v3.30.0 also makes a token pager load whose page is empty publish no `Reset` (ADR-0287, #2310, `COL-078`). It still publishes the `Items`, `CurrentToken` and `HasMore` notifications. C#, Python, TypeScript and Swift published a `Reset`; Rust already did not.

v3.30.0 also treats a panicking Rust slot factory or `ModeledCompositeVm` projector as a failed population: the fresh candidates that nobody owns are disposed, and the panic then resumes (ADR-0288, #2317).

Rust view-models release their stored hooks and composite callbacks when disposal completes, so a hook may capture its own view-model (ADR-0289, #1605).

v3.30.0 also states the notification order of a deny (ADR-0290, #1772, `FORM-046`): `ErrorsChanged`, `FormRevertedMessage`, the model message, then `CanExecuteChanged`. Every flavor already sends this order.

v3.30.0 also states that strict mode gates only `ApproveCommand.CanExecute()`: an awaited approve on a valid, unchanged strict form invokes the persister (chapter 20 §9, ADR-0291, `FORM-009`). Every flavor already behaved this way.

v3.30.0 also makes `Clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` a true no-op: no key-view, local or hub notification, and no batch `Reset` (ADR-0292, #1781, `COL-022`, `COMP-042`, `COMP-043`, `GRP-012`, `GRP-013`). Rust changes only `ObservableMultiDictionary`.

v3.30.0 also makes a raising command predicate a MUST rule (`CanExecute` returns `false` and nothing propagates), makes the consumer the subject of the throwing cancellation option, names the dialog-service `Confirm` helpers in chapter 04 §9.1, and rewrites the §4.1 trigger recipe with `whenPropertyChanged` and a Rust hub form (ADR-0293, #1762, `CMD-024`).

v3.30.0 also records that Rust built-in commands refresh from a VM-local status trigger instead of a hub subscription (ADR-0294, #1608); they now notify inside a hub batch and on a null hub, as in the other flavors.

v3.30.0 also clarifies ADR-0058 §3.5 for Rust: one declarative macro generates the constructors and inherent impls of `AggregateVm1` to `AggregateVm6`, with the public surface unchanged (ADR-0295, #1952). No conformance ID is added.

v3.30.0 also states that `AsyncResourceVM` is constructor-only in every flavor, with no builder or `create` factory, and gives Rust an associated constructor `AsyncResourceVm::with_hint` that fixes the presentation hint (ADR-0296, #1589). ARES-001 gains the hint assertion in every flavor; no conformance ID is added.

v3.30.0 also adds `vmx::delegate_vm_node!`, which implements `VmNode`, `PartialEq` and `Eq` for a Rust wrapper view-model by forwarding every method to one field (ADR-0297, #1606). No conformance ID is added.

v3.30.0 also stops Rust containers from sending a hub `PropertyChanged("Count")` per membership change, so every flavor sends one `CollectionChangedMessage` (ADR-0298, #2505). `ObservableList::with_hub` is unchanged. No conformance ID is added.

v3.30.0 also corrects chapter 02 §6: since #2418, the Rust builder composites and groups start factory-populated children during population, as the other four flavors do, so background children in those containers can run concurrently (ADR-0299, #2429). No code or conformance ID changes.

v3.30.0 also adds the Swift non-suspending `postWithoutWaiting(_:)` to `NotificationHubProtocol` (ADR-0300, #1641).

v3.30.0 also adds an optional `cleanupItem` callback to `TokenPagedComposition` (chapter 21 §6.2). The callback releases each item that the pager displaces, drops uncommitted or holds at disposal, once, after the notification steps. The new IDs are `COL-079`..`COL-081`, and ADR-0301 extends ADR-0273 (#1627). The spec version stays at 3.30.0. Every flavor implements the callback in the same release, because the conformance gate requires each catalogued ID to execute and pass.

v3.30.0 also adds the `refresh()` and `ensureLoaded()` intents to `AsyncResourceVM` (chapter 23 §4, ADR-0302, #2182). `refresh` loads from `Idle` and reloads from every other state, and `ensureLoaded` starts work only from `Idle` or `Error`. Neither intent is a command. The new IDs are `ARES-014` and `ARES-015`, and ADR-0302 extends ADR-0100. The spec version stays at 3.30.0, and every flavor adds both intents in the same release.

v3.30.0 also adds a `reset()` intent to `AsyncResourceVM` (chapter 23 §4, ADR-0303, #1622). Reset returns a loaded, failed or loading resource to `Idle`, releases its value through the cleanup callback, and has no command. From `Idle` and after disposal it is a silent no-op that never calls the loader. The new IDs are `ARES-016` and `ARES-017`, and ADR-0303 extends ADR-0100. The spec version stays at 3.30.0, and every flavor adds the intent in the same release.

ADR-0304 gives `ObservableList<T>` one any-change stream under the collection-changed name that its sibling container types already expose: `CollectionChanged` in C#, `on_collection_changed` in Python, `collectionChanged` in TypeScript and Swift, and `collection_changed()` in Rust. The stream fires once for each effective change, after the granular event and before `Count`. The new IDs `COL-082` and `COL-083` state it. C# adds no member, and the spec version stays at 3.30.0.

ADR-0305 makes a `FilteredCompositeVM` an observed paging source (#1629). After each projection recompute, before `Changed`, the view publishes one collection `Reset`, and a `PagedComposition` over the view pages its `Visible` sequence in view order. C#, Python and TypeScript take the view directly, and Swift and Rust gain one pager constructor each. A change of `Current` alone publishes no `Reset`, and `Changed` keeps its triggers and count. The new IDs are `COL-084` and `COL-085`, and the spec version stays at 3.30.0.

ADR-0306 gives `FilteredCompositeVM` an optional comparer (#2564). The view takes it at construction and through a setter, and orders the items that pass the predicate, with equal items kept in source order. A scored view orders by descending score, then by the comparer. Setting or clearing the comparer recomputes the projection and publishes one collection `Reset` and one `Changed`. The new IDs are `COMP-059` and `COMP-060`, and the spec version stays at 3.30.0.

ADR-0307 gives `FilteredCompositeVM` a public `Refresh()` in C#, Python, TypeScript and Swift (#1631). `Refresh()` runs the current predicate again over the current source children and reconciles `Current` by the cursor policy, as a predicate change does, so a caller whose predicate reads outside state no longer sets an identical predicate again to force a recompute. Rust already has `refresh()`. The new ID is `COMP-061`, and the spec version stays at 3.30.0.

ADR-0308 gives `PagedComposition` four page commands in every flavor (#1628). Each is a relay command whose predicate reads `CurrentPageIndex` and `PageCount`, and it re-evaluates on those two notifications. C#, Python and TypeScript also gain a public `Refresh()`/`refresh()`, which re-reads an unobserved live source and delivers the change as an observed source change does. Swift and Rust page a stored copy, so they add no refresh and keep `setSource(_:)` and `set_source`. The new IDs are `COL-086` and `COL-087`, and the spec version stays at 3.30.0.

v3.30.0 also adds `ChangeSet<TKey>`, keyed change marks that coalesce until the host takes them (ADR-0309, #1658, `COL-088`..`COL-092`).

v3.30.0 also gives a subscription made after disposal completion only, for every VMx-owned stream (ADR-0310, #1839, `DISP-015`). C# and Python streams had raised or sent a disposed-object error; TypeScript, Swift and Rust already completed. The C# and Python subjects stay released.

v3.30.0 also makes every concrete command notify once at disposal (ADR-0311, #1849, `CMD-025`). Disposing a live `AsyncRelayCommand`, idle or in flight, now sends one `CanExecuteChanged` after the command is inert, and the relay-command notification of chapter 04 §5 changes from MAY to MUST, which every flavor's relay commands already met. The spec version stays at 3.30.0.

v3.30.0 also settles three C# shapes (ADR-0312, #1841). `RelayCommand<T>` passes `null` to its delegates when `T` is a `Nullable<V>` value type, such as `int?`, and still rejects it for a reference type, `string?` included (ADR-0009 §2.41). `ConfirmationDecoratorCommand.ExecuteAsync` makes its parameter optional, so `ExecuteAsync()` compiles as it does on `IAsyncCommand`. A cancelled `Present` dismisses the modal with its `cancellationResult` and completes with that result without throwing (chapter 19 §7, `DIA-007`). The spec version stays at 3.30.0.

v3.30.0 also lets consumers construct a `ReadOnlyObservableList` over a list they own, in every flavor (ADR-0313, #1861, `COL-093`). C#, Swift and Rust make the source-taking constructor public, TypeScript drops its `@internal` tag, and Python does not change. The spec version stays at 3.30.0.

v3.30.0 also records that the lifecycle transition helper is public in C#,
Python and TypeScript only, keeps its operation a string, and makes Python read
the lifecycle table from its package data only (ADR-0314, #1786). No conformance
ID or public API changes.

v3.30.0 also gives the Rust `FormVm` typed error streams (ADR-0315, #1858).
`error_map_changes()` is a hot stream of the error map each update commits, and
`approve_error_stream()` delivers the persister's original `VmxError`. The
`errors()` and `error_map()` accessors keep their shapes. Rust `errors_changed()`
and `approve_errors()` are deprecated and keep sending. A denied Rust form names
its component on `FormReverted`. The spec version stays at 3.30.0, and no
conformance ID changes.

v3.30.0 also specifies the `NotificationVM` change stream and tick interval
(ADR-0316, #1859, `NOTIF-025`). `PropertyChanged` names each changed property,
and a positive `TickInterval` raises `RemainingTime` and `Opacity` at each decay
tick; the default is no tick. Chapter 16 §6 states both. ADR-0009 §2.9 records
the helper visibility of each flavor and the `IsResolved` value of a VM built
after its notification resolved. The spec version stays at 3.30.0.

v3.30.0 also gives the Rust, C# and Swift hubs a per-hub switch for the
development drain bound, as Python and TypeScript have (ADR-0317, #2502,
`HUB-015`). Defaults are unchanged.

ADR-0318 records that Rust view-models take the concrete `MessageHub` and that
Rust has no message-hub trait (#1845). The spec version stays at 3.30.0, and no
conformance ID changes.

ADR-0319 extends ADR-0072 with a dismissal signal that fires inside `Dismiss` on each library modal (`DIA-014` and `DIA-015`).

ADR-0321 makes the Rust token pager loaders return `VmxResult`, so a failed fetch fails through the load and refresh commands (`COL-094`, #1894). `refresh()`, `load_next()` and `load_more()` return the failure instead of discarding it, and a loader panic resumes on the caller of `refresh()` and `load_next()`. The other flavors do not change, and the spec version stays at 3.30.0.

v3.30.0 also records that Rust messages share the sender name as `Arc<str>` and carry a property name as `Cow<'static, str>` (ADR-0322, #2501). No conformance ID is added.

v3.30.0 also adds a sender-keyed route to the library message hubs, which the sender-scoped helpers use (chapter 03 §3.7, ADR-0323, `HUB-016` and `HUB-017`).

v3.30.0 also adds `SelectionSet<TKey>`, a keyed multi-selection with one change per operation (ADR-0324, #1643, `COL-095`..`COL-097`).

v3.30.0 also gives view-model constructors the builder's option names (chapter 10 §7.1, ADR-0325, #1593). Python, TypeScript and Swift keep the old constructor names as deprecated aliases until their next major versions. A constructor without children builds an empty container; the builder and the options form still require `Children`.

v3.30.0 also records a disposition for seven parallel construction paths (ADR-0327, #1586). Python `from_many`, TypeScript `fromMany`, C# `FromMany`, the C# public command-builder constructors and Swift `FormVMBuilder.withDefaultServices()` are deprecated; no chapter text changes.

v3.30.0 also records how a consumer view-model is constructed (ADR-0326, #1583).
A subclass with its own options uses its own constructor. VMx adds no factory
setter on the library builders and no builder base class, and ADR-0035 deferred
item MT1 is closed as not adopted. No chapter text or conformance ID changes.

v3.30.0 also lets the TypeScript generic builder entries take the type-carrying setter values as optional arguments, so the compiler infers the type arguments (ADR-0328, #1584).

v3.30.0 also adds the fluent helper `WithParameter` (ADR-0329, #1842, `CMD-026`): a parameterless relay command over a parameterized command and a parameter source, which every wrapper accepts.

v3.30.0 also adds a blocked reason beside `CanExecute` for relay and async commands (ADR-0330, #616, `CMD-027`..`CMD-028`).

v3.30.0 also makes the command wrappers forward the blocked reason (ADR-0331, #616, `CMDD-021`..`CMDD-022`).

v3.30.0 also names the Swift accessor of the six shared null-object and dispatcher values `shared`; `INSTANCE` stays as a deprecated alias (ADR-0348, #1948).

v3.30.0 also adds `FormVM` reset, which replaces the model and the snapshot without persisting (ADR-0332, #617, `FORM-047`..`FORM-050`).

v3.30.0 also adds first, last and wrap to the filtered composite cursor (ADR-0333, #620, `COMP-062`..`COMP-065`).

v3.30.0 also adds `IsApproving` and `TryApproveAsync` to `FormVM` (ADR-0334, #365, `FORM-051`, `FORM-052`).

v3.30.0 also adds a typed value stream of one view-model property that starts with the current value (ADR-0335, chapter 05 §2.4, `CVM-014`, `CVM-015` and `CVM-016`).

v3.30.0 also adds an initial value to `AsyncResourceVM`: a seeded constructor starts in `Ready` without a load, and the seed is an accepted value for retention and cleanup (ADR-0336, #2178, `ARES-018` and `ARES-019`).

v3.30.0 also makes the materialized state of a `HierarchicalVM` public in every flavor: `IsChildrenMaterialized` reports whether a node holds a child cache, and `MaterializedSubtree()` lists the node and its materialized descendants without calling a children factory (ADR-0337, #2180, `HIER-050` and `HIER-051`).

v3.30.0 also lets a writable modeled leaf take an optional model equality, `equals(current, candidate)`, on its constructor, options and builder paths. An assignment that the equality reports equal stays silent: no model or hint change, no notification and no `OnModelChanged` call. Without the option the flavor's default equality applies, and Rust keeps the model type's `PartialEq` (ADR-0338, chapter 05 §3.4, `CVM-017`).

v3.30.0 also adds `SetExpanded(value)` to `ExpandableState` in every flavor, which sets the expansion from a Boolean and behaves as `Expand()` or `Collapse()` (ADR-0339, `EXP-010`).

v3.30.0 also lets the list hooks of `@thekaveh/vmx-react` render at most once per animation frame with `{ schedule: "frame" }` (ADR-0340, #1662). No conformance ID is added.

v3.30.0 also records that `@thekaveh/vmx-react` binds hub-less state with `useObservableState` and accepts `null` sources (ADR-0341, #1663). No conformance ID is added.

v3.30.0 also lets the TypeScript `isPropertyChanged`, `isCollectionChanged` and `isConstructionStatusChanged` predicates match a message from a second package copy by its exact own fields, and routes `whenPropertyChanged`, `propertyValueChangedMessagesFor`, the testing recorders and the DevTools classifier through them (ADR-0342, #1666). No conformance ID is added.

v3.30.0 also adds `queuedCount`, `foregroundQueuedCount` and `backgroundQueuedCount` to the TypeScript and Swift `ManualDispatcher`, and VMx adds no message script, quiescence assert or dialog double (ADR-0343, #1670).

v3.30.0 also adds the informative Python helper `messages_of(hub, message_type)`, a typed stream of one message class on the hub (chapter 03 §7.5, ADR-0347, #1582). The other flavors keep their idioms, and no conformance ID is added.

v3.30.0 also makes a change to `spec/fixtures/lifecycle-transitions.json` need an ADR, as a chapter change does (ADR-0350, #1787). The other three fixtures stay exempt; no chapter, conformance ID or flavor changes.

v3.30.0 also records the release-prep decisions for the Rust package (ADR-0246):
the packaged `vmx-rs` README and CHANGELOG are corrected before the
`rust-v0.37.0` tag. These are release-process records, and they add no behavior
and no conformance ID.

v3.30.0 also records that Python ships a `vmx.testing` module and that C#, Swift and Rust have no testkit until two consumers need one (ADR-0351, #367).

v3.30.0 also records a bounded differential-trace pilot for lifecycle transitions and serviced collections, run by Python and TypeScript only, with a stop rule (ADR-0352, #368).

v3.30.0 also records that VMx adds no typed operation type; native async functions pass results between steps (ADR-0353, #369).

v3.30.0 also makes a `DecoratorCommand` keep its inner command's failure when the post-action also fails, and states that the post-action of an asynchronous inner runs when the operation starts (ADR-0354, #370, `CMDD-023`).

v3.30.0 also makes C# command wrappers attach to their inner commands only while observed, so an undisposed wrapper is collectable (ADR-0355, #371).

v3.30.0 also records that VMx adds no decorator gate helper; a relay command with triggers gates a borrowed command on an input outside the reactive graph (ADR-0356, #372).

v3.30.0 also records that VMx adds no typed tuple or record helper for DerivedProperty; more than five typed sources use the combine-latest recipe (ADR-0357, #373).

v3.30.0 also makes a failing `DerivedProperty` transform or source keep the last value and stay subscribed, with the failure on the stream-fed route, and adds the comparer recipe; no factory takes a comparer (ADR-0358, #374, `DPROP-015`, `DPROP-016` and `DPROP-017`).

v3.30.0 also records that VMx adds no builder diagnostics API and that a reusable builder recipe is a plain function (ADR-0359, #375).

v3.30.0 also records that async commands get no admission-policy API: drop stays the only rule, results restart through AsyncResourceVM, and queue-latest is a recipe (ADR-0360, #376).

v3.30.0 also records that a confirmation that must run once at a time is asked inside an AsyncRelayCommand task, and that ConfirmationDecoratorCommand is unchanged (ADR-0361, #377).

v3.30.0 also adds a value-or accessor to async resource states (chapter 23 §2, ADR-0362, `ARES-020`): C# `ValueOr`, Python `value_or` and TypeScript `asyncResourceValueOr`. Swift and Rust keep their optional accessors. No map, match or combine helper is added.

v3.30.0 also records that FormVM validation stays synchronous and that an asynchronous field check is a checked recipe (ADR-0363, #379). No conformance ID is added.

v3.30.0 also records that FormVM ships no per-field dirty, touched or draft state and that a field-state recipe covers it (ADR-0364, #380). No conformance ID is added.

v3.30.0 also records that VMx ships no validation-rule combinators and that rule helpers are a checked recipe in TypeScript and Python (ADR-0365, #381). No conformance ID is added.

v3.30.0 also records that VMx ships no schema-to-FormVM adapter and that a Standard Schema model validator is a checked recipe (ADR-0366, #382). No conformance ID is added.

v3.30.0 also records that VMx ships no draft persistence adapter and that draft autosave is a checked recipe (ADR-0367, #383). No conformance ID is added.

v3.30.0 also records that VMx ships no undo and redo history service; an editor keeps its own history, shown as a checked recipe. It amends ADR-0051 §2.6 (ADR-0368, #384). No conformance ID is added.

v3.30.0 also records that VMx ships no optimistic-mutation adapter and that a revision-checked rollback is a checked pattern (ADR-0369, #385). No conformance ID is added.

v3.30.0 also records that VMx ships no query-cache adapter and that a TanStack Query cache behind an AsyncResourceVM loader is a checked recipe (ADR-0370, #386). No conformance ID is added.

v3.30.0 also records that VMx ships no request-sharing helper; loaders share an in-flight request with per-caller cancellation, as a checked TypeScript recipe shows (ADR-0371, #387). No conformance ID is added.

v3.30.0 also records that VMx ships no retry or timeout wrapper; a loader that is safe to repeat retries with DelayedTask on the injected scheduler, as a checked TypeScript recipe shows (ADR-0372, #388). No conformance ID is added.

v3.30.0 also records that VMx ships no streaming resource type; streamed results bind to a component view-model, where Stop keeps the partial result, as a checked TypeScript recipe shows (ADR-0373, #389). No conformance ID is added.

v3.30.0 also records that `TokenPagedComposition` gets no keyed reconciliation; a fetch function that sees repeated records skips loaded keys, as a checked TypeScript recipe shows (ADR-0374, #390). No conformance ID is added.

v3.30.0 also records that VMx ships no windowed-activation package; a host passes its active keys to an application helper that constructs, reuses and disposes view-models, as a checked TypeScript recipe shows (ADR-0375, #391). No conformance ID is added.

v3.30.0 also records that VMx ships no activation lease API; a host adapter counts the views of a view-model to construct and destruct it, as a checked TypeScript recipe shows (ADR-0376, #392). No conformance ID is added.

v3.30.0 also records that the Swift flavor ships no Observation bridge product; apps that use Observation bind with the `ObservableObject` adapter recipe (ADR-0377, #393). No conformance ID is added.

v3.30.0 also records that VMx ships no Svelte adapter package; the checked recipe stays the supported binding (ADR-0378, #395). No conformance ID is added.

v3.30.0 also records that VMx ships no Solid adapter package; the checked recipe, with fixed inputs, stays the supported binding (ADR-0379, #396). No conformance ID is added.

v3.30.0 also records that VMx ships no Angular adapter package or recipe until an Angular consumer exists (ADR-0380, #397). No conformance ID is added.

v3.30.0 also records that the C# flavor ships no host dispatcher package; `RxDispatcher.CreateForCurrentContext()` on the UI thread is the WPF, Avalonia and MAUI view-model dispatcher (ADR-0381, #398). No conformance ID is added.

v3.30.0 also records that the C# flavor ships no source generator for now; the registered-state helpers come first (ADR-0382, #399). No conformance ID is added.

v3.30.0 also records that the Swift flavor ships no macros for now; the registered-state property wrappers come first (ADR-0383, #400). No conformance ID is added.

v3.30.0 also records that the Rust flavor ships no executor bridge; the `Dispatcher` and `Scheduler` traits are the seams, and the per-run worker threads are a documented limit (ADR-0384, #401). No conformance ID is added.

v3.30.0 also records Python host-loop ownership: `RxDispatcher.asyncio(loop)` is the borrowed-loop API, the shared fallback loop lives for the process, and thread-free hosts await the async entry points on a loop they own (ADR-0385, #402). No conformance ID is added.

v3.30.0 also records that navigation stays an application concern: VMx adds no navigation type or router package, and the `DiscriminatorVM` page documents routes and leave guards (ADR-0386, #403). No conformance ID is added.

v3.30.0 also records that URL state binding stays outside VMx packages until two consumer pilots converge on one transport contract (ADR-0387, #404). No conformance ID is added.

v3.30.0 also records that VMx ships no statechart package; XState binds to a view-model through a checked TypeScript recipe (ADR-0388, #405). No conformance ID is added.

v3.30.0 also records that VMx ships no reducer type or store adapter; reducer-style view-models with effects are a checked TypeScript recipe on `ComponentVMOf` (ADR-0389, #406). No conformance ID is added.

v3.30.0 also records that VMx adds no cross-flavor view-model diagnostics; a test finds unowned view-models by comparing the hub's live set with a walk from the roots (ADR-0390, #407). No conformance ID is added.

v3.30.0 also records that VMx adds no telemetry hooks; applications trace resource loaders and command tasks with wrappers, as a checked TypeScript recipe shows (ADR-0391, #408). No conformance ID is added.

v3.30.0 also records that VMx ships no replay facility; a test replays a reducer-style view-model by folding its reducer over recorded actions (ADR-0392, #409). No conformance ID is added.

v3.30.0 also records that offline and sync presentation stays with the storage engine and the application; an app presents sync state with the connection-state pattern (ADR-0393, #412). No conformance ID is added.

v3.30.0 also records that focus requests are an app-owned recipe, not a VMx intent type, and documents the recipe (ADR-0394, #413). No conformance ID is added.

v3.30.0 also names Rust `ForwardingCompositeVm` in chapter 13 §4: it lists the children of the composite it wraps, so a tree walk crosses it (ADR-0395, #2390). The code shipped with #2312, and no conformance ID changes.

v3.30.0 also amends ADR-0282 rule 4: a modeled setter publishes `ModeledHint` when the committed hint differs from the last hint published, so a nested assignment that keeps the hint publishes it once (ADR-0396, #2737). CVM-013 gains a case; no conformance ID is added.

v3.30.0 also adds `ChangeSet.Pending` and `SelectionSet.Changed` to the chapter 03 §3.6 channel list, and makes a `ChangeSet` mark or disposal and a `SelectionSet` operation or disposal call-fed, so one failing subscriber no longer stops the others (ADR-0398, `COL-098`, #2783).

v3.30.0 also records that Rust getters of private change channels return subscribe-only handles: `MessageStream` for a hub and `ReadOnlyValueStream<T>` for a typed stream, so a caller can subscribe but cannot send or dispose. Triggers and derived-property sources accept either form; the `hub()` getters are unchanged (ADR-0399, #1846). No conformance ID is added.

v3.30.0 also records that a tree node can also be one composite's child and its `Current`, with the tree link non-owning, and that `walk` yields a node once per path (ADR-0401, #1960, `HIER-052`, `UTIL-005`). No library behavior changes; Rust refuses the add.

v3.30.0 also states one child rule for the tree walks: a view-model that is not a container or `HierarchicalVM` contributes children only through its flavor's tree-children hook, Swift gains the public `TreeChildrenProviding` protocol, and the aggregate accessor `components()` is not a hook. Python reads `components()` only from VMx aggregates; TypeScript keeps that route until 4.0 (ADR-0402, ADR-0009 §2.47, #1612, `UTIL-006`).

v3.30.0 also makes member registration refuse a view-model that has a container parent or another owner, and an owner above the registering view-model; a repeat keeps one registration (ADR-0403, #1961, `LIFE-025`).

v3.30.0 also makes the Python `HierarchicalVMBuilder.build()` require `vm_factory`, as C#, TypeScript and Swift do (chapter 18 §2.1, ADR-0404, #1592, `HIER-015`). Before, it fell back to `HierarchicalVM`.

v3.30.0 also makes the Python parameterized command take a parameter of type `T` with no default, as the spec states and the other flavors do (ADR-0405, #1594). No spec text changes.

v3.30.0 also lets a caller post a notification from synchronous code: `Post` needs no running event loop or async runtime, and the notification is pending when the call returns. Python `post` returns `NotificationFuture`, which can be awaited on any running loop or read with `result(timeout)`, instead of `asyncio.Future` (ADR-0406, #1857). `NOTIF-027` covers the rule in every flavor.

v3.30.0 also makes a fixed aggregate slot refuse a view-model that another view-model registered as its member; a failed population no longer disposes such a member (ADR-0407, #1961, `AGG-009`).

v3.30.0 also amends ADR-0266 item 7: when the operation that ends a membership transaction fails, a failure of the batch `Reset` deferred behind it goes to the stream-fed route of chapter 03 §3.6 rule 4, so Python logs it and TypeScript reports it (ADR-0408, #2592). `COMP-066` and `GRP-019` are added.

v3.30.0 also gives Swift a reporting route for a failed background construct or destruct hook: `ComponentVMBase.backgroundErrors` sends the hook error once after the foreground rollback, and the forwarding decorators return the wrapped VM's publisher (ADR-0409, #2593). Chapter 02 §2.5 and chapter 11 §2 and §4 replace the Swift limitation, and ADR-0109 records it as lifted. No conformance ID is added.

v3.30.0 also amends ADR-0303 §2 item 2: a `Reset` whose cleanup callback starts an operation or disposes the resource publishes nothing further, so observers get one `State` change per state change (chapter 23 §4, ADR-0410, #2747). C# and Swift gain the guard that Python, TypeScript and Rust already had. The new ID is `ARES-021`.

v3.30.0 also amends ADR-0280 §2 item 3: the C# `VMx.Notifications` package, which calls `VMx` internals, packs its `VMx` dependency as `[3.30.0, 4.0.0)`, a range that ends before the next VMx major, and each VMx major needs a `VMx.Notifications` release built against it (ADR-0411, #2779). No conformance ID is added.

v3.30.0 also records that root view-model builders keep an explicit dispatcher; a host applies its hub and dispatcher with a composition-root helper (ADR-0412, #144). No conformance ID is added.

v3.30.0 also records that TypeScript 4.0 declares `ICommandOf<in T>` and `RelayCommandOf<in T>`, and that 3.x keeps its declarations (ADR-0413, #1985). No behavior changes in this release on account of it.

v3.30.0 also records that `DerivedProperty` keeps a push-only contract, with no pull recompute and no `model` alias; a refresh source covers inputs that are not streams (ADR-0414, #142). No conformance ID is added.

v3.30.0 also records that the `DiscriminatorVM` modal stack stays key-only; a consumer keeps per-modal data in its own frame array (ADR-0415, #143). No conformance ID is added.

v3.30.0 also records in chapter 04 §10.1 that `AsyncRelayCommand` has no typed-parameter variant and ignores a passed parameter, as `RelayCommand` does; an async action with an argument uses a per-item view-model's own command (ADR-0416, #1595). No conformance ID is added.

v3.30.0 also records that VMx adds no hook before the dispose cascade; construct-scoped reaction teardowns (ADR-0237) and members cover that need (ADR-0417, #1613). No conformance ID is added.

v3.30.0 also records that VMx adds no disposed predicate; an async method compares the public status with `Disposed` after each await, and the lifecycle docs show the check in five flavors (ADR-0418, #1614). No conformance ID is added.

v3.30.0 also records that VMx adds no drain before dispose; an owner keeps the awaitables it starts, cancels them, awaits them, then disposes, as a checked Python recipe shows (ADR-0419, #1616). No conformance ID is added.

v3.30.0 also records that VMx adds no foreground-hop helper; the services page shows, per flavor, how a view-model schedules its post-await state change on the foreground and skips it once disposed, with the Swift bridge as a checked snippet (ADR-0420, #1621). No conformance ID is added.

v3.30.0 also records the rejection of an `ObservableList` range append and capacity bound, with recipes in the docs (ADR-0421, #1633). No conformance ID is added.

v3.30.0 also records that VMx adds no `NotificationListVM` and writes seven rules for an application-owned notification list into the chapter 16 §8.1 recipe, with no conformance ID (ADR-0422, #1639).

v3.30.0 also records that VMx ships no key-binding table package; key bindings stay in the host application, next to its action ids (ADR-0423, #1646). No conformance ID is added.

v3.30.0 also records that VMx ships no job item, job queue or progress view-model; the state-helpers page documents the progress-item rules as a recipe (ADR-0424, #1647). No conformance ID is added.

v3.30.0 also records that VMx adds no `CompositeVM` leave guard or asynchronous `IClosable`; the composite-family page documents a guarded-selection recipe (ADR-0425, #1648). No conformance ID is added.

v3.30.0 also states in chapter 00 §2 what "persistence" covers: storage, wire formats and a general capture and restore contract on view-models (ADR-0426, #1649). No conformance ID is added.

v3.30.0 also states that a `CompositeCommand` does not wait for an asynchronous child, and records that ordered async steps use one async command that awaits each step (ADR-0427, #363). No conformance ID is added.

v3.30.0 also records the adoption of the optional `@thekaveh/vmx-vue` adapter package, versioned independently (ADR-0428, #394). No conformance ID is added.

v3.30.0 also makes the Python shared background loop public as `vmx.submit_background` (ADR-0429, #574). Its lifetime, recorded in ADR-0385, does not change, and no conformance ID is added.

v3.30.0 also records that VMx ships no agent or script tool surface over the view-model tree; the TypeScript devtools bridge stays read-only (ADR-0430, #1650). No conformance ID is added.

v3.30.0 also points awaited, confirmed Save and Delete commands on each item from chapter 06 §7 to an `AsyncRelayCommand` per item; `ModeledCrudCommands` stays synchronous (ADR-0431, #1652). No conformance ID is added.

v3.30.0 also records that `HierarchicalVM` gains no insert or move member; a checked TypeScript recipe reorders siblings and keeps the selection (ADR-0432, #1655). No conformance ID is added.

v3.30.0 also records that `HierarchicalVM` gets no structural batch scope and no membership source; a bulk load goes through the children factory and one `InvalidateChildren` (ADR-0433, #1656). No conformance ID is added.

v3.30.0 also records that `HierarchicalVM` gets no keyed index or tree reconcile; a checked TypeScript recipe reloads a tree by key and keeps node instances (ADR-0434, #1657). No conformance ID is added.

v3.30.0 also records that VMx ships no tree-inherited value helper; a node reads such a value through `Path`, as a checked TypeScript recipe shows (ADR-0435, #1659). No conformance ID is added.

v3.30.0 also records that a browser React host builds its view-models on `RxDispatcher.default()` (ADR-0436, #1664). The React flagship and the TypeScript starters wire it, and the unwired flagship `ReactDispatcher` is removed. No conformance ID is added.

v3.30.0 also records that VMx ships no Textual adapter package yet, and the Textual showcase adapter gains `BindingOwner`, a mixin that disposes a widget's bindings at unmount (ADR-0437, #1668). No conformance ID is added.

v3.30.0 also records that VMx ships no consumer analyzer rule set yet; the anti-pattern catalog is the guidance, and review finds the shapes (ADR-0438, #1684). No conformance ID is added.

v3.30.0 also records that VMx ships no project-inspection command; the installation page gives the Python import rule and the npm one-copy check (ADR-0439, #1685). No conformance ID is added.

v3.30.0 also records that the Rust streams get no time operators; a Rust view samples a stream with one `DelayedTask`, as a checked recipe for high-rate series shows (ADR-0440, #1711). No conformance ID is added.

v3.30.0 also records that VMx adds no active-path helper beside `TreeSelection`; checked TypeScript recipes show a branching conversation and an out-of-order tool-call trace on `HierarchicalVM` (ADR-0441, #1712). No conformance ID is added.

v3.30.0 also records that the flagship scenario format stays separate from the consumer-conformance schema, and that the in-repository flagships are not independent consumers for ADR-0102 §2.4 (ADR-0442, #1717). No conformance ID is added.

v3.30.0 also makes the filtered cursor policy `PreserveIfVisible` a deprecated alias of `Clear`, which it already matched in every flavor, and states that `SnapToFirst` selects the first visible item at each recompute while current is null (ADR-0443, #1764, `COMP-033`).

v3.30.0 also makes each `FileFilter.extensions` element a wildcard pattern such as `*.png`, makes an empty list mean no restriction, and names the pick result a string (chapter 19 §2, ADR-0444, #1776). The Rust documentation and test now use the pattern form. No flavor changes its behavior, and no conformance ID is added.

v3.30.0 also records that an aggregate slot factory returns a new instance on every construct, and that VMx adds no held-member aggregate path (ADR-0445, #1904). No behavior changes, and no conformance ID is added.

v3.30.0 also records that conformance clauses stay reviewer-checked: the pull-request template asks for a test that asserts each new or changed `**Then**` or `**And**` clause in every flavor, and the gates stay at the level of IDs (ADR-0446, #1970). No conformance ID is added.

v3.30.0 also records that `TreeSelection` keeps one root; several top-level nodes share a hidden root node (ADR-0447, #2283). No conformance ID is added.

v3.30.0 also records that C# derived values bind through the `INotifyPropertyChanged` of the view-model; `DerivedProperty<T>` gains none (ADR-0448, #1672). No conformance ID is added.

v3.30.0 also adds `ChoiceState`, which holds one value among a fixed list, with a change stream, a select command and one row per option, in every flavor (chapter 14 §5, ADR-0449, #2181, `CHOICE-001`..`CHOICE-005`).

v3.30.0 also adds `Values` to `DerivedProperty`, which replays the current value to each new subscriber and then delivers each later value in the order in which the property stored it (chapter 15 §4.3, ADR-0450, #364, `DPROP-018`..`DPROP-020`).

v3.30.0 also adds a keyed reconcile helper for the shared VM collection capability: it applies a snapshot of items to a composite or a group by key, in one batch, and disposes the children that it removed (chapter 06 §4.5, ADR-0451, #578, `COMP-067`..`COMP-069`).

v3.30.0 also adds `KeyedCompositeVM`, a composite that opens one child per key and ends or keeps the previous one (chapter 06 §10, ADR-0452, #618, `KEYED-001`..`KEYED-005`).

v3.30.0 also records that VMx ships no choice modal type: an N-way choice is a `ModalVM<T>` whose result is the chosen value, plus one select command (ADR-0453, #619). No conformance ID is added.

v3.30.0 also adds `Restore(items, nextToken)` and `Reset()` to `TokenPagedComposition`: the first installs saved items and their token without a fetch, and the second returns to the never-loaded state. Both supersede a load or refresh in flight (ADR-0454, #1624, `COL-099`, `COL-100`, `COL-101`).

v3.30.0 also records the rejection of a token-pager status and error; the docs show a command-based recipe instead (ADR-0455, #1626). No conformance ID is added.

v3.30.0 also records that VMx ships no labelled command record such as `ActionVM`; the command families page shows the record that an application keeps for itself (ADR-0456, #1644). No conformance ID is added.

v3.30.0 also makes the child rule of the tree walks a public accessor, which lists the children that `walk` visits below one node: C# `Tree.ChildrenOf`, Python `children_of`, TypeScript and Swift `childrenOf`, and Rust `TreeNodeRef::try_children_nodes` (chapter 13 §2.1, ADR-0464, #1653, `UTIL-007`).

v3.30.0 also states that `ViewModelType` only describes a view-model's kind. A view-model that is not a read-only component, aggregate, group or composite reports `Component`, including a `HierarchicalVM` node and an `AsyncResourceVM`, and `FormVM` is not a component (chapter 01 §1 and §1.3, ADR-0465, #1654, `HIER-053`, `ARES-022`). The C# component base now supplies `Component`; no other flavor changes its library.

v3.30.0 also records that VMx ships no dense numeric column or entity table; a checked TypeScript recipe keeps large entity sets in an application store with a `ChangeSet` (ADR-0457, #1660). No conformance ID is added.

v3.30.0 also records that `@thekaveh/vmx-react` ships no modal host; the React guide states when a host queues dialog requests and when it stacks them, and shows a checked stack on `ModalVM.dismissed` (ADR-0458, #1665). No conformance ID is added.

v3.30.0 also records that VMx ships no 3D scene package. A 3D host keeps the state that its renderer can compute again, and its scene view-models hold authored and chosen state (ADR-0459, #1687). No conformance ID is added.

v3.30.0 also records that VMx ships no playback clock type; a tick clock reads the injected scheduler, as a checked TypeScript recipe shows (ADR-0460, #1694). No conformance ID is added.

v3.30.0 also records that VMx ships no node-graph view-model family; nodes, ports, edges and groups are data rows, as a checked TypeScript recipe shows (ADR-0461, #1701). No conformance ID is added.

v3.30.0 also records that the conformance catalog gets no JSON export and no named profiles; tools read the catalog through `tools/conformance_markers.py` (ADR-0462, #1716). No conformance ID is added.

v3.30.0 also records four admission gates for a new flavor, a ranking of Dart, Kotlin and C++, and the maturity stages of a flavor, and declines a sixth flavor for now (ADR-0463, #1726, #414, #1727). No conformance ID is added.

v3.30.0 also states hub disposal in chapter 03 §3.8 and the disposal of an in-flight `AsyncRelayCommand` in chapter 04 §10.6, and maps `DISP-003` and `DISP-002` to them (ADR-0466, #1756). No behavior changes, and no conformance ID is added.

v3.30.0 also clarifies that the `IAsyncCommand` contract of chapter 04 §10.1 is a public type in C#, TypeScript and Swift only; Python and Rust ship the concrete `AsyncRelayCommand` (ADR-0467, #1844). No conformance ID is added.

v3.30.0 also adds one awaitable to `AsyncRelayCommand` that waits until the run in flight has settled, `WhenIdleAsync`, `when_idle` or `whenIdle`, in every flavor (chapter 04 §10.7, ADR-0468, #1617, `CMD-029`, `CMD-030`).

In Python, a lifecycle call from another thread waits while the last transition publishes its settled status (chapters 02 §2.4 and 03 §4.1, ADR-0469, #2850).

In Rust, a tree attach refuses a node that a container holds, and the node keeps its container (chapter 18 §10, ADR-0470, #2981).

In Python, `ModalVM`, `FilteredCompositeVM`, `ScoredFilteredCompositeVM` and `DiscriminatorVM` support the `with` statement too (ADR-0471, #3001).

In `@thekaveh/vmx-react`, `useVmCollection` accepts `null` too (ADR-0472, #2999).

v3.30.0 also makes the TypeScript hub deliver the current message to every subscriber before a disposal inside a delivery completes the stream, as the other four flavors do (chapter 03 §3.8, ADR-0473, #3153, `HUB-018`).

v3.30.0 also makes `ExpandableState` deliver a change that a subscriber makes after the value in progress has reached every subscriber, as `ChoiceState` does (chapter 05 §8, ADR-0474, #3150, `EXP-011`).

v3.30.0 also records that the Python `ManualDispatcher` of `vmx.testing` reports `queued_count`, `foreground_queued_count` and `background_queued_count`, as the other manual dispatchers do (ADR-0475, #2996). No conformance ID is added.

v3.30.0 also states that the failed fetch of a token-pager run that a later load or refresh superseded takes the failure route of its own command (chapter 21 §6.2, ADR-0476, #3152, `COL-102`). No library changes.

v3.30.0 also makes a Rust filtered view keep its previous comparer when a comparer panics in `set_order`, as C#, Python and TypeScript do (chapter 06 §9, ADR-0477, #3149, `COMP-059`). Six catalog entries now mark the clauses that a flavor cannot test.

v3.30.0 also gives the typed property stream a threading rule: a subscription delivers one value at a time and no older value after a newer one, and its last value equals the property when no notification is in progress (chapter 05 §2.4 rule 8, ADR-0478, #3025). No conformance ID is added.

v3.30.0 also records that a command can be disposed inside an evaluation frame of registered reactive state, also from its own predicate, as chapter 04 §8.4 says (ADR-0479, #3098). No conformance ID is added.

v3.30.0 also records that a later task of the development diagnostics waits 100 ms on the default scheduler of C#, Python and Rust, so a check does not run between two statements of the caller (ADR-0480, #3103). No conformance ID is added.

v3.30.0 also records that a forwarding decorator is a source of its own for `read(source, name)`, so its announcement of a name does not count as a change of the wrapped property (ADR-0481, #3100). No conformance ID is added.

v3.30.0 also records that the `vmx-rs` README names the crates.io install only from publish day on; the text that merged early is withdrawn (ADR-0482, #2979). No behavior changes, and no conformance ID is added.

v3.30.0 also states in chapters 03, 04, 05 and 15 what ADR-0338, ADR-0358, ADR-0399 and ADR-0408 decided (ADR-0483, #3006). No conformance ID is added.

v3.30.0 also records that the constructed-kind reactions of a container start before its construct commit step, and that this step commits the native nodes `status` and `isConstructed` (ADR-0484, #3099). No conformance ID is added.

v3.30.0 also records that a value read inside an open batch or change scope can be stale after it, and that a hub batch goes outside a collection batch (ADR-0485, #3097). No conformance ID is added.

v3.30.0 also records that the filtered view, the tree selection, the modal and the notification view-models have native nodes in all five flavors, and which VMx internals `VMx.Notifications` may call for them (ADR-0486, #3105). No conformance ID is added.

v3.30.0 also gives every flavor one rule for a lifecycle call while a settled status is delivered: an observer cannot start the next transition from inside the delivery, and a call from another thread waits until the transition has ended (chapter 02 §2.4, ADR-0487, #3162, `LIFE-026`).

v3.30.0 also states the full dispose order in chapter 02 §7, places the dispose hook after the `Disposed` publication in §2.2, and names the exceptions to the §2.1 predicate rule and to invariant 4 (ADR-0488, #1754). No conformance ID is added.

v3.30.0 also makes chapter 01 §1.2 describe the `Current` contract and point to chapter 06 §3 for its rules, and names the read-only leaf and the modeled composite in the naming table of chapter 01 §1.5 (ADR-0489, #1757). No conformance ID is added.

v3.30.0 also corrects chapters 02 to 06, 10 and 11: two section references, three examples that named members that no flavor ships, and three statements that omitted facts. The chapters now cite the ADR of a decision instead of a `VMX-NNN` ID (ADR-0490, #1758). No conformance ID is added.

v3.30.0 also states that a `Status` change sends no hub `PropertyChangedMessage`, and chapter 03 §4 points to chapter 11 §3 for the thread of a notification instead of restating the rule (ADR-0491, #1759). No conformance ID is added.

v3.30.0 also rewrites chapter 11 §3. VMx publishes property, collection and `IsCurrent` notifications on the changing thread, and delivers only four listed notifications on the foreground. A consumer mutates a composite or a group on the foreground (ADR-0492, #1765). No conformance ID is added.

v3.30.0 also states that every aggregate `construct()`, not only `reconstruct()`, runs the population transaction, so a slot instance read before a `construct()` is `Disposed` after it (Rust: lazy slots only; chapter 08 §2, ADR-0493, #1766, `AGG-010`). Chapters 06, 07 and 08 no longer say that a child's `construct()` always completes first, that containers drive their children sequentially, or that a group has no selection commands.

v3.30.0 also states each flavor's capability test in chapter 14 §4, with the TypeScript `declareCapabilities` rule that `walkExpanded` follows, and the constructor arguments of `SearchableState` in chapter 06 §8 (ADR-0494, #1768). No conformance ID is added.

v3.30.0 also replaces the `DoGet…` hooks of chapter 09, which no flavor has, with the override surface of each flavor for both forwarding decorators, and states that Swift decorators cannot override `name` or `hint` (ADR-0495, #1769). No conformance ID is added.

v3.30.0 also states the collection-change events of an index replacement in a composite or a group: a `Remove`, then an `Add`, at the same index in every flavor (chapter 06 §4, ADR-0496, #1770, `COMP-070`). Rust published one `Replace`; it now publishes the pair.

v3.30.0 also defines `RemoveChild` and `ReparentChild` in chapter 18 §2 and §7, and states the `Index` of each `TreeStructureChangedMessage` in §8. `HIER-011` also checks the index and the removal of a node that is not a child (ADR-0497, #1773). No conformance ID is added.

v3.30.0 also states that the modal calls of `DiscriminatorVM` emit the new key only when it changes, and that `ActiveChanged` does not replay (chapter 22 §2 and §3, ADR-0498, #1774, `DISC-010`). `DISC-010` also checks that disposal completes the stream once.

v3.30.0 also makes a duplicate `Post` of a pending notification a normative join of the first waiter, as every flavor already did (chapter 16 §2.1, ADR-0499, #1775, `NOTIF-028`). Chapter 16 also names Rust `pending_changed()` in §2, requires `make_confirm` in §4, and draws the §6.1 decay from time 0.

v3.30.0 also corrects chapter 18: §3 says that only an eager node constructs its children, §5 defers a time-to-live refresh without the old reason, §7 names the properties that publish `PropertyChangedMessage`, and §10.2 cites chapter 03 §3.3. `HIER-010` names the C# hub name `"HierarchicalParent"` (ADR-0500, #1777). No conformance ID is added.

v3.30.0 also corrects `NULL-003`, which called `ILocalizer` a sub-package contract. `ILocalizer` and `IDialogService` are core contracts, covered by `LOC-002` and `DIA-005`. Chapter 17 lists the members that a localizer implements and the core package, per flavor (ADR-0501, #1778). No conformance ID is added.

v3.30.0 also names the Rust threads of `AsyncResourceVM` in chapter 23 §10: the waiting worker publishes `Loading`, the loader worker publishes the settled state, and a direct cancel or reset publishes on the caller's thread (ADR-0502, #1779). No conformance ID is added.

v3.30.0 also lists the local channels of `ObservableDictionary` per flavor in chapter 21 §4.1, with a table of the event of each mutation, and orders the hub message after the last local event that each flavor has (ADR-0503, #1780, `COL-022`). No conformance ID is added.

v3.30.0 also corrects chapter 21 and the catalog: §2.5 gives the notification order per collection type, §3.3 names `"Count"` as the one literal notification name, §5.1 and §6.1 show the page size and the page-equality hook with its defaults, and `COL-028`, `COL-071`, `COL-072` and `HUB-006` match the rules that they test (ADR-0504, #1784). No conformance ID is added.

v3.30.0 also states that a modeled composite calls `ChildrenModels` once per committed population, as the non-modeled composite calls its factory: a later construct or reconstruct keeps the children (chapter 06 §6, ADR-0505, #1896, `COMP-071`).

v3.30.0 also corrects chapter 10: it names the types without a builder, the child mapper of the modeled composite, the VM factory of `HierarchicalVM`, `AsyncRelayCommand`, seven more defaults and the public constructors beside the builder. `BLD-002` and `BLD-006` name the Rust builder error (ADR-0506, #1588). No conformance ID is added.

v3.30.0 also states the return values and shapes of chapter 21 without release words, drops two history clauses, the private dictionary storage names and the Rust locking steps, and says that no helper of the chapter implements `IFilterable<TItem>` (ADR-0507, #2572). No conformance ID is added.

v3.30.0 also removes release tags, history clauses and closed-issue citations from the spec chapters, except chapter 12, and labels the note in chapter 11 §4 as informative (ADR-0508, #1763). No rule changes, and no conformance ID is added.

v3.30.0 also makes `ValueChanged` of `DerivedProperty` and `ActiveChanged` of `DiscriminatorVM` deliver a change that a subscriber makes while it receives a value after that value has reached every subscriber, and makes a disposal inside a delivery drop the waiting change, as `ExpandableState` does (chapter 15 §4.3, chapter 22 §3, ADR-0509, #3262, `DPROP-021`, `DISC-011`).

v3.30.0 also makes a container add refuse an owner that sits under its member: the add walks the owner chain that member registration walks, through container parents, hierarchy parents and member owners (chapter 02 §7.1, ADR-0510, #3259, `LIFE-027`).
