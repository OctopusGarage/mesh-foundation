# mesh-foundation-storage

Encrypted records and durable append/rewrite primitives.

Start with the crate-level encryption functions and `record_log` module. Applications own encryption-key protection, indexes, transactions across data models and profile lifecycle.

| Need | Start with |
| --- | --- |
| Read a small log into memory | `EncryptedRecordLog::open` |
| Replay incrementally | `open_with_visitor` |
| Bound replay and write allocation | `open_with_key_and_frame_limit` |
| Acknowledge a synced append | `append_durable` |
| Replace or append a batch and inspect whether the directory was synced | `rewrite_report` or `append_batch_atomic_report` |

A replacement with pending directory sync is already visible. Retry `sync`
instead of repeating the replacement or batch. For a failed append that leaves
a poisoned writer, repair with `recover_failed_append` once storage is writable,
or reopen. Directory durability depends on the operating system and the
host's existing directory hierarchy.

## Development and documentation

From the workspace root:

```sh
cargo test --locked -p mesh-foundation-storage
cargo doc --locked -p mesh-foundation-storage --all-features --no-deps --open
```

This crate is part of [Mesh Foundation](https://github.com/OctopusGarage/mesh-foundation).
All seven crates share a version and Git revision. Published on [crates.io](https://crates.io/crates/mesh-foundation-storage) at `0.1.0-alpha.2`.
[API documentation](https://docs.rs/mesh-foundation-storage/0.1.0-alpha.2/mesh_storage/).
Use exact alpha pins, or a reviewed full Git SHA during development. See the [delivery guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-delivery.md)
for registry aliases and local overrides.

See the repository [README](https://github.com/OctopusGarage/mesh-foundation#readme),
[contribution guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/CONTRIBUTING.md)
and [security policy](https://github.com/OctopusGarage/mesh-foundation/blob/main/SECURITY.md).
Licensed under MIT; see the workspace LICENSE.
