"""Run the three alpha.4 consumer evals and write a JSONL evidence log."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

FIXTURES = Path(__file__).resolve().parent
REPO = FIXTURES.parents[1]
VERSION = "0.1.0-alpha.4"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
PEER_TEST = "denied_append_preserves_existing_state_and_retry_is_idempotent"
ENV = dict(os.environ)
ENV.pop("MESH_EVAL_BYPASS_DENIAL", None)


def command(project, args, env=ENV):
    return subprocess.run(
        args, cwd=project, env=env, capture_output=True, text=True, timeout=240
    )


def verify_lock(project, expected):
    packages = tomllib.loads((project / "Cargo.lock").read_text())["package"]
    actual = sorted(
        (p["name"].removeprefix("mesh-foundation-"), p["version"], p.get("source"))
        for p in packages if p["name"].startswith("mesh-foundation-")
    )
    required = sorted((name, VERSION, REGISTRY) for name in expected)
    if project.name == "mailbox":
        # Cargo.lock can include optional dependencies for the control run.
        optional_storage = [entry for entry in actual if entry[0] == "storage"]
        if optional_storage not in ([], [("storage", VERSION, REGISTRY)]):
            raise RuntimeError(f"mailbox: unexpected storage lock entry {optional_storage}")
        actual = [entry for entry in actual if entry[0] != "storage"]
    if actual != required:
        raise RuntimeError(f"{project}: expected {required}, resolved {actual}")


def report(log, name, process, passed, control=False, **details):
    row = {
        "case": name, "sdk_version": VERSION, "negative_control": control,
        "exit": process.returncode, "verdict": "pass" if passed else "fail",
        "stdout": process.stdout, "stderr": process.stderr, **details,
    }
    log.write(json.dumps(row) + "\n")
    log.flush()
    expected = passed != control
    print(f"{name}: {row['verdict'].upper()} ({'expected' if expected else 'unexpected'})")
    if not expected:
        print(process.stdout + process.stderr, file=sys.stderr)
    return expected


def score_mailbox(project, log, control):
    flags = ["--features", "mesh-mailbox/default"] if control else []
    metadata = command(project, ["cargo", "metadata", "--locked", "--format-version", "1", *flags])
    if metadata.returncode:
        raise RuntimeError(metadata.stderr)
    nodes = json.loads(metadata.stdout)["resolve"]["nodes"]
    mailbox, = (node for node in nodes if f"#mesh-foundation-mailbox@{VERSION}" in node["id"])
    features = mailbox["features"]
    storage_active = any("#mesh-foundation-storage@" in node["id"] for node in nodes)
    run = command(project, ["cargo", "run", "--locked", *flags])
    transferred = run.returncode == 0 and "Accepted 131072 payload bytes" in run.stdout
    if not transferred or (control and not ({"wire", "spool"}.issubset(features) and storage_active)):
        raise RuntimeError(f"Mailbox control/fixture failed to run as designed: {run.stdout}{run.stderr}")
    return report(log, "mailbox-defaults-control" if control else "mailbox-minimal",
                  run, not features and not storage_active, control,
                  resolved_features=features, storage_active=storage_active)


HISTORY_CASES = {
    "fresh": {"ids": [9, 4, 2], "requests": [10, 9, 5], "exhausted": True},
    "resume": {"ids": [4, 2], "requests": [9, 5], "exhausted": True},
    "stop-on-empty": {"ids": [9, 4, 2], "requests": [10, 9, 5], "exhausted": True},
}

DEPENDENCIES = {
    "history": {"replication"},
    "peer": {"identity", "connect", "replication"},
    "mailbox": {"mailbox", "replication"},
}


def example(crate, source):
    reference = f"v{VERSION}:crates/mesh-{crate}/examples/{source}"
    return subprocess.check_output(["git", "show", reference], cwd=REPO, timeout=30)


def prepare(root):
    for name, packages in DEPENDENCIES.items():
        project = root / name
        (project / "src").mkdir(parents=True)
        (project / "Cargo.toml").write_text((FIXTURES / f"{name}.toml").read_text())
        main = project / "src" / "main.rs"
        if name == "history":
            main.write_bytes((FIXTURES / "history.rs").read_bytes())
        elif name == "peer":
            main.write_bytes(
                example("replication", "persistent_peer.rs")
                + b"\n" + (FIXTURES / "peer-denial.rs").read_bytes()
            )
            support = project / "src" / "support"
            support.mkdir()
            (support / "sqlite_store.rs").write_bytes(example("replication", "support/sqlite_store.rs"))
        else:
            main.write_bytes(example("mailbox", "typed_mailbox.rs"))
        generated = command(project, ["cargo", "generate-lockfile"])
        if generated.returncode:
            raise RuntimeError(generated.stderr)
        verify_lock(project, packages)


def score_history(project, log, mode, expected):
    run = command(project, ["cargo", "run", "--quiet", "--locked", "--", mode])
    control = mode == "stop-on-empty"
    if run.returncode:
        if control:
            raise RuntimeError(f"History negative control did not run: {run.stderr}")
        return report(log, f"history-{mode}", run, False, expected=expected)
    observed = json.loads(run.stdout)
    if control and observed != {"ids": [9], "requests": [10, 9], "exhausted": False}:
        raise RuntimeError(f"History negative control did not stop at the empty page: {observed}")
    return report(log, f"history-{mode}", run, observed == expected, control,
                  expected=expected, observed=observed)


def evaluate(root, log):
    results = [
        score_history(root / "history", log, mode, expected)
        for mode, expected in HISTORY_CASES.items()
    ]
    peer = root / "peer"
    run = command(peer, ["cargo", "test", "--locked"])
    results.append(report(log, "peer-denial-retry-and-example-tests", run,
                          run.returncode == 0 and "5 passed; 0 failed" in run.stdout))
    denied = command(peer, ["cargo", "test", "--locked", PEER_TEST],
                     dict(ENV, MESH_EVAL_BYPASS_DENIAL="1"))
    if denied.returncode != 101 or "denied append must fail" not in denied.stdout:
        raise RuntimeError(f"Peer negative control failed for the wrong reason: {denied.stdout}{denied.stderr}")
    results.append(report(log, "peer-bypassed-denial-control", denied, False, True))
    results.append(score_mailbox(root / "mailbox", log, False))
    results.append(score_mailbox(root / "mailbox", log, True))
    return all(results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, required=True, help="JSONL evidence output")
    args = parser.parse_args()
    ENV.setdefault("CARGO_TARGET_DIR", str(REPO / "target" / "consumer-evals"))
    with tempfile.TemporaryDirectory(prefix="mesh-consumer-evals-") as directory:
        root = Path(directory)
        prepare(root)
        args.results.parent.mkdir(parents=True, exist_ok=True)
        with args.results.open("w", encoding="utf-8") as log:
            return 0 if evaluate(root, log) else 1


if __name__ == "__main__":
    sys.exit(main())
