# Composing Mesh Foundation

These interfaces are available in published alpha.2 unless marked as current
checkout only. See the [migration guide](business-neutral-migration.md) for alpha.1 upgrades.

For a task-to-entry-point choice and the first runnable persistent peer exchange,
start with [first integration](getting-started.md). This guide owns the detailed
host contracts.

## Packed chunk progress (current checkout only)

Use `mesh_blob::bitmap` for a host-owned checkpoint when chunk proofs arrive
in pages. Bound indices by the admitted layout before calling `mark`. Index
zero occupies the low bit of byte zero. Short checkpoints imply missing
chunks and `count` ignores padding beyond the declared total. Use `missing`
with a bounded range and `clear` to invalidate failed checks. The host owns
version binding, proof validation, durable commit and final verification.
With a complete authenticated digest table, prefer `SparseBlobReceiver`.

## Admission and transient work (current checkout only)

- Use `BlobLayout::chunk_range` after comparing the declared count with the
  computed count. It returns a byte offset and exact length, including an
  empty object and a short final chunk.
- Keep one `mesh_connect::admission::Gate` per resource. Bound gate creation
  and pending requests at the host. Drop a waiter on cancellation and retain
  the lease until the admitted operation actually retires. Each priority is
  FIFO and a waiting ordinary request follows a control turn.
- Supply a `RetryPolicy` to `mesh_connect::retry::RetrySchedule`. Use one
  schedule per owner, the original token for completion and a changed route
  key to invalidate stale hints. Local deferral preserves remote failure
  history. Route estimates from `timing::Latency` are advisory.
- Give `signal::SignalQueue` endpoint identities, bounds and the original
  monotonic deadline. Discard queued signals on loss of the receive lease.
  Forwarding authorization and durable evidence remain host responsibilities.
- Call `mesh_mailbox::admission::deposit` after scope authorization and exact
  record lookup. On `CheckUsage`, read live usage and retry inside the same
  transaction. Only acknowledge after commit. Use one clock unit per call
  to `lease_update` and count only active slots.
- Use `mesh_mailbox::outbox::Route` with canonical endpoint IDs. Keep a
  possibly submitted intent pinned across restarts. Supply a transfer receipt
  only after checking its intent, owner and authorization. Recheck before
  commit. Use `retry_action` to keep recovery from overriding a pause.
- Web hosts can use `mesh_e2ee::ratchet::Header` and the public receive bounds
  in `ratchet::state` without passing device secrets across the binding.

## Select mechanisms, define your own application

| Need | Crate / entry point | Host responsibilities |
| --- | --- | --- |
| Authenticated encrypted byte stream | `mesh_connect::PeerSession` | Trusted peer keys, admission, deadlines and reconnect scheduling |
| Protocol/version agreement | `mesh_connect::capability` | Application protocol IDs, authenticated negotiation and dispatch |
| Signed discovery | `mesh_connect::discovery::announce` | Namespace, capability meaning, freshness and trust |
| Scoped inventory and differences | `mesh_replication::{CompleteInventory, inventory_session, range}` | Authorized finite snapshots and index maintenance |
| Bounded opaque bodies | `mesh_replication::{pull, driver, history}` | Record schema, verification and atomic durable commit |
| Signing and certificates | `mesh_identity::{device, account}` | Account trust, enrollment, revocation and application identifiers |
| End-to-end encryption | `mesh_e2ee::{ratchet, sender_key}` | Key establishment/distribution, membership policy and atomic checkpoint commit |
| Durable encrypted records | `mesh_storage::record_log` | Indexed models, path ownership and lifecycle |
| Store-and-forward opaque bytes | `mesh_mailbox::{model, ports, client}` | Authentication, payload encryption, recipient addressing, expiry scheduling and federation |
| Verified large content | `mesh-blob` | Manifests, consent, staging, publication and retention |

`mesh-replication` has no default features and no application event enum.
`mesh-connect` without default features still provides sessions and capability
version intersection. Its optional `signed-discovery` feature adds identity and
serialization for neutral advertisements. Mailbox production code depends only
on generic replication, not account or device identities; storage and wire codecs are optional. Blob's optional
`mesh-connect` feature provides the direct byte-session adapter.

