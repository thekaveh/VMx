# ADR 0403 — Member registration refuses a view-model that has an owner

- **Status:** Accepted (extended by ADR-0510)
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 02 §7.1, `LIFE-025`)
- **Amends:** [ADR-0162](0162-supported-child-transition-helper.md) §2.2 and
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md)
  §2.1 rule 5. Related: #1961.

## 1. Context

A member is a view-model that another view-model registers with the
member-disposal helper: `OwnMember` in C#, `_own_member` in Python, `ownMember`
in TypeScript and Swift, and `own_member` in Rust (chapter 02 §7.1, ADR-0162
§2.2). The registering view-model, its owner, disposes the member before it
publishes `Disposed`. A container (`CompositeVM`, `GroupVM`, an aggregate) sets
a parent link on each child; a member gets none. The ownership identity is the
view-model behind a forwarding decorator.

Each helper checked only the member's ownership identity against its own. It
accepted a container child, a view-model that another view-model registered,
and an owner above the registering view-model. Python, C# and Swift appended a
repeat registration twice. No flavor recorded a member's owner. So disposing
one view-model could dispose a composite's child, another view-model's member,
or its own container, and in Rust an ancestor registered as a member formed a
strong reference cycle.

ADR-0236 §2.1 rule 2 already refuses these registrations for `member(vm)`. Its
rule 5 left the member-disposal helper unchanged only because no decision for
it existed. #1961 records that decision.

## 2. Decision

1. Registering a view-model that has a composite, group or aggregate parent, or
   that another view-model registered, is a usage error and registers nothing:
   `InvalidOperationException` in C#, `ValueError` in Python, `Error` in
   TypeScript, a trap in Swift (ADR-0009), and `VmxError::InconsistentParent`
   in Rust.
1. Registering an owner above the registering view-model is a usage error with
   the error of self-registration: `InvalidOperationException` in C#,
   `RuntimeError` in Python, `Error` in TypeScript, a trap in Swift, and
   `VmxError::OwnershipCycle` in Rust. The walk that finds it goes up through
   container parents and, where a view-model has none, through the view-model
   that registered it.
1. Registering a member again with the same view-model keeps one registration.
1. Each member records the view-model that registered it (the owner link) until
   that view-model takes its members for disposal. All checks read the
   ownership identity, so a forwarding decorator and the view-model it wraps
   share one owner link.
1. Swift keeps its trap for a refused registration and gets an internal
   refusal check, `ownMemberRefusal(_:)`, that tests call.

ADR-0162 §2.2, which refused only self-registration, and ADR-0236 §2.1 rule 5,
which left the member-disposal helper unchanged, are amended by these rules.

## 3. Consequences

- Chapter 02 §7.1 gains the owned-member rule and the owner link, and
  `LIFE-025` covers the refusals in all five flavors.
- Each flavor keeps one private owner link: Python `_member_owner`, TypeScript
  `memberOwners.ts`, C# `IComponentVMInternals.MemberOwner`, Swift
  `_memberOwner`, Rust `member_owners()`. No public API changes.
- #2142 to #2146 refuse a registered member in containers with the same owner
  link, and #2588 refuses it in an aggregate slot.
- A Rust test that registered one member with many owners now registers a
  separate member for each owner.

## 4. Rejected alternatives

- Keep the helper unchanged (ADR-0236 §2.1 rule 5 as written): disposing one
  view-model still disposes a view-model that a container or another
  view-model uses.
- Make Swift `ownMember` throw: breaks every Swift caller for a usage error
  that ADR-0009 traps.
- Refuse composite, group and hierarchy attach of a member here: #2142 to #2146
  add that container refusal on the same owner link.
- A separate "registered by" flag beside the ADR-0236 owner link: two fields
  for one fact.
