# ADR 0412 — Root view-model builders keep an explicit dispatcher

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (teaching ADR; no code change)
- **Related:** [ADR-0003](0003-constructor-injection.md),
  [ADR-0035](0035-builder-audit-followthrough.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  #144, #690, #1602.

## 1. Context

- #144 asks for a library-owned default dispatcher on the builders, so that a
  host can call `services(hub)` with no dispatcher.
- ADR-0236 §2.3 rule 3 answers #144 for members: `member()` passes the owner's
  dispatcher. It leaves the default for root view-model builders open.
- The evidence is one public consumer. aws-tui has 46 `.services(` calls and
  one `RxDispatcher.immediate()` at its composition root. A private TypeScript
  consumer makes no `.services(` call.
- Chapter 11 §1 says there is no global dispatcher. The default dispatchers of
  chapter 11 §2 are host-bound: C# binds a `SynchronizationContext`, and Python
  binds an asyncio loop. A library default would have to be the immediate
  dispatcher, which runs background work inline and allows re-entrant
  emissions.
- C# already has `Services(IServiceProvider)` next to
  `Services(IMessageHub, IDispatcher)`. A one-argument `Services(IMessageHub)`
  would sit next to a one-argument overload with a different meaning.
- Rust composite, group and aggregate builders accept only `NullDispatcher`
  today (#1602).

## 2. Decision

1. Root view-model builders keep the two-argument `services(hub, dispatcher)`
   as the only services setter.
1. A host that builds many roots writes one small helper at its composition
   root that applies its own hub and dispatcher.
1. Members get the owner's dispatcher through `member()` (ADR-0236 §2.3), so no
   consumer passes a dispatcher to a member.

## 3. Consequences

- The builders and spec chapter 10 do not change.
  `Services(IMessageHub, IDispatcher)` stays a required builder field.
- The composition-root helper is the supported pattern. The services docs page
  shows it as a checked TypeScript recipe (§6.6.2.1).
- `withDefaultServices()` (TypeScript, Swift) and `with_default_services()`
  (Python) stay an explicit opt-in on the hierarchical builders (ADR-0035).
- #690 still removes the TypeScript `HierarchicalVM` fallback to
  `RxDispatcher.immediate()` in TypeScript 4.0.
- #144 closes as not planned.

## 4. Rejected alternatives

- A hub-only `services(hub)` with the immediate dispatcher as the default: it
  hides a scheduler choice. It contradicts chapter 11 §1 and the direction of
  #690.
- A hub-only form with each flavor's chapter 11 §2 default dispatcher: it binds
  to a thread or loop at build time. That fails in tests and headless code, and
  it differs per flavor.
- An ambient or global default dispatcher that the host sets once: chapter 11 §1
  and ADR-0003 (constructor injection) forbid ambient lookup.
- A services bundle object passed to builders: plan D19 declined it (ADR-0236
  §2.3 rule 3).
