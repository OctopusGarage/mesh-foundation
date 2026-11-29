"""Verify release evidence from the trusted SDK workflow on the exact main commit."""

import argparse
import json
import re
import subprocess
import sys

WORKFLOW = ".github/workflows/sdk.yml"
REQUIRED = {"network", "quality", *(f"verify ({os}-latest)" for os in ("ubuntu", "macos", "windows"))}


def trusted_run(runs, repo, sha):
    matches = [
        run for run in runs
        if run.get("event") == "push"
        and run.get("head_branch") == "main"
        and run.get("head_sha") == sha
        and run.get("path", "").split("@", 1)[0] == WORKFLOW
        and (run.get("head_repository") or {}).get("full_name") == repo
    ]
    if not matches:
        raise ValueError(f"No SDK main-push workflow run for {sha}")
    newest = max(matches, key=lambda run: run["id"])
    if (newest.get("status"), newest.get("conclusion")) != ("completed", "success"):
        raise ValueError(f"Latest SDK main-push run {newest['id']} did not succeed")
    return newest


def verify_jobs(jobs, run_id, sha):
    for name in sorted(REQUIRED):
        matches = [
            job for job in jobs
            if job.get("run_id") == run_id and job.get("head_sha") == sha
            and job.get("name") == name
        ]
        if not matches:
            raise ValueError(f"Missing required SDK job: {name}")
        newest = max(matches, key=lambda job: job["id"])
        if (newest.get("status"), newest.get("conclusion")) != ("completed", "success"):
            raise ValueError(f"Latest required SDK job did not succeed: {name}")


def api_pages(endpoint, key):
    output = subprocess.check_output(
        ["gh", "api", "--paginate", "--slurp", endpoint], text=True,
    )
    return [item for page in json.loads(output) for item in page[key]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo")
    parser.add_argument("sha")
    args = parser.parse_args()
    if not re.fullmatch(r"[\w.-]+/[\w.-]+", args.repo, re.ASCII) or not re.fullmatch(r"[0-9a-f]{40}", args.sha):
        parser.error("expected OWNER/REPO and a full lowercase commit SHA")
    root = f"repos/{args.repo}/actions"
    runs_endpoint = (
        f"{root}/workflows/sdk.yml/runs?event=push&branch=main"
        f"&head_sha={args.sha}&per_page=100"
    )
    try:
        run = trusted_run(api_pages(runs_endpoint, "workflow_runs"), args.repo, args.sha)
        run_id = run["id"]
        endpoint = f"{root}/runs/{run_id}/jobs?filter=all&per_page=100"
        verify_jobs(api_pages(endpoint, "jobs"), run_id, args.sha)
        latest = trusted_run(api_pages(runs_endpoint, "workflow_runs"), args.repo, args.sha)
        if (latest["id"], latest["run_attempt"]) != (run_id, run["run_attempt"]):
            raise ValueError("SDK run changed during release verification")
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"Release evidence rejected: {error}\n")
    print(f"Verified SDK run {run_id}, attempt {run['run_attempt']}, for {args.sha}")


if __name__ == "__main__":
    main()
