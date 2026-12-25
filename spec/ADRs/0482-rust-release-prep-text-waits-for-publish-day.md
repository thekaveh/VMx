# ADR 0482 — The Rust README names the crates.io install only from publish day on

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (no normative change; the README of the `vmx-rs` package)
- **Amends:** [ADR-0246](0246-rust-release-prep-packaged-readme-and-changelog.md) §2 decision 1
  and §3. Related: #2979, #1443, #67.

## 1. Context

ADR-0246 §2 decision 1 keeps the release-prep pull request open until publish day. The owner
then merges it, promotes it and tags `rust-v0.37.0` in one sitting. Its §3 warns that
`develop` advertises the crate too early if the tag slips after the merge.

The pull request (#2209) merged on 2026-12-16 without a tag, and `develop` was promoted to
`main` on 2026-12-19. On 2026-12-25 no `rust-v*` tag existed, and crates.io returned 404 for
`vmx-rs`. The README told users to install `vmx-rs = "0.37.0"`, which Cargo cannot resolve. The
root README, `compatibility-matrix.md`, the installation guide and the Rust flavor page said
that the crate is not published.

## 2. Decision

1. The crates.io text is withdrawn from `langs/rust/README.md`. The status sentence says that
   the crate is not yet published, and the git form is the only live install line, as before
   #2209. The row of the withdrawn version in `VERSION_COPIES` (`scripts/docs/check_docs.py`)
   goes too, as `CONTRIBUTING.md` §4.7 requires.
1. The publish sitting puts the text of ADR-0246 §2 decisions 2 and 3 back before the tag. It
   reverts the withdrawal commit in `langs/rust/README.md` and `scripts/docs/check_docs.py`.
1. The rest of ADR-0246 stays in force. The CHANGELOG edits of #2209 stay on `develop`.

## 3. Consequences

- Until publication, all documents that name the Rust install agree.
- Publish day gains one step, the revert of decision 2. crates.io cannot replace the README of
  a published version, so the step comes before the tag.
- `main` shows the crates.io text until the next promotion of `develop`.

## 4. Rejected alternatives

- **Keep the text and record the early merge.** A user who follows the crate README would get a
  Cargo resolution error until publication, and the README would contradict four documents.
