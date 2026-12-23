# ADR 0439 — VMx ships no project-inspection command

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0102](0102-consumer-conformance-adapter-schema.md),
  [ADR-0438](0438-no-consumer-analyzer-rule-set-yet.md), #1677, #1684, #1685.

## 1. Context

#1685 asked for a command that inspects a consumer project for VMx misuse and package
problems. It recorded two problems from real consumers:

- In aws-tui, 52 of 268 Python files import from `vmx.services.dispatcher` or
  `vmx.lifecycle.status`. Both are implementation modules. They are not in the public API
  baseline and can move in any release.
- An npm tree can hold two copies of `@thekaveh/vmx`. Each copy has its own classes, so an
  `instanceof` check in one copy fails for an object from the other. This also happens when
  both copies have the same version.

One private TypeScript application keeps its own check, a file with allowed counts.

## 2. Decision

1. VMx ships no project-inspection command: no `doctor` command, npm `bin`, Python console
   script or `__main__`, .NET tool, Swift plugin or Rust binary.
1. The installation page documents the two checks with tools that consumers already have:
   the import rule for Python, and `npm ls @thekaveh/vmx rxjs` for TypeScript.

## 3. Consequences

- The "Detected by" lines of the anti-pattern catalog name review and a text search, not a
  command.
- No library code, package entry point, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A `doctor` command in every flavor.** It adds five entry points, with tests, docs and
  releases, for two checks that existing tools cover.
- **A TypeScript command for `npx` only.** It adds a `bin` entry and a release surface for
  `npm ls` and a text search.
- **A shipped check that compares counts with a file.** Allowed counts are a project's own
  policy. The private application shows that such a check is easy to keep locally.

## 5. Reopen conditions

Reopen this decision when two consumers report a VMx package problem that `npm ls`,
`pip show` or the import rule does not catch.
