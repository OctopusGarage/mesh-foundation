# Mesh Foundation

[![SDK](https://github.com/OctopusGarage/mesh-foundation/actions/workflows/sdk.yml/badge.svg?branch=main)](https://github.com/OctopusGarage/mesh-foundation/actions/workflows/sdk.yml)
[![Dependency security](https://github.com/OctopusGarage/mesh-foundation/actions/workflows/security.yml/badge.svg?branch=main)](https://github.com/OctopusGarage/mesh-foundation/actions/workflows/security.yml)
[![crates.io](https://img.shields.io/crates/v/mesh-foundation-identity.svg)](https://crates.io/crates/mesh-foundation-identity)
[![docs.rs](https://img.shields.io/docsrs/mesh-foundation-identity/0.1.0-alpha.4)](https://docs.rs/mesh-foundation-identity/0.1.0-alpha.4/mesh_identity/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A modular Rust SDK for authenticated peer sessions, bounded synchronization,
and durable data exchange. Applications own trust, authorization and scheduling.

**Alpha** · Seven crates released together · CI tests Rust 1.99.0 on Linux,
macOS and Windows. The minimum supported Rust version is unspecified.

## Quick start

In a Cargo project, add the identity crate from the `0.1.0-alpha.4` release:

```sh
cargo add mesh-foundation-identity@=0.1.0-alpha.4 --rename mesh-identity
```

Use `mesh_identity::device::DeviceIdentity` to sign and verify bytes. The
[first integration guide](docs/getting-started.md) walks through signing and a
TCP peer exchange backed by SQLite.

## Crates and features

Registry package names use the `mesh-foundation-*` prefix.

| Crate guide | API docs | Use it for | Features |
| --- | --- | --- | --- |
| [mesh-connect](crates/mesh-connect/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-connect/0.1.0-alpha.4/mesh_connect/) | Pinned peer sessions and LAN sockets | `signed-discovery` enabled by default |
| [mesh-replication](crates/mesh-replication/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-replication/0.1.0-alpha.4/mesh_replication/) | Bounded inventories, reconciliation and incremental retrieval | Optional `mesh-connect` adapter |
| [mesh-blob](crates/mesh-blob/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-blob/0.1.0-alpha.4/mesh_blob/) | Verified and resumable chunk transfer | Optional `mesh-connect` adapter |
| [mesh-identity](crates/mesh-identity/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-identity/0.1.0-alpha.4/mesh_identity/) | Device and account signing and certificates | No default features |
| [mesh-e2ee](crates/mesh-e2ee/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-e2ee/0.1.0-alpha.4/mesh_e2ee/) | Pairwise ratchets, sender keys and checkpoints | No default features |
| [mesh-storage](crates/mesh-storage/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-storage/0.1.0-alpha.4/mesh_storage/) | Encrypted record logs and durable replacement | No default features |
| [mesh-mailbox](crates/mesh-mailbox/README.md) | [Rustdoc](https://docs.rs/mesh-foundation-mailbox/0.1.0-alpha.4/mesh_mailbox/) | Opaque records, bounded retrieval and durable spooling | `wire` and `spool` enabled by default |

The optional adapters are off by default. Reserve `test-observability` for
compatibility tests.

## Performance and reliability

CI measures loopback sync and verifies routed IPv4 recovery under delay,
jitter, packet loss, bandwidth limits and link interruption. See the
[verification report](docs/verification-report.md) for measured results and
the [engineering guide](docs/engineering-quality.md) to reproduce the checks.

## Documentation

- [Composition](docs/sdk-composition.md) · [Bounded sync](docs/bounded-sync.md) · [Recent history](docs/recent-history.md)
- [Security policy](SECURITY.md) · [Trust and failure model](docs/security-model.md)
- [SDK delivery](docs/sdk-delivery.md) · [Release notes](CHANGELOG.md) · [Alpha.2 migration](docs/business-neutral-migration.md)
- [Contributing](CONTRIBUTING.md) · [Support](SUPPORT.md) · [Governance](GOVERNANCE.md)

Licensed under [MIT](LICENSE).
