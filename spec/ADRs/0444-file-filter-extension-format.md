# ADR 0444 — `FileFilter.extensions` holds wildcard patterns, and an empty list means no restriction

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 19 §2; no conformance ID)
- **Related:** [ADR-0029](0029-dialog-service-in-core.md), #1776.

## 1. Context

Chapter 19 §2 gave `FileFilter.extensions` an example, `["*.png", "*.jpg"]`, but no rule. C#,
Python, TypeScript and Swift repeat this pattern form in their documentation and tests, and
each of them has released packages. Rust asked for extensions "without host-specific wildcard
syntax", and its `DIA-001` test passed `"rs"`. No release of the Rust crate contains that
text, because the crate is not published.

No text said what an empty list means. Tests in Python and TypeScript already use it as "All
files". The Avalonia example turned it into an empty pattern set.

Chapter 19 §2 also named the pick result a path type, although §2.1, `DIA-001` and every
flavor return a string.

## 2. Decision

1. Each element of `extensions` is a wildcard pattern: `*.` and an extension, such as `*.png`
   or `*.tar.gz`.
1. An empty list means no restriction. The host shows all files, as with no filter.
1. A host adapter converts the pattern to the form of its framework.
1. VMx does not validate the list, and `FileFilter` stays a plain value.
1. The pick operations return `string?`.

## 3. Consequences

- The Rust documentation and its `DIA-001` test use the pattern form. The other flavors
  change their documentation only. No flavor changes its behavior.
- The Avalonia example treats an empty list as no filter.
- There is no conformance ID. Every `NullDialogService` ignores the filter, so no library
  test can observe the rule.

## 4. Rejected alternatives

- **Bare extensions, such as `png`.** This changes the documented form of four released
  flavors, and adapters that applications wrote for it would break silently. The file dialogs
  of Avalonia, GTK, Qt, WinForms and Tkinter take patterns.
- **An empty list as invalid input.** This needs a new error in five flavors, and it
  contradicts the tests that use an empty list as "All files".
- **A new `DIA` conformance ID.** Nothing in the library reads the list, so a test could only
  compare literals.
