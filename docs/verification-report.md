# Performance and reliability report

This snapshot records the network and coverage results for commit
[`8daec85`](https://github.com/OctopusGarage/mesh-foundation/commit/8daec85b5b78b9497645f7ed9d78def22880a316),
tested on a `main` push on 2026-11-29 UTC. See the
[SDK workflow history](https://github.com/OctopusGarage/mesh-foundation/actions/workflows/sdk.yml?query=branch%3Amain)
for newer runs.

## Performance smoke test

| Setting | Value |
| --- | --- |
| Runner | GitHub-hosted `ubuntu-latest` |
| Build | Rust 1.99.0, release profile |
| Fixture | Pinned TCP peer session with SQLite persistence |
| Workload | One client, one server, 64 records of 1 KiB each, fresh database per run |
| Timing window | Client connect and authentication through discovery, fetch, durable writes and completion |
| Loopback samples | 277 ms, 194 ms, 130 ms |
| Median | **194 ms** across three samples |
| Regression limit | 10 s per loopback transfer |

These samples describe a small end-to-end workload on a shared CI runner.
Throughput, tail latency and production capacity require workload-specific
measurements.

## Network recovery

The Linux runner connects two IPv4 subnets through a forwarding namespace.
The impaired profile configures 25 ms delay with 8 ms variation, 1% loss and
12 Mbit/s on each router egress. The two egress counters each recorded one
dropped packet during this run.

| Scenario | Observed result |
| --- | --- |
| Routed IPv4 | Committed 24 records, then zero on a fresh session |
| Impaired route | Committed 24 records, then zero on a fresh session |
| Response gate with route up | Released the held response and committed all eight new records |
| Response gate with route down | Client hit its deadline and SQLite still held the original 24 records |
| Route restored | A fresh session committed exactly eight new records. The next session committed zero. |

The fixture verifies the expected set of record IDs and database count after
every successful transfer.

## CI evidence and reproduction

- [SDK run](https://github.com/OctopusGarage/mesh-foundation/actions/runs/46214829554)
  passed Linux, macOS, Windows, quality and network jobs.
- [Network job](https://github.com/OctopusGarage/mesh-foundation/actions/runs/46214829554/job/141196422552)
  records the command and result; its artifact contains `results.tsv`, route
  and traffic-control details, and peer logs. CI retains artifacts for 14 days.
- [Coverage job](https://github.com/OctopusGarage/mesh-foundation/actions/runs/46214829554/job/141196422482)
  measured **97.39%** workspace line coverage from 7,714 of 7,921 instrumented
  lines across the seven crates.
- [Network reproduction guide](engineering-quality.md#network-and-performance-regression)
  documents prerequisites, the local command, deadlines and scope.

For a new snapshot, use the results from one successful `main` push and record
its full commit, run, workload and environment alongside the measurements.
