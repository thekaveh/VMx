# ADR 0454 — `TokenPagedComposition` gains `Restore(items, nextToken)` and `Reset()`

- **Status:** Accepted (clarified by ADR-0476)
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 21 §6.1, §6.2 and §8; chapter 03 §3.6 and §4.1; chapter 12
  `COL-099`..`COL-101`)
- **Extends:** [ADR-0069](0069-token-paged-composition.md). Related:
  [ADR-0136](0136-align-token-refresh-cursor-with-retained-pages.md),
  [ADR-0239](0239-token-paging-failing-subscriber-skips-no-step.md),
  [ADR-0260](0260-rust-serviced-pager-and-materialization-waits-join-the-graph.md),
  [ADR-0273](0273-token-paged-items-are-caller-owned.md),
  [ADR-0287](0287-empty-token-page-publishes-no-reset.md),
  [ADR-0301](0301-token-pager-cleanup-item.md),
  [ADR-0321](0321-rust-token-pager-loaders-return-vmxresult.md), #1607, #1624.

## 1. Context

A `TokenPagedComposition` changes only through its load and refresh commands
([chapter 21 §6](../21-collections.md)). Two cases have no call:

- A view that comes back wants its saved items and their token at once, without a fetch.
- A view whose query changes wants an empty list at once. A refresh keeps the old items
  until its fetch returns.

aws-tui copies the pager for the first case, and disposes and rebuilds pagers for the second.
Each rebuild wires every subscription again, and the fetch of the old pager still runs.

## 2. Decision

1. `Restore(items, nextToken)` replaces `Items` with a copy of `items` and `CurrentToken` with
   `nextToken`. The pager then counts as loaded, so `HasMore` is `nextToken != null`. It does
   not call `fetch_next`.
1. `Reset()` empties `Items`, clears `CurrentToken`, and makes `HasMore` true. The next load
   calls `fetch_next(null)`.
1. Both are operation starts, so they supersede every load and refresh in flight. The start and
   the commit are one step. No other operation comes between them.
1. VMx does not cancel a superseded run. Its command stays in flight until the fetch ends, and a
   failed fetch still reaches the error route of that command, as it does after a refresh
   supersedes a load.
1. Both publish `Items`, `CurrentToken`, `HasMore` and the re-signal of both commands, also when
   the values are equal. One `Reset` comes first, unless the accumulator was empty and stays
   empty (ADR-0287). The failing-subscriber rule of ADR-0239 applies, and the delivery is
   call-fed: C# and Python rethrow the first failure to the caller (chapter 03 §3.6).
1. `Restore` copies the items before it starts. A collection that fails halfway changes nothing
   and supersedes nothing.
1. `Restore` does not auto-construct. A later refresh compares its first page with the restored
   items, as it does with loaded items.
1. Neither call disposes an item. With `cleanupItem`, each restored item is one ownership unit
   (ADR-0301). The callback receives the displaced items after the re-signal step.
1. After disposal, neither call changes state or publishes. The pager holds none of the items
   given to `Restore`, so with `cleanupItem` it releases them, as it releases a fetched page
   that it does not commit. The caller of a race with `dispose()` does not have to know which
   side won.
1. In Rust, a call waits for the commit of another thread, as a load does. When the wait-for
   graph refuses the wait, a load discards its page (ADR-0260). `restore` and `reset` commit and
   publish at once instead, because the caller gets no result and does not call again.
   A `dispose()` waits for such a commit too.

## 3. Consequences

- The change is additive. The loads, refreshes and existing conformance tests do not change.
- While a superseded load runs, `LoadMoreCommand` does not admit a new run (chapter 04 §10.2).
  To show the first page at once after `Reset()`, a consumer runs `RefreshCommand`.
- The two calls are not commands. A consumer that derives a loading flag or a last error from the
  commands clears its own error state when it calls them.
- With `cleanupItem`, a saved copy of `Items` cannot be restored after the pager released those
  items.
- Rust `restore` takes a `Vec` and clones each item once, for the refresh comparison.

## 4. Rejected alternatives

- **Keep rebuilding pagers.** Each consumer wires its subscriptions again, and the old fetch
  still runs.
- **A constructor seed only.** It does not cover `Reset`, and a saved list often arrives after
  construction.
- **A `Reset(fetchNext)` that swaps the fetch function.** A fetch function that reads the current
  query already covers it, as the flagship `GlobalSearchVM` shows.
- **Give the ignored Rust `_initial_token` parameter a meaning.** It would change existing calls.
  #1607 removes the parameter.
- **Cancel the superseded run.** A refresh that supersedes a load does not cancel it either.
- **Discard a Rust call whose wait is refused, as for a load.** A hub subscriber that calls
  `reset()` while a load commits on another thread would lose the call without a sign.
