# ADR 0002 — Rx is the reactive primitive

**Status:** Accepted (2026-05-19; §4 extended by ADR-0463)
**Spec version:** introduced in 1.0.0

## 1. Context

VMx is built around a hot stream of `IMessage` events (the message hub) and observable command triggers (`IObservable<Unit>` re-evaluating `CanExecute`). The legacy library used System.Reactive 2.2.5. We need a reactive primitive that is available, mature, and semantically consistent across C# (System.Reactive), Python (reactivex), and TypeScript (rxjs); future Kotlin / Swift flavors would need a comparable Rx port (see §4).

## 2. Options considered

1. **Native async/events first; optional Rx adapter package.** Core API uses C# `async`/`Task`/`IAsyncEnumerable`, Python `asyncio`/`AsyncIterator`, etc. A separate Rx adapter is published for users who want richer operators.
1. **A custom in-house observer abstraction (`IObservable<T>`-like) with no operator library.** Zero external dependencies, predictable cross-language behavior, but reinvents what Rx already provides.
1. **Standardize on Rx in every language.** System.Reactive (C#), reactivex (Python), rxjs (TypeScript), kotlinx.coroutines.flow or RxKotlin (Kotlin), Combine or RxSwift (Swift).

## 3. Decision

Option 3. Rx ports exist and are stable in every language we care about. The operator library (Where, Select, Throttle, ObserveOn, …) is industry-standard for reactive MVVM, and we get it for free in each flavor instead of re-implementing or omitting.

## 4. Consequences

- Every active language flavor depends on its language's Rx port (mandatory in `pyproject.toml` / `Directory.Packages.props` / `package.json`).
- A new language flavor cannot be added unless a comparable Rx port exists; this gate is the first check before a new flavor is considered. Languages without an Rx port (e.g., Rust, Go) require an ADR documenting the semantic mapping before they can join.
- Conformance tests pin Rx-specific semantics (hot streams, no replay, scheduler-aware delivery) so language ports cannot drift on these.
