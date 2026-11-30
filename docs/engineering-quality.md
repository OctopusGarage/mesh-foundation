# SDK engineering quality

The SDK checks all seven Rust crates and their supported feature combinations.
The repository maintainers own these checks and review changes to their scope
and thresholds alongside the code that motivates them.

## CI checks

| Check | Scope |
| --- | --- |
| `SDK / verify (ubuntu-latest)`, `verify (macos-latest)`, `verify (windows-latest)` | Locked toolchain and dependencies, Python repository policy tests, formatting, Clippy with warnings denied, default/all/minimal features, isolated feature checks, examples, doctests and rustdoc |
| `SDK / quality` | Workflow lint, shell lint, spelling, unused dependency declarations and Rust coverage |
| `SDK / network` | Optimized loopback timing, isolated routed IPv4 synchronization, weak-link interruption and durable recovery |
| `Dependency security / audit` | RustSec advisories for the lockfile |
| `Dependency security / supply-chain` | Dependency licenses, crate bans and allowed sources |
| `Dependency security / dependency-review` | Newly introduced high or critical advisories on PRs and merge groups |
| `Dependency security / secret-scan` | Redacted Gitleaks scan of Git history available to the checkout |

In GitHub, enable Dependency Graph and select these named checks in the main
branch ruleset after an initial hosted run. Require reviewed pull requests and
protect release tags. If using a merge queue, confirm all required checks
report on a queued candidate. The SDK workflow verifies source archives on version tags. A separate workflow
publishes crates.io packages. See [SDK delivery](sdk-delivery.md).

## Run locally

From the SDK root, run:

```sh
bash scripts/verify.sh quick
bash scripts/verify.sh tooling
rustup component add llvm-tools-preview
bash scripts/verify.sh coverage
git fetch origin main
bash scripts/verify.sh coverage --base origin/main --min-patch 80
```

The tooling command uses actionlint 1.7.12, ShellCheck 0.11.0,
cargo-machete 0.9.2 and typos-cli 1.47.2. Coverage uses cargo-llvm-cov 0.8.7.
Use matching versions to reproduce CI. See [Contributing](../CONTRIBUTING.md)
for the broader test matrix and [dependency policy](dependency-policy.md)
for the local dependency checks.

If a system installation takes precedence over rustup, prepend the pinned
toolchain directory before running coverage:

```sh
sdk_rust_bin=$(dirname "$(rustup which --toolchain 1.99.0 cargo)")
PATH="$sdk_rust_bin:$PATH" bash scripts/verify.sh coverage
```

## Published consumer checks

Run the standalone consumer evals with Python 3.11 or later, Cargo, access to
crates.io, and the local release tag `v0.1.0-alpha.4`. If the tag is missing,
fetch it with `git fetch origin tag v0.1.0-alpha.4`.

```sh
python3 scripts/consumer-evals/run.py --results target/consumer-evals/results.jsonl
```

The runner creates isolated Cargo projects, pins SDK packages to the release,
and uses the tagged peer and Mailbox examples. The JSONL report includes each
case's command output and verdict. A successful suite run includes three
deliberately failing controls: stopping at an empty history page, bypassing a
denied peer commit, and enabling the Mailbox default features. The peer check
compares an in-memory checkpoint alongside persisted SQLite state.

## Coverage policy

The Linux CI job measures line coverage for tracked Rust source under each
workspace crate's `src/` directory with all features and targets enabled.
It uses executable lines reported in LCOV, including inline test code when
instrumented. The workspace floor is 95%. PRs and merge groups additionally
require 80% on instrumented added or modified lines. The patch comparison
uses the merge base of the event's base commit and the tested checkout.
Commit local production source before checking a patch. The report calls
out changed lines with no coverage mapping and reports a patch with no
executable lines as not applicable. If a changed file has added lines but no
instrumented LCOV record, the patch check accepts it only when the entire file
consists of blank lines, line comments, or simple module and import declarations.
The check reports those additions as uninstrumented and excludes them from the
patch coverage calculation. Other files with additions and a missing or empty
LCOV record fail the patch check.

