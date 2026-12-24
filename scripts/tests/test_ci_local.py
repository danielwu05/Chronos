"""Tests for scripts/ci_local.py (runs release.yml locally). Run: python3 -m unittest scripts/tests/test_ci_local.py"""
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import ci_local as ci  # noqa: E402

CTX = {
    "github.event_name": "push",
    "github.ref": "refs/tags/v1.3.1-rc.1",
    "github.ref_name": "v1.3.1-rc.1",
    "steps.ver.outputs.version": "1.3.1-rc.1",
    "steps.sign_fx.outputs.has_signed_xpi": "false",
    "secrets.SIGNING": "it's a $secret",
}


class Expressions(unittest.TestCase):
    def test_lookup_and_missing_is_empty(self):
        self.assertEqual(ci.render("v=${{ steps.ver.outputs.version }}|${{ secrets.NOPE }}|", CTX), "v=1.3.1-rc.1||")

    def test_value_is_not_reinterpreted(self):
        self.assertEqual(ci.render("${{ secrets.SIGNING }}", CTX), "it's a $secret")

    def test_ternary_idiom(self):
        e = "${{ (github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')) && 'true' || 'false' }}"
        self.assertEqual(ci.render(e, CTX), "true")
        self.assertEqual(ci.render(e, {**CTX, "github.event_name": "workflow_dispatch"}), "false")

    def test_if_without_braces(self):
        self.assertTrue(ci.condition("github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')", CTX))
        self.assertFalse(ci.condition("steps.sign_fx.outputs.has_signed_xpi == 'true'", CTX))
        self.assertTrue(ci.condition("always()", CTX))
        self.assertTrue(ci.condition(None, CTX))
        self.assertTrue(ci.condition("github.event_name != 'workflow_dispatch'", CTX))

    def test_unknown_function_is_an_error(self):
        with self.assertRaises(ci.CiError):
            ci.condition("hashFiles('x') == ''", CTX)


class Outputs(unittest.TestCase):
    def test_parse_plain_crlf_and_heredoc(self):
        self.assertEqual(
            ci.parse_outputs("version=1.0\r\nurl=a=b\nnotes<<EOF\nl1\nl2\nEOF\n"),
            {"version": "1.0", "url": "a=b", "notes": "l1\nl2"},
        )


class Plan(unittest.TestCase):
    """The plan is read from the real release.yml, so a renamed or new step shows up here."""

    def setUp(self):
        self.wf = ci.load_workflow(ROOT / ".github/workflows/release.yml")

    def plan(self, job):
        return {s["name"]: s for s in ci.plan_job(self.wf, job)}

    def test_amo_is_skipped_with_output_false(self):
        s = self.plan("linux-x64")["Sign Firefox extension (AMO, unlisted)"]
        self.assertEqual(s["action"], "skip")
        self.assertEqual(s["outputs"], {"has_signed_xpi": "false"})

    def test_nothing_that_runs_can_publish_or_sign_at_amo(self):
        for job in ci.JOBS:
            for s in ci.plan_job(self.wf, job):
                if s["action"] == "run":
                    self.assertNotIn("gh release", s["run"], s["name"])
                    self.assertNotIn("sign-firefox.sh", s["run"], s["name"])

    def test_tests_builds_and_tag_only_steps_run(self):
        want = {
            "linux-x64": ["Rust tests", "Flutter tests", "Build Linux bundle", "Build signed Chrome extension CRX",
                          "Package Linux bundle"],
            "windows-x64": ["Rust tests", "Build Windows bundle", "Build chronos_guard_win.exe",
                            "Stage guard binary and build Inno Setup installer", "Package zip artifact"],
            "android": ["Require Android signing secrets on release tag", "Prepare Android keystore",
                        "Build and verify Android APK"],
            "publish": ["Release notes", "Manifest and signature"],
        }
        for job, names in want.items():
            plan = self.plan(job)
            for n in names:
                self.assertEqual(plan[n]["action"], "run", f"{job}: {n}")

    def test_jobs_match_and_publish_is_last(self):
        self.assertEqual(set(self.wf["jobs"]), set(ci.JOBS))
        self.assertEqual(ci.JOBS[-1], "publish")
        self.assertEqual(self.plan("publish")["Publish GitHub release"]["action"], "skip")

    def test_needs_results_feed_the_conditions(self):
        results = {"linux-x64": [("ok", "a", 0)], "windows-x64": [("ok", "a", 0), ("FALHA", "b", 0)]}
        self.assertEqual(ci.job_results(results), {
            "needs.linux-x64.result": "success", "needs.windows-x64.result": "failure", "needs.android.result": "skipped"})

    def test_artifacts_go_from_one_job_to_the_other(self):
        with tempfile.TemporaryDirectory() as t:
            t = pathlib.Path(t)
            box = ci.Host.__new__(ci.Host)
            box.ws = t / "a"
            (box.ws / "dist").mkdir(parents=True)
            (box.ws / "dist/x-1.tar.gz").write_text("pkg")
            self.assertTrue(box.collect("dist/y-*", t / "art/y"))
            self.assertFalse(box.collect("dist/x-*.tar.gz", t / "art/x"))
            box.ws = t / "b"
            box.provide(t / "art/x", "dist")
            self.assertEqual((t / "b/dist/x-1.tar.gz").read_text(), "pkg")
            with self.assertRaises(ci.CiError):
                box.provide(t / "art/y", "dist")

    def test_unknown_action_is_an_error(self):
        wf = {"jobs": {"linux-x64": {"runs-on": "x", "steps": [{"uses": "foo/bar@v1"}]}}}
        with self.assertRaises(ci.CiError):
            ci.plan_job(wf, "linux-x64")

    def test_missing_amo_step_is_an_error(self):
        wf = {"jobs": {"linux-x64": {"runs-on": "x", "steps": [{"name": "a", "run": "true"}]}}}
        with self.assertRaises(ci.CiError):
            ci.plan_job(wf, "linux-x64")

    def test_default_shell_follows_runner(self):
        self.assertEqual(self.plan("linux-x64")["Rust tests"]["shell"], "bash")
        self.assertEqual(self.plan("windows-x64")["Rust tests"]["shell"], "pwsh")
        self.assertEqual(self.plan("windows-x64")["Resolve version from tag"]["shell"], "bash")


class Safety(unittest.TestCase):
    def test_disk_check(self):
        ci.require_space("x", free_gb=20, need_gb=12)
        with self.assertRaises(ci.CiError):
            ci.require_space("x", free_gb=6, need_gb=12)

    def test_powershell_quoting(self):
        self.assertEqual(ci.ps_quote("it's $x"), "'it''s $x'")


if __name__ == "__main__":
    unittest.main()
