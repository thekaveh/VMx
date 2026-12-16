# ADR 0321 — Rust token pager loaders return `VmxResult`, and a failed fetch fails through the commands

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 21 §6.2 and §8; chapter 12 `COL-094`)
- **Amends:** [ADR-0261](0261-token-pager-construct-failure.md) §2 (the interim discard in `refresh()` and `load_next()`). Related:
  [ADR-0137](0137-rust-typed-command-error-stream.md),
  [ADR-0260](0260-rust-serviced-pager-and-materialization-waits-join-the-graph.md), #1607.

## 1. Context

A `TokenPagedComposition` (ADR-0069) is a forward-only pager. Its loader takes the
current continuation token and returns one page and the next token. In Rust the
loader has no error channel: a network or parse failure can only panic inside
the loader, or return a substitute page. A terminal substitute ends paging with
no signal. ADR-0261 gave a construct failure under auto-construction the command
route in Rust, but left `refresh()` and `load_next()` discarding the joined result
until #1894 chose a route.

C#, Python, TypeScript and Swift already fail a fetch through the command: the
awaited execute rejects in C#, Python and TypeScript, and the throwing execute
throws in Swift. Rust `AsyncResourceVm` loaders already return `VmxResult`
(chapter 23).

### Current behavior

Read at `95503ea0` (`develop`):

- `langs/rust/src/token_paging.rs`: the constructors `new`, `with_loader`,
  `with_loader_and_hub`, the private `build` and `with_auto_construct_loader`
  bind the loader to `Fn(Option<Token>) -> (Vec<T>, Option<Token>)`. The
  load-more and refresh tasks call it with no error path, and `load_more` takes
  the same shape as `FnOnce`.
- `refresh()` and `load_next()` call `execute_and_join()` and drop its result
  with `let _ =`. Their rustdoc says the failure is discarded and names #1894.
- `langs/rust/src/commands.rs`, `AsyncRelayCommand::execute_and_join`, returns
  `std::thread::Result<VmxResult<()>>`, and returns `Ok(Ok(()))` when the
  wait-for graph refuses the join (ADR-0260).

A panicking loader, reproduced at `df169610` (the code shape is unchanged on
`develop`), behaved as follows. `execute()` published
`Other("command panicked: offline")`. `refresh()` and `load_next()` returned
normally while the panic hook printed to stderr. `load_more(loader)` unwound into
its caller. Items and the token stayed unchanged.

## 2. Decision

1. **Loader signature.** `with_loader`, `with_loader_and_hub`,
   `with_auto_construct_loader` and the private `build` take
   `Fn(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)>`. The default loader
   of `new` becomes `|_token| Ok((Vec::new(), None))`. `load_more` takes
   `FnOnce(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)>` and returns
   `VmxResult<()>`. An `Err` changes no state and publishes nothing. The
   operation still makes every operation started before it stale (chapter 21
   §6.2).

1. **`refresh()` and `load_next()` return `VmxResult<()>`.** Outside a reentrant
   context they join the command:

   ```rust
   pub fn refresh(&self) -> VmxResult<()> {
       if self.lifecycle.is_terminal() {
           return Ok(());
       }
       if self.lifecycle.is_reentrant_context() {
           self.refresh_command.execute();
           return Ok(());
       }
       match self.refresh_command.execute_and_join() {
           Ok(result) => result,
           Err(payload) => std::panic::resume_unwind(payload),
       }
   }
   ```

   `load_next()` has the same shape, with `load_more_command`. A loader error,
   or an item whose construct fails under `with_auto_construct_loader`
   (ADR-0261), returns as `Err`. A loader panic resumes on the caller. Inside a
   reentrant context the two calls keep `execute()`, which sends the failure to
   the command's `error_stream()`, and return `Ok(())`. When the wait-for graph
   refuses the join (ADR-0260), they return `Ok(())` and the worker runs on, as
   it does today.

1. **Cancellation.** `Err(VmxError::Cancelled)` from a loader is a failed
   operation like any other. It commits nothing. `execute()` publishes nothing on
   `error_stream()`, as the existing `start_execution` rule requires, and
   `execute_async()`, `refresh()` and `load_next()` return it.

1. **Version.** `vmx-rs` stays at 0.37.0. The crate has no `rust-v` tag, so the
   break lands in the unreleased version that already carries the 0.37.0 bump,
   and CONTRIBUTING.md §2.8 does not bump it again. If the
   `public API (cargo-semver-checks)` job reports the break, the pull request
   says so. The next pull request into `develop` then moves
   `langs/rust/api/baseline-revision` to the merge commit, as §2.8 describes.

**Why:** A returned error keeps the original `VmxError`. Today `execute()` turns
a panic into a message-only `VmxError::Other`. A `panic = "abort"` build stops
the whole process on a panicking fetch, and a returned error does not. Returning
`VmxResult` from the two blocking calls ends the discard that ADR-0261 left open,
and makes Rust match the other four flavors and the Rust `AsyncResourceVm`
loaders.

## 3. Consequences

- The Rust loader bounds and the signatures of `load_more`, `refresh` and
  `load_next` change. This is a breaking change to the Rust public API. Rust
  callers must handle the result of each call, since `VmxResult` is
  `#[must_use]`. The other four flavors and their signatures do not change.
- Success paths, the refresh branches of chapter 21 §6.2, disposal inertness,
  the reentrant `execute()` route and the `COL-075` command routes are unchanged.
- The rule is normative and adds the conformance ID `COL-094`. Every
  catalog-complete flavor covers it with a test of the same scenario.
- The Rust gap that ADR-0261 §2 recorded is closed, so its Status links here.

## 4. Rejected alternatives

- **Keep `()` and send the error to `error_stream()` only.** A blocking caller of
  `refresh()` or `load_next()` still learns nothing about the failure.
- **Return `std::thread::Result`.** It exposes the join details of the worker
  thread to every caller.
- **Bump to 0.38.0.** The crate was never released, and CONTRIBUTING.md §2.8
  forbids a second bump for the same unreleased version.
