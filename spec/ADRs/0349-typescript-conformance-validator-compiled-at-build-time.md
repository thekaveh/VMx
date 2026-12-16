# ADR 0349 — TypeScript conformance validator compiled at build time

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (the spec version does not move)
- **Amends:** [ADR-0102](0102-consumer-conformance-adapter-schema.md) §3. Related: #1720,
  [ADR-0243](0243-fixture-json-schemas-and-consumer-case-id-rule.md).

## 1. Context

The TypeScript conformance subpath `@thekaveh/vmx/conformance` validates consumer
suites against `consumer-conformance-v1.schema.json` with Ajv, which compiled the
schema when the module loaded (ADR-0102 §3). Ajv was the package's only runtime
dependency. For 3.30.0 the subpath measured 43,075 gzip bytes, of which Ajv alone
was 40,581. Every consumer installed Ajv, although most never import the subpath.

## 2. Decision

- `scripts/generate-conformance-validator.mjs` compiles the schema into a
  standalone validator with Ajv's code generation. The generated file
  `src/conformance/consumerConformanceValidator.generated.js` is committed. The
  one Ajv runtime helper the schema needs (`ucs2length`) is inlined, so the file
  has no `require` call.
- `src/conformance/schema.ts` imports the generated validator. Public exports,
  error paths and messages do not change.
- `ajv` moves from `dependencies` to `devDependencies`. The package has no runtime
  dependency.
- `npm run check:size` measures the gzip size of each entry point against
  `size-budgets.json`, and CI runs it.

## 3. Consequences

- The packed package installs no `ajv`. The packed-package smoke test fails when
  it does.
- The conformance subpath measures 4,788 gzip bytes for 3.31.0 (24,531 minified),
  against 43,075 for 3.30.0. The figures come from `npm run check:size`, with `rxjs`
  excluded.
- A schema change needs `npm run generate:validator`. A test runs the generator in
  `--check` mode, so a stale file fails CI.
- The public API is unchanged, so the source version stays 3.31.0.

## 4. Rejected alternatives

- Keep `ajv` as a runtime dependency. Every consumer would keep paying for an
  optional tool.
- An optional peer dependency. The subpath would fail at import for any consumer
  that has not installed `ajv`.
- A separate runner package. It would add one more package to version and release
  for one module.