## Glossary

| Term | Meaning in the SDK |
| --- | --- |
| Scope | Host-defined namespace for records and reconciliation. The host separately authorizes access to it. |
| Source snapshot | Finite view of one source revision. A complete inventory describes the IDs in that view. |
| Opaque record | Content-addressed bytes whose schema, authenticity, and admission policy belong to the application. |
| Turn | One bounded unit of synchronization work. The host schedules further turns. |
| Cursor | Position in an ordered source or mailbox window. The host persists it together with the records it acknowledges. |
| Checkpoint | Retained reconciliation state tied to the relevant source and local views. The replication driver can rebuild its work from durably committed data. |
| Durable commit | Host acceptance of a batch at the persistence boundary. A successful callback permits the SDK to acknowledge that progress. |
| Writer lease | Exclusive spool path ownership held from before replay until the open spool is dropped. |

## Safe composition order

1. Define application-owned protocol IDs, record schemas and scope identifiers.
   A forum may define posts, revisions and withdrawals; a chat application may
   define membership changes. Neither vocabulary is part of this SDK.
2. Authenticate a pinned session and apply current host admission policy.
   A signed discovery capability is a hint, never permission or a session binding.
3. Negotiate a supported protocol/version using bounded capability descriptions.
   `capability::negotiate` intersects two validated version ranges. It is a pure
   mechanism: hosts exchange and authenticate those descriptions themselves.
4. Capture an authorized source snapshot. Compare summaries or bounded inventory,
   then retrieve bodies under record, byte, request and scan budgets. SDK recent
   pages operate on opaque ordered records, not a special chat Message type.
5. Authenticate application payloads and recheck current access. Atomically commit
   accepted bodies, cryptographic receive state and the corresponding cursor.
   A failed/cancelled batch must not acknowledge progress it did not commit.
6. Schedule another bounded turn through the application's existing owner.
   Page exhaustion proves only that source snapshot's coverage, not global equality.

## Opaque mailbox profile

`Record::new(scope, bytes)` content-addresses opaque bytes under that scope. Hash
integrity is independent of frame size and cannot establish authorship or permission.
Hosts encrypt/authenticate payloads and check current access before accepting them.

`MailboxStore` is the synchronous authorized backend port; `MailboxTransport` is
the asynchronous carrier port. `client::sync_turn` only consumes typed pages and
records. It creates no timer, network connection or background worker. Its default
turn allows 200 records, 1 MiB of raw payload and eight operations, with up to eight
pages of 64 IDs. Smaller caller budgets propagate to both discovery and body
retrieval. Byte-aligned discovery avoids selecting more bodies than a turn can
accept. A record larger than the available allowance produces an explicit error;
it is never acknowledged as an empty completion. Failed/cancelled batches leave
that batch's cursor uncommitted; earlier successful atomic commits remain valid.

The optional `wire` feature supplies `WireTransport` over `ReconciliationSession`,
`wire::sync_turn`, RPC codecs and dispatch. Its `MFOM2` profile carries page and
payload allowances in Delta/Get requests. This adapter imposes its own bounded
frame profile, independently of the typed model. Service dispatch also validates
backend results before emitting them. The earlier unreleased `MFOM1` wire is
rejected; published alpha.1 and application-defined protocols remain separate.

The optional `spool` feature supplies `Spool::open_configured` and `SpoolOptions`:
record/query limits are independent of wire limits. Choose `Retention::Manual`
for host-triggered clearing or `WindowAge` for the entire first-seen window, not
per-record TTL. The convenience open methods preserve first-window-age behavior.
The spool owns its writer lease, encoded-storage quotas and destructive epoch.
Retention timestamps stay private to storage; cursors carry source/snapshot
identity and position. Initial empty retrieval followed by an append resumes
normally. Clearing/expiry invalidates old cursors. The `MFMSP1` disk layout is
unchanged and covered by an independently constructed historical journal fixture.
A custom backend may implement another retention/index policy.

