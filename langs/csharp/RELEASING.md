# Releasing the VMx C# packages

This runbook covers `VMx`, `VMx.Notifications`, and
`VMx.Extensions.DependencyInjection`. Releases are tag-driven from `main` by
`.github/workflows/release.yml`; each `csharp-v<X.Y.Z>` run publishes only
the core `VMx` package. The independently versioned companions use
`csharp-notifications-v<X.Y.Z>` and
`csharp-dependency-injection-v<X.Y.Z>`. Every tag names exactly one package;
equal version numbers never select multiple projects.

Every release follows the shared
[release invariants](../../CONTRIBUTING.md#43-release-invariants): protected
environment, trusted publisher, annotated immutable tags, fix-forward patches,
and documentation updates. This runbook adds only the C# steps.

## 1. One-time owner setup

### 1.1 Protected GitHub environment

Create `nuget-csharp` in `thekaveh/VMx` as the release invariants describe.
Restrict its deployments to `csharp-v*`, `csharp-notifications-v*`, and
`csharp-dependency-injection-v*` tags.

Add the nuget.org profile name—not an email address—as the environment secret
`NUGET_USER`. Although the profile name is not a credential, the environment
secret keeps account identity and approval in the same protected boundary.

### 1.2 NuGet trusted-publishing policy

From the authenticated nuget.org account, create a trusted-publishing policy
owned by the intended individual or organization. Use the shared trusted
publisher fields with environment `nuget-csharp`.

The publish job uses `NuGet/login` v1.2.0 to exchange
GitHub OIDC for a one-use, one-hour API key immediately before upload. No
long-lived NuGet API key belongs in GitHub.

If trusted publishing is unavailable to the account, stop. A least-privilege,
short-expiry API-key fallback requires a separate reviewed workflow change and
must be limited to the exact `VMx*` IDs; never add an undocumented token path.

## 2. Independent package versions

Read the release candidates from the package manifests; never copy a version
from this runbook:

```bash
core_version=$(awk -F'[<>]' '/<Version>/ {print $3}' \
  langs/csharp/src/VMx/VMx.csproj)
notifications_version=$(awk -F'[<>]' '/<Version>/ {print $3}' \
  langs/csharp/src/VMx.Notifications/VMx.Notifications.csproj)
di_version=$(awk -F'[<>]' '/<Version>/ {print $3}' \
  langs/csharp/src/VMx.Extensions.DependencyInjection/VMx.Extensions.DependencyInjection.csproj)
core_tag="csharp-v${core_version}"
notifications_tag="csharp-notifications-v${notifications_version}"
di_tag="csharp-dependency-injection-v${di_version}"
```

Publish core first, then Notifications, then DI after each preceding public
artifact verifies. DI packs with the core dependency floor
`VMx >= <core_version>` for net8.0 and netstandard2.0. Notifications calls
`VMx` internals, so it packs with `[<core_version>, <next core major>.0.0)`,
for example `[3.30.0, 4.0.0)`, and a VMx major release also needs a
Notifications release built against it (ADR-0411). DI is at
packaging-only patch 2.1.1 because, before package-specific tags, DI 2.1.0
would have reused the immutable core tag `csharp-v2.1.0`. Never rewind the DI
version or reuse that tag.

## 3. Cutting a release

1. Land the intended package version and matching core or package-qualified
   `langs/csharp/CHANGELOG.md` section on `main` through develop/main PRs.
   Update the version source
   ([CONTRIBUTING §4.7](../../CONTRIBUTING.md#47-one-source-for-package-versions)):
   the package's `.csproj` for the source version and, after the public package
   verifies (§4), `docs/versions.yaml` for the published version. Then run
   `make docs-check PYTHON=python3` and fix each page it names.
   For each package you release, a release-prep PR replaces
   `unreleased source version` in that package's heading (`## [X.Y.Z]` for
   `VMx`, `## [<package> X.Y.Z]` for a companion) with the release date,
   immediately before its tag, so the heading date equals the tag date
   (`CONTRIBUTING.md` §4.3).
      For the first NuGet release of a package, the same PR checks that its
      section starts with a note, above the first `###` subheading or the first
      bullet, that names the earlier sections the package also contains. The
      `VMx` note names the 1.0.0 to 3.29.0 sections.
2. From a clean current `origin/main`, confirm the tag and NuGet version are
   absent. For example:

   ```bash
   git ls-remote --exit-code --tags origin "refs/tags/${core_tag}" || true
   curl -fsS https://api.nuget.org/v3-flatcontainer/vmx/index.json || true
   ```

3. Create the immutable annotated tag on verified main and push it:

   ```bash
   git tag -a "${core_tag}" -m "VMx C# ${core_version}" origin/main
   git push origin "${core_tag}"
   ```

   For companions, substitute the matching package namespace, for example
   `csharp-notifications-v1.2.0`. Never use core `csharp-v*` for a companion.

4. Approve the `nuget-csharp` deployment and watch the Release workflow.
5. Require the public consumer and GitHub Release to pass before creating the
   next companion tag.

### 3.1 Pre-publish gates

Before entering the protected environment, the `release-metadata` preflight
checks versions, tags, and release notes. CI also verifies main ancestry and
exact tag/project selection, locked restore, the transitive vulnerability
listing, Release format/build/tests, every public project pack, exact `.nupkg`
and `.snupkg` allowlists, metadata, repository SHA, framework assets,
dependency floors and ranges, and clean local net8.0 and netstandard2.0
consumers. Only the tag-selected main/symbol pairs enter the publish artifact.

Each main package ships its own README from `langs/csharp/packaging/<package>/`,
not the repository README, because a `.nupkg` carries none of the repository
files that README refers to. `tools/check-nuget-package.py` checks each
packaged README; its module docstring lists the rules.

Maintain the package READMEs as follows:

- Update a package README when the package's purpose or documentation links
  change.
- A published README cannot change, but its links follow `main`. Keep a
  redirect or stub at a moved page that a published README links to, or
  release the package again.
- Before the first publication, inspect the nuget.org upload preview. The
  checker cannot show how nuget.org renders a README.

The release job runs the checker on the tagged `main` commit, so the link check
matches what `main` serves. A pull request into `develop` can pass with a file
that `main` gets only on promotion.

The protected job downloads the immutable publish artifact, validates `NUGET_USER`,
exchanges OIDC, and pushes without `--skip-duplicate`. An existing version is
an error, not something to hide.

### 3.2 Post-publish gates

Separate net8.0 and netstandard2.0 jobs poll NuGet for the exact selected
version. They restore into disposable package-only projects, compile core and
selected companion APIs, and run the net8.0 assembly-version probe. Only after
both pass does CI create a GitHub Release from the exact matching changelog
section. Main-package upload also publishes the adjacent `.snupkg`.

Pre-releases require a matching SemVer pre-release tag and an explicit workflow
change because the current stable-tag selector accepts only `X.Y.Z`.

## 4. Independent verification

Repeat public checks outside the release job:

```bash
python3 tools/smoke-nuget-consumer.py \
  --package "VMx=${core_version}" --framework net8.0 --poll-timeout 900
python3 tools/smoke-nuget-consumer.py \
  --package "VMx=${core_version}" --framework netstandard2.0 --poll-timeout 900
gh release view "${core_tag}" --repo thekaveh/VMx
```

For a companion, pass its exact package/version; the tool pins the manifest's
current core version as well. Inspect the matching package-specific GitHub
Release tag. Verify the
NuGet package page and symbol availability before changing documentation or the
roadmap item to Done.

## 5. Failure and recovery

### 5.1 Failure before upload

Apply the immutability invariant: fix through the normal PR flow, bump to a
new patch version on corrected `main`, and create a new tag.

### 5.2 OIDC or account failure

Confirm `NUGET_USER` is the profile name and that the policy matches owner,
repository, `release.yml`, and `nuget-csharp` exactly. A pending policy may have
a limited activation window; activate it through a successful authorized
publish.

### 5.3 Upload succeeded but verification failed

Diagnose the public artifact, fix forward, and publish a new patch. If
necessary, unlist the broken version from its NuGet
management page and explain the replacement in release notes. Never silently
replace a package or reuse its tag.

### 5.4 GitHub Release failed

`csharp-release-notes` failed after NuGet accepted the package and both consumer
jobs passed. Follow [CONTRIBUTING
§4.6](../../CONTRIBUTING.md#46-failed-github-release-step); the release title is
`C# NuGet <package id> X.Y.Z`.

## 6. Documentation and compatibility

`MinSpecVersion` declares the feature/spec level while companion package
versions remain independent.

After the selected package's artifact, symbols, consumers, and GitHub Release
verify, update the documentation as the release invariants describe.

In the same follow-up PR, move the public-API baseline of each released
package to the release
([CONTRIBUTING §2.8](../../CONTRIBUTING.md#28-public-api-baselines)). Run the
block below from the repository root once per released project: set `project`
to `langs/csharp/src/VMx`, `langs/csharp/src/VMx.Notifications` or
`langs/csharp/src/VMx.Extensions.DependencyInjection`. It moves every member
line of `PublicAPI.Unshipped.txt` into `PublicAPI.Shipped.txt` in ordinal
order, deletes the member of each `*REMOVED*` line from
`PublicAPI.Shipped.txt`, and keeps `#nullable enable` as the first line of both
files. `langs/csharp/src/VMx/PublicAPI/net8.0/PublicAPI.Shipped.txt` has no
`Unshipped` file and does not change.

```bash
project=langs/csharp/src/VMx
python3 - "$project" <<'EOF'
import sys
from pathlib import Path

HEADER = "#nullable enable"
project = Path(sys.argv[1])
shipped_file = project / "PublicAPI.Shipped.txt"
unshipped_file = project / "PublicAPI.Unshipped.txt"
shipped = [line for line in shipped_file.read_text(encoding="utf-8").splitlines() if line and line != HEADER]
unshipped = [line for line in unshipped_file.read_text(encoding="utf-8").splitlines() if line and line != HEADER]
removed = {line.removeprefix("*REMOVED*") for line in unshipped if line.startswith("*REMOVED*")}
added = {line for line in unshipped if not line.startswith("*REMOVED*")}
merged = sorted((set(shipped) - removed) | added)
shipped_file.write_text("\n".join([HEADER, *merged]) + "\n", encoding="utf-8")
unshipped_file.write_text(HEADER + "\n", encoding="utf-8")
EOF
(cd langs/csharp && dotnet build VMx.sln -c Release)
```
