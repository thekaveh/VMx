# Releasing the `VMx` Swift package

This runbook documents Swift flavor releases. SwiftPM consumes VMx directly from
git tags; there is no NuGet/PyPI/npm-style central registry publish step.
Swift therefore needs no protected environment or trusted publisher. The other
shared [release invariants](../../CONTRIBUTING.md#43-release-invariants) apply:
annotated immutable tags, fix-forward patches, spec compatibility, and
documentation updates.

The [compatibility matrix](../../compatibility-matrix.md) records the current
Swift publication status: the latest verified release and its tag pair. This
runbook does not repeat that status, so a release does not need to update it.

The repository-root `Package.swift` is the public SwiftPM entry point. It
references the existing sources, tests, and resources under `langs/swift`; it
does not copy them. `tools/check-swift-package-sync.py` compares SwiftPM's
evaluated root and nested package structures so either manifest cannot drift.

The release pipeline is **manual dual-tag driven**. SwiftPM resolves the
semantic `v<X.Y.Z>` tag, while `swift-v<X.Y.Z>` triggers
`.github/workflows/release.yml` and owns the GitHub Release. Both immutable tags
must be pushed together at the same verified `main` commit.

The generic `v<X.Y.Z>` namespace is reserved for SwiftPM. Specification
releases use only `spec-v<X.Y.Z>`, so independently versioned spec and Swift
lines cannot compete for the same generic tag.

## 1. Prerequisites

- Full Xcode is available in CI (`macos-15`) so root and nested
  `swift test --parallel` runs can load XCTest. Local Command Line Tools are
  enough for `swift build`, but not always for `swift test`.
- `VMxVersion.current` and `VMxVersion.minSpecVersion` in
  `Sources/VMx/Version.swift` match the intended release.
- `langs/swift/CHANGELOG.md` has the complete release entry. A release-prep PR
  has replaced `unreleased source version` in its `## [X.Y.Z]` heading with
  the release date, immediately before the tag, so the heading date equals the
  tag date (`CONTRIBUTING.md` §4.3). The README,
  compatibility matrix, site, and wiki must remain truthful about source-only
  status until the public tag and clean-consumer checks succeed.
- The intended release version has never been tagged. Never move or reuse an existing
  `v*` or `swift-v*` tag.

## 2. Cutting a Release

1. Land all intended changes on `main` through the normal develop-to-main PR
   flow. Confirm `origin/main` and `origin/develop` are content-identical.
   Update the version source
   ([CONTRIBUTING §4.7](../../CONTRIBUTING.md#47-one-source-for-package-versions)):
   `Sources/VMx/Version.swift` for the source version and, after the public
   package verifies (§4), `swift` in `docs/versions.yaml` for the published
   version. Then run `make docs-check PYTHON=python3` and fix each page it names.
2. Confirm manifest parity and the declared version:

   ```bash
   python3 tools/check-swift-package-sync.py
   sed -nE 's/^[[:space:]]*public static let current = "([^"]+)".*/\1/p' \
     langs/swift/Sources/VMx/Version.swift
   ```

3. Fetch the verified main commit and create both tags without checking out or
   modifying the primary workspace:

   ```bash
   git fetch --prune origin main
   release_sha="$(git rev-parse origin/main)"
   git tag -a vX.Y.Z -m "VMx Swift X.Y.Z" "$release_sha"
   git tag -a swift-vX.Y.Z -m "VMx Swift X.Y.Z" "$release_sha"
   git push --atomic origin vX.Y.Z swift-vX.Y.Z
   ```

4. Watch <https://github.com/thekaveh/VMx/actions?query=workflow%3Arelease>.
   Do not update publication-status docs or close the issue until this run and
   an independent clean-consumer verification both pass.

## 3. What the Pipeline Does

1. The `release-metadata` preflight runs
   `tools/check-version-consistency.py --release-tag swift-v<X.Y.Z>`. It checks
   versions, tags, and a substantive changelog section with an empty
   `[Unreleased]`.
2. Verifies the operational tag commit is reachable from `origin/main`.
3. Requires the `swift-v<X.Y.Z>` version to equal `VMxVersion.current`. Then it
   fetches `v<X.Y.Z>` and requires it to point at the same commit.
4. Compares the evaluated root and nested manifests.
5. Release-builds and tests both package roots on full Xcode. These tests load
   all four bundled conformance fixtures.
6. Creates a completely fresh package using
   `.package(url: "https://github.com/thekaveh/VMx.git", exact: "X.Y.Z")`.
   It builds from the public URL, verifies all four JSON files are in the built
   resource bundle, imports VMx, checks the resolved version, and executes a
   construct/destruct/dispose lifecycle round trip.
7. Extracts the matching Swift changelog section and creates a GitHub Release
   titled `Swift v<X.Y.Z> (SwiftPM)` only after every earlier gate passes.

## 4. Verifying a Release

Run a second clean consumer independently of the release workflow:

```bash
python3 tools/smoke-swiftpm-consumer.py \
  --url https://github.com/thekaveh/VMx.git \
  --version X.Y.Z
git ls-remote --tags origin refs/tags/vX.Y.Z refs/tags/swift-vX.Y.Z
gh release view swift-vX.Y.Z
```

Then update the README, Swift README, compatibility matrix, and installation
and Swift docs with the verified version and working dependency form. Follow
the publication-claims invariant in
[CONTRIBUTING §4.3](../../CONTRIBUTING.md#43-release-invariants) through a
second feature-to-develop-to-main PR pair.

In the same follow-up PR, move the Swift public-API baseline to the release
([CONTRIBUTING §2.8](../../CONTRIBUTING.md#28-public-api-baselines)):

1. Set `langs/swift/api/baseline-revision` to the full SHA of the release
   commit.
2. Remove every line from `langs/swift/api/breakage-allowlist.txt`.

## 5. Failure Modes

- **Either tag exists:** stop. Never move, delete, or reuse it as a different
  release. If the existing tags do not already represent a verified release,
  fix on `main` and cut a new patch version.
- **Tag is not on main or tags differ:** the release job fails before build.
  Fix on `main`, bump the patch version, and create a new pair.
- **Manifest parity, build, test, resource, or public-consumer failure:** fix on
  a ticket branch, promote through develop and main, bump the patch version, and
  cut a new immutable pair.
- **GitHub Release creation failed after every verification passed:** follow [CONTRIBUTING §4.6](../../CONTRIBUTING.md#46-failed-github-release-step) with the
  title `Swift vX.Y.Z (SwiftPM)` and `langs/swift/CHANGELOG.md`. Do not move either tag.
