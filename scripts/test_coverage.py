import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("coverage.py").resolve()


class CoverageTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.report = self.root / "lcov.info"
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/one", "crates/two"]\nresolver = "2"\n')
        for name in ("one", "two"):
            self.write(f"crates/{name}/Cargo.toml", f'[package]\nname = "{name}"\nversion = "0.1.0"\n')
            self.write(f"crates/{name}/src/lib.rs", "pub fn run() {\n    println!(\"base\");\n}\n")
        self.git("init", "-q")
        self.git("config", "user.name", "Coverage Test")
        self.git("config", "user.email", "coverage@example.com")
        self.commit()
        self.base = self.git("rev-parse", "HEAD").strip()

    def write(self, path, content):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(content, encoding="utf-8")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")

    def record(self, path, *lines):
        return (
            f"SF:{path}\n"
            + "".join(f"DA:{line},{hits}\n" for line, hits in lines)
            + f"LF:{len(lines)}\nLH:{sum(hits > 0 for _, hits in lines)}\nend_of_record\n"
        )

    def coverage(self, report, *args):
        self.report.write_text(report, encoding="utf-8")
        return subprocess.run(
            [sys.executable, str(SCRIPT), str(self.report), "--min-line", "80", *args],
            cwd=self.root, capture_output=True, text=True,
        )

    def good_report(self):
        return self.record("crates/one/src/lib.rs", (1, 1), (2, 1)) + self.record(
            self.root / "crates/two/src/lib.rs", (1, 1), (2, 1)
        )

    def assert_failure(self, result, message):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(message, result.stdout + result.stderr)

    def test_counts_only_workspace_production_rust(self):
        result = self.coverage(self.good_report() + self.record("crates/one/tests/api.rs", (1, 0)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("4/4", result.stdout)

    def test_enforces_threshold(self):
        report = self.good_report().replace("DA:2,1", "DA:2,0").replace("LH:2", "LH:1")
        self.assert_failure(self.coverage(report), "50.00%")

    def test_rejects_missing_workspace_member(self):
        report = self.record("crates/one/src/lib.rs", (1, 1))
        self.assert_failure(self.coverage(report), "crates/two")

    def test_rejects_foreign_checkout_and_missing_production_paths(self):
        for path in (
            self.root.parent / "other/crates/two/src/lib.rs",
            "Z:\\other\\crates\\two\\src\\lib.rs",
            "crates/two/src/missing.rs",
        ):
            with self.subTest(path=path):
                self.assert_failure(self.coverage(self.good_report() + self.record(path, (1, 1))), "source")

    def test_rejects_incomplete_and_inconsistent_records(self):
        valid = self.good_report()
        for report in (
            valid.removesuffix("end_of_record\n"),
            valid.replace("DA:2,1", "DA:2,-1"),
            valid.replace("DA:2,1", "DA:1,1"),
            valid.replace("DA:2,1", "DA:5,1"),
            valid.replace("LH:2", "LH:5"),
            valid.replace("LF:2", "LF:1"),
            valid + valid,
        ):
            with self.subTest(report=report):
                self.assert_failure(self.coverage(report), "coverage error")

    def test_uses_da_totals_when_llvm_summary_counts_differ(self):
        report = self.good_report().replace("LF:2\nLH:2", "LF:4\nLH:1")
        result = self.coverage(report)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("4/4", result.stdout)

    def test_patch_uses_merge_base_and_reports_uninstrumented_lines(self):
        self.git("checkout", "-qb", "diverged-base")
        self.write("crates/two/src/lib.rs", "pub fn run() {\n}\n")
        self.commit()
        diverged_base = self.git("rev-parse", "HEAD").strip()
        self.git("checkout", "--detach", "-q", self.base)
        self.write("crates/one/src/lib.rs", 'pub fn run() {\n    // explanation\n    println!("head");\n}\n')
        self.commit()
        report = self.record("crates/one/src/lib.rs", (1, 1), (3, 0)) + self.record(
            "crates/two/src/lib.rs", (1, 1), (2, 1), (3, 1)
        )
        result = self.coverage(report, "--base", diverged_base, "--min-patch", "80")
        self.assert_failure(result, "0/1")
        self.assertIn("1 uninstrumented", result.stdout)

    def test_patch_rejects_unreported_added_file(self):
        self.write("crates/one/src/new module.rs", "pub fn new() {}\n")
        self.commit()
        result = self.coverage(self.good_report(), "--base", self.base, "--min-patch", "80")
        self.assert_failure(result, "new module.rs")

    def test_patch_accepts_uninstrumented_module_declarations_and_reexports(self):
        path = "crates/one/src/adapter/mod.rs"
        self.write(path, "//! Adapter exports.\nmod state;\npub use state::Previous;\n")
        self.commit()
        base = self.git("rev-parse", "HEAD").strip()
        declarations = "//! Adapter exports.\nmod state;\npub use state::{Next, Previous};\n"
        self.write(path, declarations)
        self.commit()
        args = ("--base", base, "--min-patch", "80")
        result = self.coverage(self.good_report(), *args)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("1 uninstrumented", result.stdout)

        self.write(path, declarations + "pub fn executable() { println!(\"hello\"); }\n")
        self.commit()
        self.assert_failure(self.coverage(self.good_report(), *args), path)

    def test_patch_rejects_empty_record_for_changed_source(self):
        self.write("crates/one/src/new.rs", "pub fn new() {}\n")
        self.commit()
        report = self.good_report() + self.record("crates/one/src/new.rs")
        result = self.coverage(report, "--base", self.base, "--min-patch", "80")
        self.assert_failure(result, "new.rs")

    def test_patch_ignores_deleted_sources(self):
        self.write("crates/one/src/old.rs", "pub fn old() {}\n")
        self.commit()
        base = self.git("rev-parse", "HEAD").strip()
        (self.root / "crates/one/src/old.rs").unlink()
        self.commit()
        result = self.coverage(self.good_report(), "--base", base, "--min-patch", "80")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no instrumented added lines", result.stdout)

    def test_patch_accepts_no_production_additions(self):
        result = self.coverage(self.good_report(), "--base", self.base, "--min-patch", "80")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no instrumented added lines", result.stdout)

    def test_patch_rejects_dirty_production_source(self):
        self.write("crates/one/src/lib.rs", "\npub fn run() {}\n")
        result = self.coverage(self.good_report(), "--base", self.base, "--min-patch", "80")
        self.assert_failure(result, "committed production sources")


if __name__ == "__main__":
    unittest.main()
