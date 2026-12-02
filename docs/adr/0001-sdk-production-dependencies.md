# ADR 0001 — Govern production SDK dependencies

Status: Accepted

The workspace publishes seven coordinated crates. Internal requirements are
exact pins because a prerelease consumer must receive a coherent set of
packages. Independently published crates need those version requirements even
when local builds use path dependencies. The package version and Cargo
dependency requirements are distinct fields.

Keep package and path requirements in the root workspace manifest. Let
members inherit each dependency and specify their local feature additions and
optionality. Declare the intended SDK production edges in the existing
release check, using Cargo's resolved dependency names and kinds. Normal and
build dependency additions require updating that policy alongside the
architecture decision. Development dependencies retain exact pin enforcement.

Retaining local requirements would preserve the repeated release edits.
Generating manifests would replace the repetition with a custom pre-build
step. Cargo inheritance gives one declaration per dependency and preserves
ordinary workspace builds and crate packaging. A denylist of individual
problem edges would leave future cross-layer dependencies unconstrained.

Device identities may optionally initialize an E2EE responder from their owned
X25519 key. The opt-in `ratchet-responder` edge keeps private key access inside
the key owner. E2EE remains independent of device identity and consumers select
their own authenticated session root and persistence policy.
