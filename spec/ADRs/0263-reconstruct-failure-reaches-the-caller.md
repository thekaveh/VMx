# ADR 0263 — How a failed built-in reconstruct reaches its caller in Swift and Rust

- **Status:** Accepted
- **Date:** 2026-12-02
- **Spec version:** 3.30.0 (chapter 05 §5 and a new `CVM` conformance ID in the implementation pull request; this ADR changes no spec text)
- **Related:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md), [ADR-0049](0049-v3-command-semantics.md), [ADR-0109](0109-csharp-async-lifecycle-failure-propagation.md), [ADR-0137](0137-rust-typed-command-error-stream.md), [ADR-0184](0184-disposing-hub-batch-and-swift-non-throwing-inner-command.md), [ADR-0200](0200-each-lifecycle-failure-reaches-one-reporting-route.md), [ADR-0261](0261-token-pager-construct-failure.md), #1920, #1840, #1853.

## 1. Context

**Status of this draft.** The template default `Accepted` is kept on purpose. This ADR is a proposal until the maintainer accepts or rejects it, as issue #1920 requires. Its pull request must not be merged, and the issue stays open, until that decision. No code changes until then.

### 1.1 The gap

The built-in `ReconstructCommand` runs `reconstruct()`. Its predicate, `canReconstruct()` or `can_reconstruct()`, checks only the lifecycle status. A hook can still fail after the predicate admits the call: `onConstruct`, a container's child walk, or an aggregate's slot factory. Chapter 02 §2.5 rolls the VM back and re-raises the failure in the synchronous form.

- C#, Python and TypeScript propagate the failure out of `Execute`. C# `RelayCommand.Execute` invokes its task with no catch (`langs/csharp/src/VMx/Commands/RelayCommand.cs` L81-86). Python `RelayCommand.execute` documents that the exception propagates (`langs/python/src/vmx/commands/relay_command.py` L93-101). TypeScript `RelayCommand.execute` calls its task directly (`langs/typescript/src/commands/relayCommand.ts` L70).
- Swift wraps the call in `try?` (`langs/swift/Sources/VMx/Lifecycle/ComponentVMBase.swift` L1296-1302). The comment there says the command "never throws when fired", and the throw sites contradict it. The deferred construct phase also drops its failure with `try?` (L1663).
- Rust drops the result with `let _ =` in four command closures: `langs/rust/src/components.rs` L532, `langs/rust/src/groups.rs` L214, `langs/rust/src/composites.rs` L798 and `langs/rust/src/aggregates.rs` L2602.

### 1.2 Channels that already exist

- Rust `CommandErrorStream` (`langs/rust/src/commands.rs` L754) is the command-level error stream. `AsyncRelayCommand::error_stream()` (L1203) and `ConfirmationDecoratorCommand::error_stream()` (L1781) return it. Late subscribers get no earlier failures, cancellations never appear, and the stream completes on dispose (spec 04 §8.3.1 and §10.4, ADR-0137).
- Swift `AsyncRelayCommand.errors` (`langs/swift/Sources/VMx/Commands/AsyncRelayCommand.swift` L261) and `ConfirmationDecoratorCommand.errors` (`ConfirmationDecoratorCommand.swift` L136) are the same concept in Swift.
- Rust `background_errors()` returns `LifecycleErrorStream` (`langs/rust/src/runtime.rs` L2034-2037). Its doc describes "fire-and-forget background lifecycle failures", and chapter 11 §4 states the same scope. A deferred Rust construct failure already reaches it (`construct_after_destruct`, `runtime.rs` L4769-4772).
- Swift `ComponentVMBase` has no error publisher. `RelayCommand` is a `public final class` with no error channel (`langs/swift/Sources/VMx/Commands/RelayCommand.swift` L21). Swift `Command.execute()` cannot throw (`langs/swift/Sources/VMx/Commands/Command.swift` L11-15; ADR-0184 §4).
- Rust `RelayCommand` (`langs/rust/src/commands.rs` L364) has no error stream. Its action is `FnMut()` (L376-380).
- Precedent: ADR-0261 §2 makes a Rust token-pager command's `execute()` report its failure on `error_stream()`. ADR-0210 routes CRUD gate failures to `error_stream()`.

### 1.3 Rules that bind the choice

- ADR-0200 §2.1: each lifecycle failure reaches exactly one reporting route, and VMx drops none.
- ADR-0049 §4: swallowing a confirmation command's failure was rejected, because the owning view cannot see it and it diverges from the `RelayCommand` propagate contract.
- ADR-0184 §4: a `throws` on Swift `Command.execute()` was rejected.
- ADR-0109 §1: Swift has no async lifecycle entry point, and it cannot redeliver a background hook error to a caller that has already returned.

### 1.4 Reproduction

Issue #1920 records these reproductions: Python raises the hook error and the status is `DESTRUCTED`; Swift and Rust return no error, the status is `Destructed`, and a Rust `background_errors()` subscriber receives nothing. This draft did not re-run them. They are the issue's evidence, and the source lines above were read at develop.

## 2. Decision

### 2.1 Decision: option B

The owner chose option B of section 4 on 2026-12-04, under the standing instruction to proceed with the recommended options. The implementation pull request for #1920 adds the command-level channel, the conformance ID and the tests.

The draft proposes option B of section 4: a command-level channel.

