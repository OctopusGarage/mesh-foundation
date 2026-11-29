# mesh-foundation-mailbox

Opaque scoped records, negotiated delta retrieval and durable mailbox spools.

Start with `Record::new(scope, bytes)`, `ports::MailboxTransport` and
`client::sync_turn`. The typed engine has no codec, filesystem or scheduler. Hosts
own payload authentication, admission, retention, scheduling and federation.

Use `default-features = false` for a custom carrier and store. Enable `wire`
for the SDK session profile and `spool` for its on-disk backend. Both are
enabled by default. For explicit retention, use `Spool::open_configured` and
choose manual clearing or first-window-age expiry. See the
[mailbox profile](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-composition.md#opaque-mailbox-profile)
for wire budgets and source binding. Age applies to the entire
retained window. Persist the returned cursor in the same transaction as the
accepted bodies.

## Development and documentation

From the workspace root:

```sh
cargo test --locked -p mesh-foundation-mailbox
cargo doc --locked -p mesh-foundation-mailbox --all-features --no-deps --open
```

This crate is part of [Mesh Foundation](https://github.com/OctopusGarage/mesh-foundation).
All seven crates share a version and Git revision. Published on [crates.io](https://crates.io/crates/mesh-foundation-mailbox) at `0.1.0-alpha.2`.
[API documentation](https://docs.rs/mesh-foundation-mailbox/0.1.0-alpha.2/mesh_mailbox/).
Use exact alpha pins, or a reviewed full Git SHA during development. See the [delivery guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-delivery.md)
for registry aliases and local overrides.

See the repository [README](https://github.com/OctopusGarage/mesh-foundation#readme),
[contribution guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/CONTRIBUTING.md)
and [security policy](https://github.com/OctopusGarage/mesh-foundation/blob/main/SECURITY.md).
Licensed under MIT; see the workspace LICENSE.

This page describes published alpha.2. Existing application envelope and wire/spool
compatibility profiles are host-owned; see [migration](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/business-neutral-migration.md).
Run `cargo run -p mesh-foundation-mailbox --no-default-features --example typed_mailbox`
for a carrier-independent example, or enable `spool` and run `--example opaque_mailbox`
for durable storage. Content integrity is not authentication or permission.
