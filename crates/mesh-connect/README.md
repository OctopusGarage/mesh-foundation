# mesh-foundation-connect

Authenticated peer sessions and signed LAN discovery.

For an authenticated stream, dial with `PeerSession::connect` and the expected
X25519 peer key. On the listener, pass an admission predicate to
`PeerSession::accept`. Exchange bounded messages with `send` and `recv`,
and open a fresh session if a framed operation is interrupted. The
`signed-discovery` default feature can be disabled for session-only consumers.
Apply deadlines in the host around dialing, handshake and frame exchange.

## Development and documentation

From the workspace root:

```sh
cargo test --locked -p mesh-foundation-connect
cargo doc --locked -p mesh-foundation-connect --all-features --no-deps --open
```

This crate is part of [Mesh Foundation](https://github.com/OctopusGarage/mesh-foundation).
All seven crates share a version and Git revision. Published on [crates.io](https://crates.io/crates/mesh-foundation-connect) at `0.1.0-alpha.2`.
[API documentation](https://docs.rs/mesh-foundation-connect/0.1.0-alpha.2/mesh_connect/).
Use exact alpha pins, or a reviewed full Git SHA during development. See the [delivery guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-delivery.md)
for registry aliases and local overrides.

See the repository [README](https://github.com/OctopusGarage/mesh-foundation#readme),
[contribution guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/CONTRIBUTING.md)
and [security policy](https://github.com/OctopusGarage/mesh-foundation/blob/main/SECURITY.md).
Licensed under MIT; see the workspace LICENSE.

## Application protocols

Signed discovery uses the SDK-neutral `MFAN` v1 profile. Advertisements bind an
application namespace, up to 32 unique protocol/version capabilities, an opaque
metadata payload (at most 2 KiB), a label (at most 1 KiB), keys and endpoint.
Hosts must check the namespace and current trust policy before using a candidate.
A valid signature alone establishes neither authorization nor freshness.
`capability::negotiate` selects the highest overlapping version for one protocol;
the host binds the result to its authenticated session.

Application roles, account bindings and historical advertisement formats belong
to host-owned protocol adapters. They are not decoded by this profile.
