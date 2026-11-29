# ADR 0002 — Share the inventory pull loop

Status: Accepted

Retain the public complete-drain and bounded-turn interfaces. The complete
drain supports inline observation and uses the full per-batch budget each
time. The bounded turn additionally reports requests, bytes and whether the
captured difference is exhausted. Callers can distinguish exhaustion from a
turn that consumed its allowance.

The prior loops repeated selection, fetch error mapping, atomic commit and
progress reporting. A private loop now owns those steps and accepts an
optional turn budget. It accounts for aggregate bytes and requests only
when that budget applies. The bounded path checks for remaining IDs when
the allowance runs out.

Using a maximal synthetic turn for the complete drain would impose a new
aggregate cap and would require tracking metrics that its callers cannot
observe. A separate loop would retain duplicate fetch and commit policy.
The shared state machine keeps the public and session adapters intact.
