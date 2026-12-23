# mesh-foundation-blob

Chunk encryption, integrity verification and bounded blob transfer.

Start with `FileKey` and chunk functions. Optional `mesh-connect` enables session transfer adapters. Hosts provide trusted manifests, stage bytes until verification succeeds and own consent, retention and scheduling.

Use `BlobStreamVerifier` when only the byte length is known. Feed ordered
bytes with `push`, then call `finish` with the expected SHA-256 digest.
Replay any retained prefix before appending a resumed transfer.
For in-memory retries, clone the stream before feeding a range and
replace the original only after accepting the complete range. Use
`BlobVerifier::for_layout` when individual chunk lengths must also match.

Use `BlobStreamVerifier::checksum` to generate a commitment from a complete
local source. Use `finish` to compare received bytes with a known commitment.
For paged manifests, pass the authenticated digest for one index to
`BlobLayout::verify_chunk`. The host checks page identity and signature and
verifies the whole file before publication.

For resumable content, start with `BlobLayout` and `SparseBlobReceiver`.
Use a dedicated staging directory for each object version. Restore verified
chunks with `restore`, fetch missing chunks with `download`, and expose
the assembled content only after final verification. The Rustdoc example in
the current checkout demonstrates staging, restart and verification.

## Development and documentation

From the workspace root:

```sh
cargo test --locked -p mesh-foundation-blob
cargo doc --locked -p mesh-foundation-blob --all-features --no-deps --open
```

This crate is part of [Mesh Foundation](https://github.com/OctopusGarage/mesh-foundation).
All seven crates share a version and Git revision. Published on [crates.io](https://crates.io/crates/mesh-foundation-blob) at `0.1.0-alpha.2`.
[API documentation](https://docs.rs/mesh-foundation-blob/0.1.0-alpha.2/mesh_blob/).
Use exact alpha pins, or a reviewed full Git SHA during development. See the [delivery guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/docs/sdk-delivery.md)
for registry aliases and local overrides.

See the repository [README](https://github.com/OctopusGarage/mesh-foundation#readme),
[contribution guide](https://github.com/OctopusGarage/mesh-foundation/blob/main/CONTRIBUTING.md)
and [security policy](https://github.com/OctopusGarage/mesh-foundation/blob/main/SECURITY.md).
Licensed under MIT; see the workspace LICENSE.