Both features are enabled by default for convenience; use `default-features =
false` for the pure model/ports/client, or enable either feature independently.
Run these examples from the workspace root:

```sh
cargo run --locked -p mesh-foundation-mailbox --no-default-features --example typed_mailbox
cargo run --locked -p mesh-foundation-mailbox --no-default-features --features spool --example opaque_mailbox
```

## Application compatibility belongs to consumers

Applications own event IDs, record-kind discriminants, fingerprint domains,
certificates, discovery metadata, compatibility negotiation and existing disk
formats. Keep those codecs in consumer-owned modules and adapt them to generic
session, storage and quota mechanisms. The SDK does not define application schemas.

Cryptographic ratchets, sender-key state machines and encrypted record framing
remain reusable SDK mechanisms. Keeping a stable cryptographic checkpoint is
separate from retaining an application's group lifecycle or access policy.

Neutral account identities contain signing material, not creation dates or a
wall-clock lifecycle. Applications retain that metadata in their own schema.
Sender-key recovery uses explicit `prepare_rebase` and generation-checked
`install`; hosts authenticate the distribution and decide when rebasing is
allowed. Persist the candidate checkpoint atomically with the host state. No
implicit gap threshold inside the SDK decides application recovery policy.

## Boundary review criteria

Keep mechanisms when their contract is useful without knowing application record
kinds: signing/certificates, pairwise or multi-recipient cryptography, encrypted
logs, scoped hashes, finite snapshots, bounded retrieval and verified blob bytes.
A sender key is a cryptographic primitive; it does not imply a chat group model.
An account certificate is a key binding; it does not imply registration, profile,
creation date, membership or recovery policy.

Move application schemas and decisions to the consumer: post/message types,
announcements, membership/roles, profile metadata, recipient addressing, consent,
compatibility domains, scheduling and authorization. Configurable limits are
resource controls, not application schemas. Defaults remain documented and
replaceable; the SDK does not infer a seven-day business history rule.

Versioned wire and disk profiles may remain supplied SDK adapters, provided the
model and operation can be used independently. Keeping a historical checkpoint
magic value preserves encrypted local data compatibility; it does not import the
application's event model. Changing those bytes merely to rename a prefix would
create a migration without improving the module boundary.


Architecture guards parse actual Cargo dependency package names, including aliases
and target-specific tables. Source checks also catch compact application names.
Only the three exact historical KDF byte literals are exempted at their reviewed
source location; new references on that line still fail. These checks catch known
regressions, not arbitrary application semantics. Semantic review and independent
consumer tests remain necessary. See the E2EE crate README for the retained
cryptographic compatibility profile.

## Persistent synchronization composition

The high-level `SyncDriver` currently owns an in-memory `RangeIndex`. SQL hosts
can implement `RangeRead` and use `Checkpoint::for_reader`/`accept_reader` without
materializing a tree on each query. `Summary::{empty,leaf,combine}` and
`singleton_summary` define the same canonical hashes for independent index writers.
Custom checkpoints can use `ReaderBinding::valid_reader` for scope, authority,
root/revision and pinned-view qualification, and `SummaryFrame::validate_for`
for frontier/frame admission. These checks do not mutate progress or grant access;
read errors remain distinct from invalidation. Read all required facts before
advancing a checkpoint, and retain or discard discovered work with its commit.
The host owns SQL transactions, snapshot qualification, commit atomicity and
scheduling. Keep policy/causal recovery outside this shared mathematical kernel.

### Commit-gated persistent reader turns

