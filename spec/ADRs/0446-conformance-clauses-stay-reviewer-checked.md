# ADR 0446 — Conformance clauses stay reviewer-checked

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no chapter changes)
- **Related:** #368, #1716, #1794, #1970.

## 1. Context

The conformance gates check catalog IDs. `tools/check-conformance-coverage.py` needs one
marker for each ID in each flavor, and `tools/check-conformance-execution.py` needs one
passing marked case for each ID. A marked test that skips a `**Then**` or `**And**` clause of
its ID therefore passes CI.

When this ADR was written, the 606 library IDs held 1,705 such clauses, and 485 IDs held two
or more. `COMP-040` held 16. Ten issues reported tests that skip a clause or cannot fail on
it: #1797 to #1802, #1804, #1806, #1808 and #1949. All ten are closed with hand-written
assertions.

Three options were compared:

- **A.** A stable label for each clause, such as `FORM-030.c`, which test markers claim.
- **B.** A manifest that maps each clause to its test in each flavor.
- **C.** A line in the pull-request checklist, with review as the check.

## 2. Decision

1. VMx takes option C. The conformance gates stay at the level of IDs, with no clause labels
   and no clause manifest.
1. The pull-request template asks the author to confirm that each new or changed `**Then**`
   or `**And**` clause has a test that asserts it in every flavor.
1. `docs/content/specification-conformance.md` §10.3.1 names that line as the review step for
   behavioral strength.
1. An exemption of one flavor from a clause keeps the form that the catalog uses today. #1794
   owns that form.
1. The question reopens when an issue reports a clause gap in a test whose pull request
   ticked the checklist line. The new ADR compares options A and B again, with the counts of
   its own commit.

## 3. Consequences

- No tool, chapter, catalog entry, fixture or version changes.
- Review catches a clause gap, or an issue reports it, as before.

## 4. Rejected alternatives

- **A, clause labels.** They need 1,705 permanent labels, edits to up to
  about 4,500 marker lines, a new marker grammar in five flavors and changes to three checks.
  They show a missing claim, but not an assertion that cannot fail.
- **B, a clause manifest.** It needs about 8,500 rows, one for each clause and flavor, and a
  new tool. Every edit of a clause can make rows wrong. It misses the same assertions as A.
- **No change.** The template asked only for test stubs, so nothing prompted the author to
  check the clauses.
