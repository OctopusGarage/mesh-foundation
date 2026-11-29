import unittest
from unittest.mock import patch

from release_checks import REQUIRED, api_pages, trusted_run, verify_jobs


REPO = "example/sdk"
SHA = "a" * 40


def run(**overrides):
    return {
        "id": 1,
        "event": "push",
        "head_branch": "main",
        "head_sha": SHA,
        "path": ".github/workflows/sdk.yml@main",
        "head_repository": {"full_name": REPO},
        "status": "completed",
        "conclusion": "success",
    } | overrides


def jobs():
    return [
        {"id": i, "run_id": 1, "head_sha": SHA, "name": name,
         "status": "completed", "conclusion": "success"}
        for i, name in enumerate(sorted(REQUIRED), 1)
    ]


class ReleaseChecksTests(unittest.TestCase):
    def test_admits_only_trusted_main_workflow_for_exact_source(self):
        unrelated = [
            run(id=2, event="pull_request"),
            run(id=3, head_branch="v1.0.0"),
            run(id=4, head_sha="b" * 40),
            run(id=5, path=".github/workflows/other.yml"),
            run(id=6, head_repository={"full_name": "fork/sdk"}),
        ]
        with self.assertRaisesRegex(ValueError, "No SDK main-push"):
            trusted_run(unrelated, REPO, SHA)
        self.assertEqual(trusted_run([run(), *unrelated], REPO, SHA)["id"], 1)

    def test_new_pending_or_failed_run_vetoes_old_success(self):
        for status, conclusion in [("in_progress", None), ("completed", "failure")]:
            with self.subTest(status=status):
                with self.assertRaisesRegex(ValueError, "Latest SDK main-push"):
                    trusted_run([run(), run(id=2, status=status, conclusion=conclusion)], REPO, SHA)

    def test_ignores_jobs_from_other_runs_and_sources(self):
        evidence = jobs()
        verify_jobs(evidence, 1, SHA)
        removed = evidence.pop()
        evidence += [removed | {"run_id": 2}, removed | {"head_sha": "b" * 40}]
        with self.assertRaisesRegex(ValueError, "Missing required SDK job"):
            verify_jobs(evidence, 1, SHA)

    def test_latest_rerun_job_vetoes_old_success(self):
        evidence = jobs()
        evidence.append(evidence[0] | {"id": 100, "conclusion": "failure"})
        with self.assertRaisesRegex(ValueError, "Latest required SDK job"):
            verify_jobs(evidence, 1, SHA)

    def test_requires_a_successful_network_job(self):
        evidence = [job for job in jobs() if job["name"] != "network"]
        with self.assertRaisesRegex(ValueError, "Missing required SDK job: network"):
            verify_jobs(evidence, 1, SHA)
        evidence += [job | {"conclusion": "skipped"} for job in jobs() if job["name"] == "network"]
        with self.assertRaisesRegex(ValueError, "Latest required SDK job did not succeed: network"):
            verify_jobs(evidence, 1, SHA)

    def test_flattens_all_api_pages(self):
        with patch("release_checks.subprocess.check_output", return_value='[{"jobs":[1]},{"jobs":[2]}]') as gh:
            self.assertEqual(api_pages("endpoint", "jobs"), [1, 2])
        gh.assert_called_once_with(["gh", "api", "--paginate", "--slurp", "endpoint"], text=True)
