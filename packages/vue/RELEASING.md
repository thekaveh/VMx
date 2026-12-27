# Releasing `@thekaveh/vmx-vue`

The adapter is independently versioned and uses `vue-v<X.Y.Z>` tags. It is
published only from a verified commit on `main`. At least one published
`@thekaveh/vmx` version must satisfy the adapter's `@thekaveh/vmx` peer range.

Every release follows the shared
[release invariants](../../CONTRIBUTING.md#43-release-invariants): protected
environment, trusted publisher, annotated immutable tags, fix-forward patches,
and documentation updates. This runbook adds only the adapter steps. The React
adapter's [runbook](../react/RELEASING.md) uses the same four jobs; its §4
recovers missing GitHub Release metadata, with `vue` in place of `react`.

## 1. One-time owner setup

1. Confirm that the npm account may create packages in the `@thekaveh` scope,
   and that `@thekaveh/vmx-vue` is free.
2. Create the protected `npm-vue` GitHub environment, restricted to `vue-v*`
   tags, with required maintainer approval and administrator bypass turned off.
3. For the first release only, add a short-lived granular npm token as the
   `NPM_TOKEN` secret of `npm-vue`. Give the token write access to the
   `@thekaveh` scope; the package does not exist yet. The `vue-publish` job
   publishes with it and `--provenance`.
4. After the first release, delete the secret and revoke the token.
5. Shortly before the second release, configure npm trusted publishing with the
   shared fields, environment `npm-vue`, and "Allow npm publish" ticked. npm
   expires a new configuration that has no successful publish
   [within two days](https://docs.npmjs.com/trusted-publishers), so create it on
   the day of the tag. After that publish, later releases need no setup.

## 2. Release gates

The `vue-build` job of `release.yml` checks these items without
`id-token: write` or the publishing environment, then packs and uploads the
release tarball:

- The tag commit is on `main`, and the tag version equals `package.json`.
- A published `@thekaveh/vmx` satisfies the adapter's `@thekaveh/vmx` peer
  range. The job does not require the `langs/typescript` source version on npm.
- `npm audit --omit=dev --audit-level=low` passes. `security-audit.yml` audits
  the full lockfile on every pull request and every week.
- Type-check, lint, tests, build, the package check, and packed Vue 3.5.0 and
  3.5.47 consumers pass.

The `vue-publish` job in `npm-vue` installs only the pinned npm CLI, checks the
tarball's name and version against the tag, and publishes that tarball.
`vue-verify-published` installs the public version with Vue 3.5.0 and 3.5.47 and
checks its provenance. `vue-release-notes` then creates the GitHub Release from
this package's `CHANGELOG.md`.

## 3. Release procedure

1. Before the first release, pilot the packed adapter in an independent Vue
   application and record the result under `docs/maintenance/`, as
   `2026-08-10-vmx-react-consumer-pilots.md` does for React.
2. Land release changes through develop and main. Immediately before the tag, a
   release-prep pull request replaces `unreleased source version` in the
   `## [X.Y.Z]` heading with the release date (`CONTRIBUTING.md` §4.3). It also
   updates the npm status in `packages/vue/README.md` §1, because that README
   becomes the npm page.
3. Confirm that `vue-v<X.Y.Z>` and the npm version do not exist. On the
   verified main commit, run
   `python3 tools/check-version-consistency.py --release-tag vue-v<X.Y.Z>`.
4. Create the annotated `vue-v<X.Y.Z>` tag on the verified main commit and
   push it.
5. Approve the protected environment and monitor publication, provenance, the
   fresh consumers, and the GitHub Release.
6. After the public package verifies, set `vue` in `docs/versions.yaml`
   ([CONTRIBUTING §4.7](../../CONTRIBUTING.md#47-one-source-for-package-versions)),
   run `make docs-check PYTHON=python3`, and fix each page it names. After the
   first release, also correct the "not on npm" sentences in
   `compatibility-matrix.md` §5, `docs/content/installation.md` §2.3 and
   `docs/content/integration/vue.md` §9.9.5.

If npm accepts a broken version, fix forward with a patch; never move or reuse
the tag or version. If a release fails before npm accepts the package, keep the
tag. Ship a code or workflow fix as the next patch version with a new tag;
rerun the failed job only for a transient failure or a corrected external
setting.
