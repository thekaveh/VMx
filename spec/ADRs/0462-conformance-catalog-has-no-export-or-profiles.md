# ADR 0462 — The conformance catalog has no JSON export and no named profiles

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0065](0065-swift-conformance-cutover-full-catalog.md),
  [ADR-0446](0446-conformance-clauses-stay-reviewer-checked.md), #1715, #1716, #1726, #1794,
  #2337.

## 1. Context

#1716 proposed two things:

- a tracked JSON export of `spec/12-conformance.md`;
- named conformance profiles: subsets of the library IDs that a partial implementation could
  claim. Every catalog ID except the `THEME` scenario IDs is a library ID.

The main reason for the export was that each tool would otherwise parse the catalog itself.
Since #2337, `tools/conformance_markers.py` holds the parsers. The coverage, catalog,
execution, showcase-parity and release-matrix tools import them. #1794 added the
`> Exemptions:` lines, and their parser is in the same module.

No flavor needs a profile. All five carry every library ID. CI requires a marker and a passing
test for each one in every flavor.

## 2. Decision

1. `spec/12-conformance.md` stays the only source of the conformance IDs and their exemptions.
   No JSON copy of the catalog is tracked, generated or published.
1. A tool that needs this data imports `parse_catalog_ids`, `parse_scenario_ids` or
   `parse_catalog_exemptions` from `tools/conformance_markers.py`. It adds no parser of its
   own.
1. No named conformance profiles are defined. Each flavor in this repository implements every
   library ID.
1. A flavor that does not yet carry every library ID tracks its progress with a subset
   manifest, as ADR-0065 §3 allows.
1. Reopen the export when a consumer that cannot import Python needs the ID list as data.
   Examples are a newly admitted flavor, or a published package whose users ask for it. The
   new ADR names the consumer, the file and the check that keeps the file equal to the
   catalog.

The evidence files and the per-ID matrix that #1715 attaches to each GitHub Release are not a
catalog export: they record the test results of one flavor at one commit, and the render tool
checks their IDs against the catalog.

An `> Exemptions:` line is not a profile. It exempts one flavor from a clause, and that flavor
still needs a passing test for the ID.

## 3. Consequences

- No spec chapter, catalog entry, tool, workflow or package changes.
- A pull request that adds a conformance ID regenerates no file for it.
- #1793 planned an `alias_of` field for the export. It needs none.

## 4. Rejected alternatives

- **A tracked JSON export with a check mode.** It is a second source of the ID list
  (`CONTRIBUTING.md` §3.2), each new ID must regenerate it, and no consumer needs it. The
  `DISP`, `NULL` and `EXP` rows of catalog §1 name more than one file, so a single `chapter`
  field would lose data.
- **A JSON print mode without a tracked file.** No consumer outside Python exists, and a
  Python consumer imports the module.
- **Named profiles with a `--profile` option.** No partial flavor exists. A profile would let
  a flavor claim a subset that CI never checks as a unit, and its ID set would drift as the
  catalog grows.
