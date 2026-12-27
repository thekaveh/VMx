# Security Policy

## 1. Supported Versions

VMx applies security fixes to the current source line and to the latest stable
release of each published distribution. Older releases and historical commits
are unsupported; upgrade before requesting a backport.

| Distribution | Supported line |
| --- | --- |
| Repository source and unpublished flavors | Current `main` |
| Python (`vmx` on PyPI) | Latest stable PyPI release |
| Swift (`VMx` through SwiftPM) | Latest stable GitHub release |
| TypeScript (`@thekaveh/vmx`) and React adapter (`@thekaveh/vmx-react`) on npm | Latest stable npm release |
| C# (`VMx`), Rust (`vmx-rs`) and Vue adapter (`@thekaveh/vmx-vue`) | Current `main` until the first public registry release; latest stable release thereafter |

The compatibility matrix describes implementation compatibility, not a promise
to maintain every historical package line.

## 2. Reporting a Vulnerability

Report security issues privately, not in public issues. Email
`kaveh.razavi@gmail.com` with subject `[VMx security]`. GitHub private
vulnerability reporting is not currently enabled for this repository, so the
public issue tracker and Security-tab issue flow are not confidential channels.

You will receive an acknowledgement within 72 hours. Coordinated disclosure
timelines are negotiated case by case.

## 3. Secret Scanning and Allowlist Review

Pull requests and protected-branch pushes run Gitleaks, and the weekly security
workflow scans repository history. The secret-scanner allowlist is
`.gitleaksignore`. It holds only exact finding fingerprints, and a comment in
the file explains why each value is non-secret. If a verified false positive
requires an entry, add its exact fingerprint there with such a comment; broad
path, rule, or regular-expression exclusions are not accepted.
