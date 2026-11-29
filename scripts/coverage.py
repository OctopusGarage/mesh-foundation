#!/usr/bin/env python3
"""Enforce workspace and optional committed-patch Rust line coverage from LCOV."""

import argparse
import json
import re
import subprocess
import sys
from decimal import Decimal, InvalidOperation
from pathlib import Path, PurePosixPath, PureWindowsPath


SOURCE = re.compile(r"crates/[^/]+/src/.+\.rs\Z")
HUNK = re.compile(rb"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(?: .*)?")
LINE = re.compile(r"([1-9][0-9]*),([0-9]+)(?:,[^,\s]+)?")
SUMMARY = re.compile(r"[0-9]+")
DECLARATION = re.compile(
    rb"(?:pub(?:\([A-Za-z_0-9 :]+\))? +)?(?:mod [A-Za-z_][A-Za-z_0-9]*|use [A-Za-z_0-9 :{},*]+);"
)
OTHER_FIELDS = {"FN", "FNDA", "FNF", "FNH", "BRDA", "BRF", "BRH", "VER", "FNL", "FNA"}


def run(root, *args):
    result = subprocess.run(args, cwd=root, capture_output=True, check=False)
    if result.returncode:
        raise ValueError(result.stderr.decode(errors="replace").strip() or f"{args[0]} failed")
    return result.stdout


def workspace_crates(root):
    data = json.loads(run(root, "cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"))
    members = set(data["workspace_members"])
    crates = {
        Path(package["manifest_path"]).parent.resolve().relative_to(root).as_posix()
        for package in data["packages"]
        if package["id"] in members
    }
    if not crates or any(not re.fullmatch(r"crates/[^/]+", crate) for crate in crates):
        raise ValueError("expected workspace crates directly under crates/")
    return crates


def source_crate(path):
    return "/".join(path.split("/")[:2])


def tracked_sources(root, crates):
    return {
        path
        for path in run(root, "git", "ls-files", "-z", "--", "crates/").decode().split("\0")
        if SOURCE.fullmatch(path) and source_crate(path) in crates
    }


def source_path(name, root, crates):
    normalized = name.replace("\\", "/")
    candidate = Path(normalized)
    if candidate.is_absolute() or PureWindowsPath(normalized).is_absolute():
        try:
            normalized = candidate.relative_to(root).as_posix()
        except ValueError:
            for crate in crates:
                if re.search(rf"(?:^|/){re.escape(crate)}/src/.+\.rs\Z", normalized):
                    raise ValueError(f"coverage source is outside this checkout: {name}") from None
            return None
    path = PurePosixPath(normalized)
    if ".." in path.parts:
        raise ValueError(f"coverage source contains a parent component: {name}")
    return path.as_posix()


def source_bytes(root, path):
    source = root / path
    if source.resolve() != source or not source.is_file():
        raise ValueError(f"invalid production source file: {path}")
    return source.read_bytes()


def line_count(content):
    return content.count(b"\n") + bool(content and not content.endswith(b"\n"))


def parse_report(report, root, crates, sources):
    files = {}
    name = None
    for row_number, row in enumerate(report.splitlines(), 1):
        if not row:
            continue
        if row.startswith("TN:") and name is None:
            continue
        if row.startswith("SF:") and name is None:
            name = row[3:]
            if not name:
                raise ValueError(f"empty coverage source at report line {row_number}")
            lines = {}
            summaries = {}
            continue
        if name is None:
            raise ValueError(f"expected coverage source at report line {row_number}")
        if row == "end_of_record":
            # LLVM's summary and per-line exporter count lines differently, especially
            # around generic instantiations. Use DA for both gates and check summary bounds.
            found, hit = summaries.get("LF", -1), summaries.get("LH", -1)
            if found < len(lines) or not 0 <= hit <= found:
                raise ValueError(f"inconsistent LCOV line totals for {name}")
            path = source_path(name, root, crates)
            if path and SOURCE.fullmatch(path) and source_crate(path) in crates:
                if path not in sources or path in files:
                    raise ValueError(f"unknown or duplicate production coverage source: {name}")
                if max(lines, default=0) > line_count(source_bytes(root, path)):
                    raise ValueError(f"coverage line outside production source: {name}")
                files[path] = lines
            name = None
            continue
        field, separator, value = row.partition(":")
        if separator and field in OTHER_FIELDS:
            continue
        if field == "DA" and (match := LINE.fullmatch(value)):
            line, hits = map(int, match.groups())
            if line in lines:
                raise ValueError(f"duplicate LCOV line {line} for {name}")
            lines[line] = hits
            continue
        if field in {"LF", "LH"} and field not in summaries and SUMMARY.fullmatch(value):
            summaries[field] = int(value)
            continue
        raise ValueError(f"invalid LCOV at report line {row_number}: {row}")
    if name is not None:
        raise ValueError(f"unterminated coverage record for {name}")
    represented = {source_crate(path) for path, lines in files.items() if lines}
    if missing := crates - represented:
        raise ValueError("no instrumented production source lines for " + ", ".join(sorted(missing)))
    return files


