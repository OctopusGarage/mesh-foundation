# ADR 0003 — Centralize sparse chunk integrity

Status: Accepted

Sparse acceptance, staged-data recovery and download source selection compare
plaintext with the authenticated per-index length and digest. Keep those facts
in a private chunk specification. Its check owns the precedence of length and
digest failures. The downloader maps that result to source diagnostics and
continues trying other sources. Sparse acceptance owns presence accounting
and remains the only checked write path.

Passing verified bytes straight to storage would remove a second hash on
successful downloads. That design also needs a way to bind verified bytes to
the destination receiver's manifest. Independent review identified the
cross-manifest risk of an index-only handoff. Keep acceptance as the write
gate. Staged readback still checks every chunk and the assembled file digest.