Use `reader::prepare_resuming` in the current checkout with an optional
committed checkpoint and a pinned `RangeRead`. It selects or restarts the
frontier after checking the binding. Use the published alpha.2 `reader::prepare`
path for externally selected checkpoints and explicit invalidation. Supply named
`ReaderSource` facts, per-turn query/record allowances, current authorization and
bounded frame exchange. It does not mutate the original checkpoint. A prepared
turn exposes only missing IDs, examined queries and source-local discovery
progress; the next checkpoint is private. In the current checkout, `prepared.fetch_and_commit` fetches one bounded batch
and checks its IDs and aggregate body size. The fetch adapter still bounds
decoding before allocation. With alpha.2, fetch and validate bodies in the host
before calling `prepared.commit`. The current checkout also supports that path.
The host's synchronous atomic callback verifies application signatures,
requalifies source, view and authority inside the transaction, and leaves bodies,
receive state and cursor unchanged on error. Only callback success releases the
next checkpoint. Cancellation or body-fetch/commit failure drops the prepared
turn and retains the prior checkpoint; idempotent restart reads committed data.

Use the returned checkpoint only with the same pinned local snapshot. If it has
changed or expired, restart from a fresh committed snapshot. `Complete` describes
that finite discovery frontier, never global equality or recipient delivery.
A record allowance smaller than one leaf batch returns `RecordAllowance`, not
empty completion. A batch that only exceeds the remaining allowance is retained
for the next turn; query work is still charged. Local read failure, remote query
failure, invalid frames and invalidation remain distinct typed errors.

This is one bounded operation, not a persistent runtime, SQL schema or causal
repair engine. The lower-level interfaces remain appropriate for application
checkpoints with specialized repair policy. Defaults create no timer or task.

The runnable `sqlite_sync` example maintains compact leaf/branch summaries in
actual SQLite transactions with bodies and the reader revision. Snapshot creation
reads a metadata scalar; prefix queries use indexed endpoint seeks and canonical
unary lifting, without collecting all IDs or rebuilding the tree per turn. For N
records the derived table holds at most 2*N-1 rows. Tests pin read-only snapshot
preparation, indexed lookup plans, canonical hashes, rollback, revocation,
cancellation and idempotent reopen. The host retains navigation across no-body turns and returns
explicit completion; a zero committed count is never treated as exhaustion.
Changed reader versions restart from committed data. Inserts touch a fixed
256-bit path; this is
an append-only single-writer illustration, not a production schema, concurrent
snapshot manager, encrypted database, deletion implementation or latency SLA.
Earlier unindexed example databases require an explicit migration and are never
silently treated as empty.

For a custom persistent adapter, enable `test-observability` in a development
dependency and call `test_support::check_reader` with a canonical `RangeIndex`,
selected prefixes and present/absent ID probes. It checks sampled summaries,
membership, read errors and revision stability; it does not certify all possible
queries or authorization. The same bounded probe runs against the maintained
SQLite example and the application's real SQL adapter. Add backend-specific
transaction rejection/rollback, source retirement, cancellation and reopen tests;
these remain host contracts, not generic application-policy test ports.

Validate each production adapter against its actual persistence and authorization
rules. A passing example or independent consumer test does not certify every
application path or imply that it uses the high-level driver.

The optional blob session adapter intentionally uses mesh-connect framing and
errors. Use the transport-independent chunk interfaces for other carriers; extend
the session port only when a real additional carrier needs it.

## Shared finite-window pagination

`delta::WindowSelection<C, I>` and `WindowScan<C, I>` own bounded ordinal selection,
lookahead, pinned upper windows and completion/reset transitions. `DeltaCursor`
lets a host qualify its own binding and expose only `DeltaPosition`; updating the
position must preserve identity/epoch/host metadata. `WindowPage<C, I>` has the
same four-field page shape. The existing neutral `DeltaSelection`, `DeltaScan`
and `MailboxDeltaPage` names remain concrete convenience aliases.

An application with a historical protocol can implement this small cursor port,
retain its old serialized cursor and IDs, and impose its own request ceiling.
It must not omit historical binding fields when implementing `accepts`. The SDK
neither interprets those fields nor gains authority from a cursor. Page completion
is still source-local; the host commits bodies and cursor together.

Persistent range writers can call `Summary::combine_at_depth` with a known parent
depth. It checks leaf depth and count overflow without constructing synthetic
prefixes; `Summary::combine(Prefix, ...)` remains available and uses the same rule.