def added_lines(diff, source, path):
    additions = set()
    source_lines = source.split(b"\n")
    last_line = line_count(source)
    old_remaining = new_remaining = new_line = 0
    for row in diff.split(b"\n"):
        if row == b"\\ No newline at end of file":
            continue
        if old_remaining or new_remaining:
            if row.startswith(b"-") and old_remaining:
                old_remaining -= 1
            elif row.startswith(b"+") and new_remaining:
                if not 1 <= new_line <= last_line or new_line in additions:
                    raise ValueError(f"invalid added line in Git diff for {path}: {new_line}")
                if row[1:] != source_lines[new_line - 1]:
                    raise ValueError(f"Git diff does not match production source: {path}:{new_line}")
                additions.add(new_line)
                new_line += 1
                new_remaining -= 1
            else:
                raise ValueError(f"inconsistent Git diff hunk for {path}")
        elif row.startswith(b"@@"):
            match = HUNK.fullmatch(row)
            if not match:
                raise ValueError(f"invalid Git diff hunk for {path}")
            _, old_count, start, new_count = match.groups()
            old_remaining = int(old_count or 1)
            new_remaining = int(new_count or 1)
            new_line = int(start)
    if old_remaining or new_remaining:
        raise ValueError(f"incomplete Git diff hunk for {path}")
    return additions


def patch_lines(root, base, sources):
    changed = run(root, "git", "diff", "--name-only", "-z", "HEAD", "--", "crates/").decode()
    untracked = run(
        root, "git", "ls-files", "--others", "--exclude-standard", "-z", "--", "crates/",
    ).decode()
    if any(SOURCE.fullmatch(path) for path in (changed + untracked).split("\0")):
        raise ValueError("patch coverage requires committed production sources")
    base_commit = run(
        root, "git", "rev-parse", "--verify", "--end-of-options", f"{base}^{{commit}}",
    ).decode().strip()
    merge_base = run(root, "git", "merge-base", base_commit, "HEAD").decode().strip()
    diff = (
        "git", "--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv",
        "--no-renames", "--no-relative",
    )
    changed = run(root, *diff, "--name-only", "-z", merge_base, "HEAD", "--", "crates/").decode()
    for path in sorted(sources.intersection(changed.split("\0"))):
        patch = run(
            root, *diff, "--text", "--unified=0", "--inter-hunk-context=0",
            "--no-color", "--no-indent-heuristic", "--output-indicator-new=+", "--output-indicator-old=-",
            merge_base, "HEAD", "--", path,
        )
        source = run(root, "git", "cat-file", "blob", f"HEAD:{path}")
        yield path, added_lines(patch, source, path)


def percentage(value):
    try:
        number = Decimal(value)
        if number.is_finite() and 0 <= number <= 100:
            return number
    except InvalidOperation:
        pass
    raise argparse.ArgumentTypeError("expected a percentage from 0 to 100")


def check(label, covered, total, minimum, detail=""):
    if not total:
        print(f"{label}: no instrumented added lines{detail}")
        return True
    rate = Decimal(covered * 100) / total
    print(f"{label}: {covered}/{total} covered ({rate:.2f}%, minimum {minimum:g}%){detail}")
    return covered * 100 >= minimum * total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--min-line", required=True, type=percentage, help="workspace line coverage percentage")
    parser.add_argument("--base", help="compare committed HEAD against its merge base with this ref")
    parser.add_argument("--min-patch", type=percentage, help="coverage percentage for instrumented added lines")
    args = parser.parse_args()
    if (args.base is None) != (args.min_patch is None):
        parser.error("--base and --min-patch must be supplied together")
    try:
        root = Path(run(Path.cwd(), "git", "rev-parse", "--show-toplevel").decode().rstrip("\n")).resolve()
        crates = workspace_crates(root)
        sources = tracked_sources(root, crates)
        files = parse_report(args.report.read_text(encoding="utf-8"), root, crates, sources)
        hits = [hits for lines in files.values() for hits in lines.values()]
        project_passed = check(
            "Workspace line coverage", sum(bool(count) for count in hits), len(hits), args.min_line,
        )
        for crate in sorted(crates):
            counts = [
                count for path, lines in files.items() if source_crate(path) == crate
                for count in lines.values()
            ]
            covered = sum(bool(count) for count in counts)
            print(f"{crate}: {covered}/{len(counts)} covered ({covered / len(counts):.2%})")
        for path in sorted(sources - files.keys()):
            print(f"No LCOV source record: {path}")
        if args.base is None:
            return 0 if project_passed else 1

        covered = total = uninstrumented = 0
        for path, added in patch_lines(root, args.base, sources):
            if not added:
                continue
            lines = files.get(path)
            if not lines:
                source = source_bytes(root, path)
                if not all(
                    not line or line.startswith(b"//") or DECLARATION.fullmatch(line)
                    for line in map(bytes.strip, source.splitlines())
                ):
                    raise ValueError(f"changed production source has no instrumented coverage record: {path}")
                uninstrumented += len(added)
                continue
            measured = added.intersection(lines)
            covered += sum(bool(lines[line]) for line in measured)
            total += len(measured)
            uninstrumented += len(added) - len(measured)
        patch_passed = check(
            "Patch line coverage", covered, total, args.min_patch,
            f" ({uninstrumented} uninstrumented added lines excluded)",
        )
        return 0 if project_passed and patch_passed else 1
    except (OSError, ValueError) as error:
        print(f"coverage error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
