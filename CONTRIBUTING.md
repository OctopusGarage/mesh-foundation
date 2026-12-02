# Contributing

Thanks for helping improve Mesh Foundation. Start with the [README](README.md),
[composition guide](docs/sdk-composition.md) and [security boundaries](docs/security-model.md).
For security issues, follow [SECURITY.md](SECURITY.md) rather than opening a public issue.

## Development

Install Rust with rustup and Python 3.11 or newer. The repository selects Rust 1.99.0 with
rustfmt and Clippy. This is the tested toolchain, not a minimum supported Rust
version promise. If Cargo comes from another installation, check `rustc --version`.

See [engineering quality](docs/engineering-quality.md) for CI, coverage and tooling.
Run from the repository root:

```sh
python3 -m unittest discover -s scripts -p "test_*.py"
python3 scripts/sdk.py check
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --all-features --all-targets
cargo test --locked --workspace --all-features --doc
cargo test --locked --workspace --no-default-features
cargo test --locked -p mesh-foundation-connect --no-default-features
cargo test --locked -p mesh-foundation-replication --no-default-features
cargo test --locked -p mesh-foundation-replication --no-default-features --features mesh-connect
cargo test --locked -p mesh-foundation-blob --no-default-features --features mesh-connect
cargo run --locked -p mesh-foundation-identity --example device_identity
cargo run --locked -p mesh-foundation-replication --no-default-features --example inventory
```

Build API documentation with warnings denied (POSIX shell):

```sh
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps
```

On PowerShell, set `$env:RUSTDOCFLAGS = "-D warnings"` before `cargo doc`.
See [SDK delivery](docs/sdk-delivery.md) for temporary local consumer overrides.

## SDK quality review

Run [Crapper](https://github.com/unclebob/crapper),
[Dryer](https://github.com/unclebob/dryer) and
[Mutator](https://github.com/unclebob/mutator) on the same SDK snapshot. Record
the revision, tool revisions, Rust version, platform and feature selection
alongside the results.

Collect workspace coverage:

```sh
rustup component add llvm-tools-preview
bash scripts/verify.sh coverage
```

Run Crapper with `--use-existing-coverage` and Dryer with `--threshold 0.8` on
`crates/*/src`. Investigate production functions whose CRAP is 10 or higher
and review each similarity candidate for an actual repeated decision. The
storage visitor tests are included only under `#[cfg(test)]`. If a tool reports
them as production entries, retain that fact alongside the raw output.

Run mutations in a disposable snapshot and use the affected crate's
`cargo test --locked -p <package> --all-features --all-targets` command. If
reusing an LCOV report in a different directory, map its SDK source paths to
the snapshot and check that the tool selected covered sites. Record executed,
surviving and uncovered sites. A successful exit with zero executed sites
provides no evidence about the test suite's ability to detect mutations.

## Propose a change

Discuss broad API or protocol changes in an issue before implementing them.
Include a small reproducer, expected behavior, crate/features, OS and Rust version
for bugs. Remove keys, message content, credentials and personal information.

Keep pull requests focused. Explain the user-visible effect, compatibility
implications and checks run. Add regression coverage for behavior changes;
exercise failure, cancellation and restart paths where applicable. Preserve wire
formats, event IDs and checkpoint compatibility unless the change explicitly
introduces a reviewed migration. Update rustdoc and the Unreleased changelog.
Do not silently suppress security advisories or relax input bounds to pass tests.

Maintainers review correctness, API shape, security boundaries and compatibility.
There is no guaranteed review time. Contributions are provided under the
repository's MIT license; retain attribution and disclose third-party source.
Be respectful, assume good intent and keep discussion focused on the work.

## Protected auto-merge

Dependabot PRs targeting main enroll automatically. For another ready same-repository
PR, a maintainer can apply the `auto-merge` label or use GitHub's Enable auto-merge
control. Enrollment requests a squash merge for the event's current head. GitHub queues eligible PRs and tests the queued change against the latest main
with the nine required SDK and security checks. The queue owns squash merging.
A cleanly mergeable PR can keep its existing head when main advances. Resolve failures and conflicts on the candidate branch. Use
GitHub's Disable auto-merge control to withdraw an enrollment and remove the
label to prevent enrollment at the next update.

The enrollment job runs on trusted base-branch workflow code and only calls the
GitHub API with the PR number and head SHA. It never checks out or executes PR code.
