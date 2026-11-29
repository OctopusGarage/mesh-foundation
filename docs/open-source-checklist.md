# Repository maintenance and release checklist

Use the [delivery guide](sdk-delivery.md) for the current publication workflow.

## Repository maintenance

- [ ] Keep active reviewers, a release owner and reachable contacts for private conduct and security reports.
- [ ] Verify GitHub private vulnerability reporting works and keep [SECURITY.md](../SECURITY.md) current.
- [ ] Review release source, fixtures and archives for secrets and personal data. Revoke any exposed credential promptly.
- [ ] Verify ownership and licensing of distributed source and third-party material. Preserve required notices.
- [ ] Review main branch protection and tag rulesets. Require PR review and the [SDK and security checks](engineering-quality.md#ci-checks), prevent force pushes and document any administrator bypass.
- [ ] Review Dependabot and security notifications and keep a maintainer assigned to triage them.
- [ ] Review the bincode maintenance advisory and migration plan in the [dependency policy](dependency-policy.md).

## Coordinated source release

1. Follow [SDK delivery](sdk-delivery.md), update the shared version and changelog,
   and verify API, wire and durable compatibility against consumers.
2. Tag the reviewed main commit with its matching annotated `vX.Y.Z` tag.
3. Wait for SDK verification and source archive checks to pass on that exact tag.
4. Download the `mesh-foundation-vX.Y.Z` workflow artifact; verify SHA256SUMS and
   confirm COMMIT matches the tag's full commit SHA.
5. Run the SDK workflow manually on the existing version tag with
   `create_draft_release` enabled to create a draft GitHub Release after verification.
   Configure the `release` environment with required reviewers before using it.
   The workflow checks asset hashes and commit identity. Include curated
   changelog notes, compatibility/migration information, the full SHA, source
   archive, COMMIT and SHA256SUMS. Inspect it before publishing. Workflow artifacts
   expire; published Release assets provide a durable download entry point.
6. Verify published assets can be downloaded by an unauthenticated user.
   Never replace an existing release tag to correct faulty source; cut a new version.

## Registry release

- [ ] Confirm all crate names, verified publisher identities, recovery access and owners.
- [ ] Review package metadata, README rendering and inclusion of license/notice files for every crate.
- [ ] Decide the minimum supported Rust version by testing the intended lockfile and feature sets; the pinned development toolchain alone is not an MSRV.
- [ ] Inspect `cargo package --list` for every candidate, including unexpected private files.
- [ ] Validate dependencies in publication order: identity/storage/E2EE, connect, replication, blob, mailbox. Optional and dev dependencies can constrain packaging too; recompute the actual graph rather than relying on this list alone.
- [ ] Run `cargo publish --dry-run` against the intended registry as dependencies become resolvable. A workspace path build does not establish registry readiness.
- [ ] Test a clean external consumer and docs.rs feature/target configuration.
- [ ] Verify each crate trusts the publishing workflow and the registry environment requires release approval.

## Ongoing engineering work

Parser fuzzing, restart fault injection, deeper API documentation, independent
security review and reproducible benchmarks are continuing projects. Choose bounded targets and measurable claims before adding tooling.
Keep advisory exceptions explicit, justified, owned and time-limited. Review
new coverage thresholds and merge automation against measured CI evidence.
