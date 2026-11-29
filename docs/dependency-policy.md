# Dependency policy

Dependabot proposes weekly Cargo and GitHub Actions updates. SDK CI must verify
updates; maintainers review API, feature, license, wire and persistence effects.
Actions are pinned to full commit SHAs; Dependabot maintains those pins.

The dependency security workflow runs cargo-audit 0.23.0 against the current
RustSec database on pull requests, merge candidates, main pushes and a weekly schedule. Known
vulnerabilities fail the job. Informational maintenance warnings remain visible
and require triage; there is no ignore list. A passing job is not a security audit.

Cargo-deny 0.22.1 checks licenses, bans and sources using the repository's
[`deny.toml`](../deny.toml). GitHub Dependency Review checks the candidate's
introduced dependencies for high and critical advisories. Gitleaks 8.30.1
checks Git history and redacts findings in job output.

```sh
cargo install cargo-audit --version 0.23.0 --locked --no-default-features
cargo audit
cargo deny --locked --all-features check licenses bans sources
```

## Bincode maintenance warning

As of 2026-11-24, `bincode` 1.3.3 has the informational unmaintained advisory
[RUSTSEC-2025-0141](https://rustsec.org/advisories/RUSTSEC-2025-0141.html).
RustSec lists no patched release. This is a maintenance warning, not a finding
that all uses of bincode are exploitable.

Bincode is used in compatibility codecs and persisted checkpoints. Replacing it
requires a versioned wire/storage design, golden fixtures, bounded decode review
and consumer migration tests. Keep this warning visible; do not suppress it or
claim the dependency tree is warning-free. Repository maintainers should review
this decision by 2027-02-24. Any new
vulnerability advisory must be assessed separately and remains blocking.

Before redistribution, inventory dependency license expressions with Cargo
metadata and inspect actual license/notice files for the shipped source and
artifacts. A registry SPDX expression alone is not a complete provenance review.
Preserve notices required by the selected licenses. Each SDK crate includes a
copy of the workspace MIT LICENSE for packaging.
