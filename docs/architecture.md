# SDK architecture inventory

This inventory describes the alpha.3 workspace starting at `09ae2d1` and
tracks subsequent batches in [architecture progress](architecture-progress.md).
[SDK composition](sdk-composition.md) defines the detailed host contracts.
Crate roots and crate READMEs define the supported Rust entry points.

## Production dependency graph

Arrows point from a consumer to a dependency. The label identifies the
consumer feature when the edge is optional.

| Consumer | Direct SDK dependencies |
| --- | --- |
| Identity, E2EE, storage | None |
| Connect | Identity (`signed-discovery`) |
| Replication | Connect (`mesh-connect`) |
| Blob | Connect (`mesh-connect`) |
| Mailbox | Replication, storage (`spool`) |

Cargo disallows production crate cycles. The release check governs additions
to this graph, including edges hidden behind feature or target conditions.
The feature-isolation matrix separately verifies feature combinations.
Test and example dependencies include peer identities and local transports.
They serve as consumers of the public interfaces.

## Module dependency map

The arrows show production modules that consume other mechanisms in their
crate. Child modules that implement a parent's private details appear together.

| Crate | Principal module edges |
| --- | --- |
| Identity | `account → device` for certificate verification. Both use root key generation. |
| Connect | `handshake → session`. The signed `discovery::announce → capability` edge validates advertised versions. Frame and session share root transport limits and errors. |
| E2EE | `sender_key → ratchet` for shared key derivation and nonce handling. `ratchet::state → ratchet::kdf`. Sender checkpoint encoding is local to `sender_key`. |
| Storage | `record_log → root crypto primitives`. |
| Replication | `driver → range, pull` and `reader → range, pull`. `history → pull::Record`. `inventory_session → session, pull framing limit`. `pull::session → pull, session`. Range and batch selection consume root ID and inventory types. |
| Mailbox | `client → model, ports`. `delta → model` and `ports → model`. `wire → client, model, ports, rpc`. `service → rpc, model, ports`. `spool → capacity, delta, model, ports`. `rpc → model`. |
| Blob | `session → download::ChunkSource`. `download → sparse` for manifest checks and staging. `sparse → receive` for layout and final verification. |

## Mechanisms and state ownership

| Owner | Modules and state | Host responsibilities |
| --- | --- | --- |
| Identity | `account` signs with account keys. `device` owns device signing, transport keys and certificates. | Enrollment, trust and revocation |
| Connect | `handshake`, `frame` and `session` own authenticated connection and framing state. `net` and `discovery` find candidates. `capability` computes version intersection. | Key pinning, admission, deadlines, reconnect, negotiation exchange |
| E2EE | `ratchet` owns per-peer chains and skipped keys. `sender_key` owns sender and receiver chains and checkpoint transitions. | Key distribution, membership and atomic checkpoint persistence |
| Storage | `record_log` owns encrypted framing, durable log I/O and replay. | Path ownership, keys, indexing and storage lifecycle |
| Replication | The crate root owns complete inventory. `range` owns canonical summary hashes, the index and frontier checkpoints. `reader` and `driver` qualify snapshots and arrange bounded progress. `pull` validates fetched bodies before acknowledgement. `history` owns ordered source traversal. `session` and `inventory_session` adapt carriers. | Pinned snapshots, authorization, record semantics, durable commit and scheduling |
| Mailbox | `model` defines scope, record identity and core validation. `delta` owns finite-window pagination. `client` owns per-turn progress over `ports`. `rpc`, `wire` and `service` own the frame profile. `spool` owns the journal, index, lease, retention clock and destructive epoch. | Authentication, recipient policy, client cursor persistence and expiry scheduling |
| Blob | `receive` owns layout validation and verification. `sparse` owns chunk staging and received positions. `download` owns bounded fetch orchestration. `session` is the optional carrier adapter. | Manifest provenance, consent, staging lifecycle and publication |

The SDK is a library workspace. UI, business schemas, application environment
configuration, account policy and background workers are consumer concerns.
Runtime limits are provided through typed per-operation and profile options.
The root Cargo manifest owns release configuration. The pinned Rust toolchain,
Cargo.lock and SDK workflows own the build and verification environment.
Typed errors communicate failures to the caller. Operational logging is local
to the relevant I/O mechanisms, and retry scheduling belongs to the host.

## Overlap and competing solutions

| Area | Inventory and assessment |
| --- | --- |
| Replication discovery | Complete inventory and bounded range traversal have different workload contracts. The in-memory driver and persistent reader reuse the range kernel but differ in checkpoint and commit ownership. |
| Replication and mailbox bodies | Ordered, bounded fetch validation has similar structure. Replication validates opaque IDs. Mailbox adds scoped content hashes and cursor qualification. Keep policy local to each domain. |
| Mailbox access | The typed ports, wire profile and durable spool are independently supported consumers of the model. The in-process and wire paths deliberately validate at their respective trust boundaries. |
| Blob access | Ordered verification, sparse staging and optional encrypted-session transport cover different access patterns. Source selection and sparse acceptance share the per-chunk integrity rule. Sparse staging reuses the ordered verifier for final verification. |
| Cryptographic and storage profiles | Noise transport, content ratchets, sender keys and encrypted logs protect distinct state. Golden fixtures qualify wire and disk compatibility. Dependency convergence here requires compatibility evidence for each profile. |
| SDK tooling | Cargo was already authoritative for resolved metadata. Exact internal requirements were repeated in member manifests. Workspace inheritance centralizes those declarations. |
| Naming and packaging | Published crate/module names and existing compatibility aliases are consumer contracts. Internal test-support modules and optional adapters are explicit Cargo features. |

The existing architecture checks cover application neutrality and selected
profile boundaries. [Engineering quality](engineering-quality.md) describes
feature isolation, network recovery, coverage and release verification.
See the [backlog](architecture-progress.md#prioritized-backlog) for open
questions and the evidence needed before changing these interfaces.
