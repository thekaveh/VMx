## 1. Summary

<!-- 1-3 bullets. What changed and why. -->

## 2. Affected flavor(s)

- [ ] spec
- [ ] csharp
- [ ] python
- [ ] typescript
- [ ] swift
- [ ] rust
- [ ] react adapter
- [ ] docs / infra

## 3. Checklist

- [ ] Tests added / updated
- [ ] Spec updated (if behavior changed)
- [ ] Version and compatibility updated for a behavior change: `spec/VERSION`, each changed package version, and `compatibility-matrix.md` (CONTRIBUTING.md §3.3)
- [ ] Conformance catalog entries added (if new behavior or new spec ID)
- [ ] Passing conformance tests added in all five flavors for each new conformance ID
- [ ] Each new or changed **Then** or **And** clause in `spec/12-conformance.md` has a test that asserts it in every flavor
- [ ] ADR added for any change to a non-exempt `spec/` path, or the `no-adr-needed` label for a change with no semantic effect (CONTRIBUTING.md §3)
- [ ] Public API baseline updated for each changed public surface (CONTRIBUTING.md §2.8)
- [ ] CHANGELOG entry under the relevant `langs/<lang>/CHANGELOG.md` or `packages/<adapter>/CHANGELOG.md`

## 4. How to test

<!-- Exact commands the reviewer can run -->