See the [verification report](verification-report.md#ci-evidence-and-reproduction)
for measured workspace line coverage.

Review the per-crate figures and uncovered paths even when the workspace
passes. The report is uploaded as `sdk-coverage-<sha>-<run-attempt>` for
14 days. Coverage uses a fresh instrumented build directory by default so
prior artifacts cannot enter the report. Use workload and CI evidence when changing coverage thresholds. Keep protocol, persistence, restart and error-path tests tied to
observable behavior.

## Network and performance regression

See the [verification report](verification-report.md) for a measured CI
snapshot with workload, timings and recovery outcomes.

The Linux `network` job builds the pinned TCP-to-SQLite example in release mode.
It runs three fresh loopback transfers of 64 one-KiB records and records the
end-to-end duration. Each must finish within 10 seconds, a coarse regression
limit on shared CI machines. The duration covers authentication, discovery,
fetch and durable transactions.

The test also creates two IPv4 subnets joined by a forwarding namespace. It
checks an initial 24-record transfer and a fresh-session replay with zero
commits. The weak-link profile adds 25 ms delay with 8 ms variation, 1% loss,
and a 12 Mbit/s rate limit on each router egress. An interruption test waits
until a body request is received, takes the routed link down and releases the
held response while the link is still down. The same gated response is tested
with the route intact first. The client must reach its deadline with the 24
committed records intact. After restoring the link, a fresh session accepts
exactly eight additional records. The next reopen must commit zero. Every
successful transfer verifies the full set of expected IDs and the record
count in SQLite. The script allows 15 seconds for routed transfers and 45
seconds for successful weak-link transfers. The interrupted client uses its
own 12-second transfer timeout, with an 18-second process guard.

On a Linux host with `iproute2`, `netem` kernel support, and namespace
administration access, run:

```sh
cargo build --locked --release -p mesh-foundation-replication \
  --features mesh-connect --example persistent_peer
report=$(mktemp -d)
sudo sh scripts/network-regression.sh \
  "$PWD/target/release/examples/persistent_peer" "$report"
```

The script only shapes interfaces created in its namespaces and cleans them
up on exit. A Linux VM or a privileged Linux container with `ip` and `tc` can
run the same script with a Linux executable and a mounted writable report
directory. On macOS, the executable must be built for the container's Linux
architecture. The fixture uses fixed demo keys and synthetic data.

Read `results.tsv` for committed bytes, record counts and elapsed milliseconds.
The report also retains the route lookup, traffic-control counters and peer
logs. CI uploads it for 14 days. The routed topology exercises separate
broadcast domains and a forwarding hop. Physical Wi-Fi, WAN, NAT, cross-subnet
discovery and long-duration capacity require their own deployment tests.

## Verification by risk

Run the [SDK workflow](../.github/workflows/sdk.yml) for the release candidate
and record its revision, platform, Rust version and feature selection. Use
these checks to distinguish the evidence for each claim.

| Method or purpose | SDK evidence |
| --- | --- |
| Syntax, types, semantics and maintainability | Formatting, Cargo compilation, Clippy, rustdoc with warnings denied, architecture tests, Crapper complexity and Dryer duplication review |
| Unit, integration, end-to-end and runtime checks | Workspace test targets plus all runnable CI examples. The pinned TCP to SQLite example checks durable writes, reopen without duplicates and incremental sync. |
| Contracts and compatibility | Golden wire and checkpoint fixtures, feature-isolation builds, published-version signing and a standalone Cargo peer consumer. Run the three-platform CI matrix for OS evidence. |
| Properties and bounded model checks | The mailbox window test enumerates all 64 sparse histories of width six with six page sizes. It checks ordering, no duplicates, a pinned window across appends and revision advancement on completion. Its finite domain does not establish a general formal proof. |
| Fuzzing and mutation | Compare generated inventories with a standard-library set oracle. Track instrumented fuzz campaigns separately. Run Mutator in a disposable snapshot against a named target, recording executed, surviving and excluded mutations. |
| Static security and software composition | Review source findings with their context. RustSec, cargo-deny, Dependency Review and Gitleaks cover distinct advisory, policy, introduction and secret checks. |
| Dynamic security and resilience | Exercise pinned peer rejection, authorization revocation, bounded decoding, cancellation, interrupted writes and recovery with local integration tests. Host applications own endpoint exposure and deployment-specific security and chaos exercises. |
| Performance and memory | The [network regression](#network-and-performance-regression) covers end-to-end timing and routed recovery. Use workload-specific measurements for capacity claims. Sanitizers supply evidence for the instrumented target. |
| Coverage | Enforce workspace and patch line coverage through LCOV. Record branch, path or MC/DC coverage separately when the chosen instrumenter supports those metrics. |
| Smoke, exploratory and acceptance | Run the independent signing and persistent peer instructions in [First integration](getting-started.md). Review observed counts and errors alongside the automated results. |
| Distribution and compliance | Inspect the seven package file lists and verify local Cargo artifacts. Apply the license/source policy and [release checklist](open-source-checklist.md). Registry publication and production rollback require deployment-specific evidence. |
| AI/ML | The SDK exposes Rust libraries for peers and opaque records. It has no model, prompts, retrieval pipeline or agent runtime to evaluate. |
