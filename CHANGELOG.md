# Changelog

## Unreleased

## 0.1.0-alpha.8

- Add shared connection admission, retry timing, mailbox decisions and blob progress APIs for application consumers.
- Add exact-length blob checksums, paged verification and constant-size stream checkpoints for resumable transfers.
- Share host-selected identity fingerprints and certificate profiles while preserving consumer-owned authorization.
- Upgrade all seven coordinated crates together.

## 0.1.0-alpha.7

- Coordinated integration release of the seven SDK crates. The SDK implementation,
  public APIs, wire formats and stored data formats match alpha.6.
- Consumers can upgrade all seven exact pins and refresh their Cargo lockfiles.
  Mesh Talk owns the account-delivery and profile-publication changes verified
  alongside this release.

## 0.1.0-alpha.6

- Enable the connect crate's optional `device-handshake` feature to start an
  empty-prologue Noise XX handshake directly with a device identity. Both roles
  interoperate with the raw-key constructors. The caller retains peer admission
  and application authentication.

## 0.1.0-alpha.5

- Update the Noise dependency to snow 0.10.3 and the coordinated lockfile to
  patched curve25519-dalek 5.1, retaining the existing Noise suite and prologue.
- Derive scoped peer keys with device-owned X25519 and HKDF-SHA256. The caller
  authenticates the peer and supplies the salt and context.
- Enable the identity crate's optional `ratchet-responder` feature to initialize
  a compatible responder without exporting device secrets to the application.
- Upgrade all seven exact pins together. Existing identity and ratchet checkpoint
  formats are preserved.

## 0.1.0-alpha.4

- Centralize exact SDK dependency requirements and enforce production crate
  dependency direction in CI.
- Consolidate the bounded and complete replication pull loops while preserving
  their limits, progress reporting and commit behavior.
- Share chunk integrity checks between blob source selection and sparse staging.
- Document crate and module responsibilities, dependency direction and state
  ownership. Upgrade the seven coordinated crates together.

## 0.1.0-alpha.3

- Add CI regression checks for loopback performance, routed IPv4 sync and
  interrupted weak-link recovery.
- Clarify integration APIs, published-version boundaries and release verification.

- Add workspace and changed-line coverage gates, downloadable LCOV reports,
  workflow and script linting, spelling checks and unused-dependency checks.
- Check dependency licenses and sources, review newly introduced advisories
  and scan Git history for secrets.
- Require successful main-push SDK coverage and three-platform verification
  for the exact commit before registry publication.

- Simplify persistent reader turns with SDK-owned checkpoint selection.
- Add a Double Ratchet receive operation that installs state after host commit.
- Refresh crate documentation and add standalone signing and blob recipes.

## 0.1.0-alpha.2

- Improve source-alpha onboarding with task-based entry points and a pinned TCP/SQLite recipe.
- Add standard error source chains for reader/range/driver failures and a bounded body-fetch operation without commit acknowledgement.

- Maintain the SQLite reference index transactionally without per-turn rebuilding;
  share compressed-prefix mathematics and opt-in development reader conformance probes.

- Add bounded persistent-reader preparation with typed failures and commit-gated
  checkpoint release; retain host-owned body verification, transactions and policy.

- Share reader snapshot qualification and summary-frame admission with custom
  host checkpoints, without moving authorization or causal-repair policy.

- Share finite-window pagination across host-owned cursors and record IDs while
  retaining the neutral mailbox convenience types and serialized page layout.
- Add checked depth-only range summary composition for persistent adapters.
- Serialize snapshot updates with OS leases and retain verified recovery backups
  after failed installation/restoration; retries recover interrupted updates.

- Clarify host-owned storage/discovery responsibilities and historical crypto
  profile compatibility; pin HKDF outputs and receiver checkpoint bytes.
- Strengthen architecture guards for compact application references and aliased
  or target-specific Cargo dependencies. Repository checks require Python 3.11+.

- **Breaking:** remove account lifecycle timestamps and implicit sender-chain
  refresh policy; expose explicit generation-checked receiver rebase candidates.
- **Breaking:** split typed mailbox model/store/transport/client from optional
  `wire` and `spool` features; MFOM2 requests carry count/payload allowances.
- Add configurable spool limits and manual retention, byte-aligned discovery,
  backend result validation, and independent adapter/retention regression tests.
  MFMSP1 durable journal bytes remain compatible.

- **Breaking:** remove application-specific event/wire/round APIs and the `legacy-wire` feature;
  consumer-owned protocol crates preserve application compatibility.
- **Breaking:** introduce neutral node/account identity and signed discovery profiles;
  applications retain their old identifier/certificate domains explicitly.
- **Breaking:** mailbox stores opaque records with neutral wire/disk profiles;
  recipient-pair envelopes move to consumer-owned adapters.
- Add independent bounded protocol capability negotiation, source boundary guards,
  and a generic durable mailbox example. See `docs/business-neutral-migration.md`.

- Add typed SDK diagnostics, committed progress callbacks, and durability reports.
- Add source/scope-bound recent-history pages with explicit older navigation and atomic cursor commits.
- Add fallible range-reader checkpoint APIs for disk-backed authorized indexes.
- Add total-turn pull budgets and an indexed range synchronization driver.
- Add cancellation-safe range checkpoints, compressed summaries and dedicated frames.
- Add bounded mailbox retrieval with atomic body/cursor acknowledgement and explicit reset.
- Publish coordinated 0.1.0-alpha.2 through GitHub Actions Trusted Publishing; alpha.1 remains immutable.

## 0.1.0-alpha.1

- Prepare the first coordinated registry alpha under `mesh-foundation-*` names.
- Preserve Rust library/import names; Git consumers must add package aliases.
- Add exact internal alpha dependencies, docs.rs configuration and prerelease checks.
- Support registry and Git local patch generation.

### Open-source preparation

- Add public-facing onboarding, crate guides, contribution and security policies,
  executable examples and an administrator launch checklist.
- Extend CI with default/minimal feature tests, rustdoc checks, dependency updates
  and scheduled advisory scanning; retain registry publication guards.

- Define private Git SDK releases, local Cargo overrides, and cross-platform verification.
- Retire interrupted peer sessions and reject concurrent writers to a mailbox spool.
- Centralize Have frame validation and inventory exchange in the replication round.
- Require that installed receive candidates match their sender-chain generation.
- Verify ordered attachment streams and isolate encrypted log replacements.
- Verify device certificates against the expected device signing key.

## Initial extraction (unpublished)

- Initial seven-crate extraction covering connectivity, replication, identity,
  end-to-end encryption, storage, offline mailbox, and blob primitives.