1. In Swift and Rust, a built-in `ReconstructCommand` reports a failure of its synchronous reconstruct on the command's own error channel, once per failed `execute`. Swift adds `RelayCommand.errors`. Rust adds `RelayCommand::error_stream()`, which returns the existing `CommandErrorStream`. Neither `execute` throws or changes its signature.
1. The channel belongs to the command, not to the VM. A subscriber receives the failures of its own command, and it receives no earlier failures, as `CommandErrorStream` already defines.
1. A successful reconstruct reports nothing.
1. C#, Python and TypeScript keep the propagate contract. Their change is tests only.
1. The implementation records the flavor difference in ADR-0009, because `execute()` still returns no error in Swift and Rust.

### 2.2 The deferred construct phase

- Rust: no change. A deferred construct failure already reaches `background_errors()` (`runtime.rs` L4769-4772). The command channel does not also carry it, so the failure is reported once.
- Swift: the deferred construct failure is dropped with `try?` (`ComponentVMBase.swift` L1663). The draft recommends that the same command channel carry it, because the failed execution belongs to the command and ADR-0200 §2.1 drops none. The maintainer decides this (section 3.3).

### 2.3 Effects of the implementation

- Chapter 05 §5 states the failure channel of `ReconstructCommand`.
- ADR-0009 §2 gains an entry for the difference between propagate and channel.
- A new `CVM` conformance ID covers a component and a container. Every flavor adds its marker, as AGENTS.md §2 requires.
- The Swift comment at `ComponentVMBase.swift` L1296-1299 describes the decided behavior.
- The four Rust closures in section 1.1 send the failure to the command channel instead of `let _ =`.
- The public-API baselines of Swift and Rust change (CONTRIBUTING §2.8), and each changed flavor's CHANGELOG entry goes under its source-version section.

## 3. Consequences

### 3.1 Public API and SemVer

- Swift: one new public member on `RelayCommand`, `errors`. It is additive, and `RelayCommand` is final, so the channel must be a member, not a subclass.
- Rust: one new public method on `RelayCommand`, `error_stream()`. It is additive and returns the existing `CommandErrorStream`.
- No existing signature changes, so no flavor major bump follows from these additions. Swift and Rust each take a minor bump under README §6.1 when the implementation lands.
- C#, Python and TypeScript have no public API change.

### 3.2 Spec version effect

This ADR changes no spec chapter, fixture, conformance ID or package. `spec/VERSION` stays at 3.30.0, and no package version changes.

The implementation pull request adds normative text and a conformance ID. That is a spec minor addition under README §6.1. Issue #1920 phase 2 step 12 decides the version. `spec-v3.30.0` has no tag (checked with `git tag -l` after fetching tags), so that rule keeps `spec/VERSION` at 3.30.0 unless the maintainer decides otherwise.

### 3.3 Questions, answered

1. Swift deferred construct failure: the channel carries it (section 2.2). Answered yes, as recommended.
1. The version rule of section 3.2 is confirmed. The implementation pull request decides the spec version.
1. The Rust deferred route stays on `background_errors()` (section 2.2), so existing subscribers see no change. Confirmed.

## 4. Rejected alternatives and options compared

The criteria come from issue #1920: the owning view can see the failure; each failed execution reports the hook error once; the public API cost and its SemVer effect are stated; Swift and Rust use one concept.

### 4.1 Option A: Rust `background_errors()`, and a Swift VM-level publisher

- Owner visibility: yes, on the VM.
- Once: yes for the synchronous failure.
- API cost: none in Rust; a new public member on `ComponentVMBase` in Swift.
- One concept: no. Rust's stream is documented for background failures (`runtime.rs` L2034-2037, chapter 11 §4). Swift has no background error route (ADR-0109). A Swift VM stream would carry different failures from Rust's stream.
- Verdict: rejected. It changes the documented meaning of `background_errors()`, and it gives Swift a stream with no counterpart.

### 4.2 Option B: a command-level channel (proposed)

- Owner visibility: yes, on the command that the view binds.
- Once: yes. The Rust deferred failure stays on `background_errors()`, so it is not reported twice.
- API cost: additive members, `RelayCommand.errors` in Swift and `RelayCommand::error_stream()` in Rust. The Rust side reuses `CommandErrorStream`.
- One concept: yes. Both flavors already use this concept for `AsyncRelayCommand` and `ConfirmationDecoratorCommand`, and ADR-0261 uses it for a Rust command failure.
- Cost: every `RelayCommand` carries an unused member.
- Verdict: recommended.

### 4.3 Option C: a failure-returning execute path

Swift gets a throwing method beside `execute()`, and Rust gets `try_execute() -> VmxResult<()>`.

- Owner visibility: fails on the common path. A bound control calls `execute()`, which returns nothing, so only callers that switch to the new method see the failure.
- API cost: additive, but each flavor gains a second execute path.
- One concept: no. Swift throws and Rust returns a result, and both differ from `execute()`.
- Verdict: rejected.

### 4.4 Option D: publish the failure on the hub as a new message

- Owner visibility: yes, for a subscriber.
- API cost: a new public message type in the spec, which every flavor must implement.
- Verdict: rejected. Every flavor pays for a gap that two flavors have, and the criteria do not ask for a message.

### 4.5 Option E: make C#, Python and TypeScript swallow the failure too

- Verdict: rejected. Every flavor loses the failure, which conflicts with ADR-0200 §2.1 and ADR-0049 §4.

### 4.6 Option F: keep the divergence and record it in ADR-0009

- Verdict: rejected. The owning view still cannot see the failure, and issue #1920 requires a channel.
