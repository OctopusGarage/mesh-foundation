#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
python=${PYTHON:-python3}

case "${1:-quick}" in
  quick)
    "$python" -m unittest discover -s scripts -p 'test_*.py'
    "$python" scripts/sdk.py check
    cargo fmt --all --check
    ;;
  tooling)
    actionlint
    shellcheck --severity=warning scripts/verify.sh scripts/network-regression.sh
    cargo machete
    typos
    ;;
  coverage)
    shift
    report=target/coverage/rust/lcov.info
    mkdir -p "$(dirname "$report")"
    # A failed run must not leave an older report available for this check.
    rm -f "$report"
    if [[ -z ${CARGO_LLVM_COV_TARGET_DIR:-} ]]; then
      coverage_build="$(mktemp -d "$(pwd)/target/coverage/rust/build.XXXXXX")"
      trap 'rm -rf -- "$coverage_build"' EXIT
      export CARGO_LLVM_COV_TARGET_DIR="$coverage_build/target"
    fi
    if [[ -z ${LLVM_COV:-} || -z ${LLVM_PROFDATA:-} ]]; then
      host="$(rustc -vV | awk '/^host:/ {print $2}')"
      llvm_tools="$(rustc --print sysroot)/lib/rustlib/$host/bin"
      export LLVM_COV="${LLVM_COV:-$llvm_tools/llvm-cov}"
      export LLVM_PROFDATA="${LLVM_PROFDATA:-$llvm_tools/llvm-profdata}"
    fi
    if ! command -v "$LLVM_COV" >/dev/null || ! command -v "$LLVM_PROFDATA" >/dev/null; then
      printf '%s\n' 'Coverage requires llvm-tools-preview for the active rustc. Check that cargo and rustc use the repository toolchain.' >&2
      exit 1
    fi
    cargo llvm-cov --locked --workspace --all-features --all-targets \
      --lcov --output-path "$report"
    "$python" scripts/coverage.py "$report" --min-line 95 "$@"
    ;;
  *)
    printf 'Usage: bash scripts/verify.sh {quick|tooling|coverage [coverage arguments]}\n' >&2
    exit 2
    ;;
esac
