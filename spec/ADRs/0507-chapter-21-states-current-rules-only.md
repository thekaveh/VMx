# ADR 0507 — Chapter 21 states current rules without release words or private detail

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 21; no conformance ID)
- **Related:** [ADR-0038](0038-spec-accuracy-corrections-and-form-014.md),
  [ADR-0111](0111-typescript-native-compound-dictionary-keys.md),
  [ADR-0202](0202-rust-hierarchy-node-data-and-lock-free-token-reads.md), #1763, #2572.

## 1. Context

Chapter 21 described return values and shapes against earlier releases ("newly named",
"established"), and kept two history clauses. It named each flavor's private dictionary storage,
and gave the Rust locking steps of the token pager. It also said that its helper classes
implement `IFilterable<TItem>` and `IPageable`. No flavor type implements `IFilterable<TItem>`.

## 2. Decision

1. Each return value and shape is a current fact. Named indexed removal and named replacement
   return the removed or old item in Python and Rust, and nothing in C#, TypeScript and Swift.
1. The two history clauses are deleted. ADR-0038 and ADR-0111 stay cited.
1. §4.1 describes the dictionary by what a consumer sees: one value for each key pair, and the
   key equality of each axis.
1. §6.1 keeps the `CurrentToken` rules of ADR-0202 and drops the Rust locking steps.
1. §1.1 says that `PagedComposition` implements `IPageable`, and that no helper of the chapter
   implements `IFilterable<TItem>`.

## 3. Consequences

No behavior, public API or conformance ID changes.
