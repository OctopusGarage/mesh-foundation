# mesh-foundation-identity

Device signing identities and account-issued device certificates.

Start with `device::DeviceIdentity` and `account::Account`. Verify certificates against the expected device key; applications establish account trust, revocation policy and secure secret storage.

For an account certificate, start with
[`check_issuer_for_device`](https://docs.rs/mesh-foundation-identity/0.1.0-alpha.2/mesh_identity/account/struct.DeviceCertificate.html#method.check_issuer_for_device)
to verify the signature and bind it to the expected device. Match the returned
issuer against the application's trusted account and revocation state before
granting access. See the [standalone signing example](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/getting-started.md#first-registry-integration).

For device-key agreement, authenticate the peer through your protocol, then call
`DeviceIdentity::derive_peer_key` with its X25519 public key, your protocol salt
and HKDF info, and a caller-owned output buffer. The device keeps its private
key and rejects non-contributory peers. Use distinct contexts for distinct
purposes. Static agreement does not provide forward secrecy.

## Development and documentation

From the workspace root:

```sh
cargo test --locked -p mesh-foundation-identity
cargo doc --locked -p mesh-foundation-identity --all-features --no-deps --open
```

This crate is part of [Mesh Foundation](https://github.com/OctopusGarage/mesh-foundation).
All seven crates share a version and Git revision. Published on [crates.io](https://crates.io/crates/mesh-foundation-identity) at `0.1.0-alpha.2`.
[API documentation](https://docs.rs/mesh-foundation-identity/0.1.0-alpha.2/mesh_identity/).
Use exact alpha pins, or a reviewed full Git SHA during development. See the [delivery guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-delivery.md)
for registry aliases and local overrides.

See the repository [README](https://github.com/OctopusGarage/mesh-foundation#readme),
[contribution guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/CONTRIBUTING.md)
and [security policy](https://github.com/OctopusGarage/mesh-foundation/blob/main/SECURITY.md).
Licensed under MIT; see the workspace LICENSE.

## Host profiles (development checkout)

Use `profile::IdentityProfile` when an existing protocol uses the same
truncated fingerprint and account-plus-device certificate layout. Pin its
three byte prefixes in one host constant. Use the same profile to construct
the certified bytes on issue and verification. Never accept a prefix from a
remote peer or try alternate profiles after verification fails. A matching
public key across profiles does not transfer permissions or establish consent
to link accounts. Keep signing keys with the host.

## Alpha.2 neutral credential profile

Account certificate and account ID domains use versioned `mesh-foundation-*`
separators. Raw device key bytes remain unchanged; node fingerprints now use
`mesh-foundation-node-id-v1` through `node_id()` / `node_id_from()`. Applications
requiring historic product-specific device/account IDs and certificate signatures must
keep their original profile adapter; do not reinterpret existing signatures under
the new domains. Enrollment, trust, revocation and recovery remain host policy.

The neutral signing identity contains no account creation date or wall-clock
policy. Applications store lifecycle metadata separately from signing material
and retain historical account profiles in their own adapters.
