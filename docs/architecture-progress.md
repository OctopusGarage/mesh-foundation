# Architecture progress

## Batch 1 — Workspace dependency governance

- Map production crates, state owners, compatibility boundaries and overlap.
- Inherit the SDK path and exact registry requirements from the root manifest.
- Enforce production dependency direction in the existing SDK CI release check.
- Compare effective Cargo metadata against the alpha.3 starting point, including
  feature additions, defaults, dependency kinds and exact requirements.
- Baseline workspace tests, the quick gate and tag validation passed on macOS.
  Locked effective metadata matched byte for byte. Independent review found
  no compatibility blockers.
- See [ADR 0001](adr/0001-sdk-production-dependencies.md) for the trade-offs.

## Batch 2 — One inventory pull loop

- Route the bounded turn and observed drain through one private batch loop.
- Keep the published drain and turn entry points and share their fetch, validation
  and synchronous commit sequence.
- Pin observed progress past the default turn and exact-budget completion in
  the public integration tests. Independent review identified the exact-budget
  case and found no behavioral blockers.
- See [ADR 0002](adr/0002-replication-pull-loop.md).

## Batch 3 — Canonical blob chunk integrity

- Use one manifest-backed length and digest rule for source retries, direct
  acceptance and staged verification. Keep the sparse receiver's layout and
  hashes private.
- Test distinct wrong-length and wrong-digest diagnostics before retrying
  another source and resuming from staged data.
- Independent review identified a cross-manifest gap in the proposed verified
  handoff. Keep acceptance as the checked write path. See
  [ADR 0003](adr/0003-blob-chunk-integrity.md).

## Prioritized backlog

| Priority | Work | Qualification |
| --- | --- | --- |
| P2 | Replace the mailbox core/profile source heuristic with a structural rule. | Pending tooling decision. The regex can miss grouped imports. A second partial parser has maintenance costs and limited coverage. Select an AST tool or a Rust visibility design when one can cover the supported module paths. |
| P2 | Evaluate convergence between driver and persistent reader turn orchestration. | Pending design decision. Demonstrate common progress and commit semantics with the in-memory and SQL consumers before moving policy. |
| P2 | Qualify candidate stateful storage and crypto consolidations. | Pending compatibility decision. Preserve existing wire domains, checkpoint encodings, atomicity and journal replay fixtures. |
| P3 | Assess typed error and I/O diagnostic consistency per crate. | Preserve public variants and causal errors. Use existing test and operational evidence to select specific paths. |
