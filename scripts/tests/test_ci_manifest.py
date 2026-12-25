"""Tests for scripts/ci-manifest.sh and the publish job. Run: python3 -m unittest scripts/tests/test_ci_manifest.py

Everything is signed with a throwaway key; the compatibility tests run the readers shipped in v1.3.1-rc.1.
"""
import base64
import hashlib
import json
import os
import pathlib
import subprocess
import tarfile
import tempfile
import unittest

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/ci-manifest.sh"
RC1 = "v1.3.1-rc.1"
PUBKEY = "eOeAJxxLfHQ2RSTUzC+hxwzJVXJAkIc+bsnHbSu6P4g="
VERSION = "1.3.1"
LINUX = f"chronos-linux-x64-{VERSION}.tar.gz"
SETUP = f"Chronos-Setup-{VERSION}.exe"
APK = f"chronos-android-{VERSION}.apk"


class Base(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="chronos-manifest-")
        self.addCleanup(t.cleanup)
        self.tmp = pathlib.Path(t.name)
        self.dist = self.tmp / "dist"
        self.dist.mkdir()
        (self.tmp / "runner").mkdir()
        bundle = self.tmp / "bundle"
        for f in ("chronos_app", "chronos_proxy", "lib/x.so", "data/x"):
            (bundle / f).parent.mkdir(parents=True, exist_ok=True)
            (bundle / f).write_text("#!/bin/sh\n")
            (bundle / f).chmod(0o755)
        with tarfile.open(self.dist / LINUX, "w:gz") as tar:
            tar.add(bundle, ".")
        # Quotes, accents and fake fields must not confuse any reader.
        (self.dist / "notes.md").write_text('- correção "version": "9.9.9" e "linux-x64" $HOME\n')
        self.key = subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519"], capture_output=True, text=True,
                                  check=True).stdout
        der = subprocess.run(["openssl", "pkey", "-pubout", "-outform", "DER"], input=self.key.encode(),
                             capture_output=True, check=True).stdout
        self.pub = base64.b64encode(der[-32:]).decode()

    def build(self, windows="success", key=None, setup=True, android="success", apk=True):
        if setup:
            (self.dist / SETUP).write_bytes(b"MZ" + os.urandom(5000))
        if apk:
            (self.dist / APK).write_bytes(b"PK" + os.urandom(5000))
        env = {**os.environ, "SIGNING_KEY": self.key if key is None else key, "RUNNER_TEMP": str(self.tmp / "runner")}
        return subprocess.run(["bash", str(SCRIPT), VERSION, str(self.dist), windows, android], cwd=ROOT, env=env,
                              capture_output=True, text=True)

    def manifest(self):
        return json.loads((self.dist / "latest.json").read_text())

    def rc1(self, path):
        r = subprocess.run(["git", "-C", str(ROOT), "show", f"{RC1}:{path}"], capture_output=True, text=True)
        if r.returncode:
            self.skipTest(f"tag {RC1} ausente neste clone")
        out = self.tmp / pathlib.Path(path).name
        out.write_text(r.stdout)
        return out


class Manifest(Base):
    def assert_asset(self, platform, name):
        data = (self.dist / name).read_bytes()
        self.assertEqual(self.manifest()["assets"][platform],
                         {"name": name, "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)})

    def test_every_platform_with_real_hash_and_size(self):
        r = self.build()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assert_asset("linux-x64", LINUX)
        self.assert_asset("windows-x64", SETUP)
        self.assert_asset("android-apk", APK)
        m = self.manifest()
        self.assertEqual(list(m), ["version", "published_at", "notes", "assets", "guard_sha256"])
        self.assertEqual(m["version"], VERSION)
        self.assertEqual(m["guard_sha256"], hashlib.sha256((ROOT / "system/guard/chronos-guard").read_bytes()).hexdigest())

    def test_failed_windows_job_still_gives_a_valid_linux_manifest(self):
        for result in ("failure", "cancelled", "skipped"):
            # Even when a half-made Setup is lying around.
            r = self.build(windows=result)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("::warning::", r.stdout)
            self.assertEqual(list(self.manifest()["assets"]), ["linux-x64", "android-apk"])
            self.assert_asset("linux-x64", LINUX)

    def test_failed_android_job_leaves_the_apk_out(self):
        for result in ("failure", "cancelled", "skipped", ""):
            r = self.build(android=result)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("::warning::", r.stdout)
            self.assertEqual(list(self.manifest()["assets"]), ["linux-x64", "windows-x64"])

    def test_missing_file_is_an_error_and_leaves_no_manifest(self):
        self.assertNotEqual(self.build(setup=False).returncode, 0)
        self.assertFalse((self.dist / "latest.json").exists())
        self.assertEqual(self.build().returncode, 0)
        for f in ("latest.json", "latest.json.sig", APK):
            (self.dist / f).unlink()
        self.assertNotEqual(self.build(apk=False).returncode, 0)
        self.assertFalse((self.dist / "latest.json").exists())
        (self.dist / LINUX).unlink()
        self.assertNotEqual(self.build().returncode, 0)
        self.assertFalse((self.dist / "latest.json").exists())

    def test_key_problems_fail_without_leaking_or_leaving_the_key(self):
        for key in ("", "not a key"):
            r = self.build(key=key)
            self.assertNotEqual(r.returncode, 0)
            self.assertFalse((self.dist / "latest.json.sig").exists())
            self.assertEqual(list((self.tmp / "runner").iterdir()), [])
        r = self.build()
        body = self.key.splitlines()[1]
        self.assertNotIn(body, r.stdout + r.stderr)
        self.assertEqual(list((self.tmp / "runner").iterdir()), [])


class Rc1Compatibility(Base):
    """An installed v1.3.1-rc.1 (Linux) must keep reading the two-platform manifest."""

    def test_rc1_guard_update_app(self):
        guard = self.rc1("system/guard/chronos-guard")
        self.assertEqual(self.build().returncode, 0)
        root = self.tmp / "root"
        root.mkdir()
        env = {**os.environ, "CHRONOS_GUARD_ROOT": str(root), "CHRONOS_TEST_UPDATE_PUBKEY_B64": self.pub}
        cmd = ["bash", str(guard), "update-app", str(self.dist / LINUX)]
        r = subprocess.run(cmd, env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((root / "usr/local/lib/chronos/bundle/.version").read_text().strip(), VERSION)
        # The signature covers the exact bytes: one more space is refused.
        with open(self.dist / "latest.json", "a") as f:
            f.write(" ")
        r = subprocess.run(cmd, env=env, capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("assinatura", r.stderr)

    def test_rc1_install_sh(self):
        installer = self.rc1("scripts/install.sh")
        text = installer.read_text()
        self.assertIn(PUBKEY, text)
        installer.write_text(text.replace(PUBKEY, self.pub))
        self.assertEqual(self.build().returncode, 0)
        env = {**os.environ, "HOME": str(self.tmp / "home"), "XDG_DATA_HOME": str(self.tmp / "home/share"),
               "CHRONOS_RELEASE_BASE": self.dist.as_uri()}
        r = subprocess.run(["bash", str(installer)], env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((self.tmp / f"home/share/chronos/app/versions/{VERSION}/chronos_app").exists())


class Workflow(unittest.TestCase):
    def setUp(self):
        self.jobs = yaml.safe_load((ROOT / ".github/workflows/release.yml").read_text())["jobs"]

    def runs(self, job):
        return "\n".join(s.get("run", "") for s in self.jobs[job]["steps"])

    def test_only_the_publish_job_publishes_and_sees_the_key(self):
        for job, spec in self.jobs.items():
            has_key = "CHRONOS_UPDATE_SIGNING_KEY" in yaml.dump(spec)
            self.assertEqual("gh release" in self.runs(job), job == "publish", job)
            self.assertEqual(has_key, job == "publish", job)

    def test_publish_waits_for_everyone_and_survives_a_windows_failure(self):
        p = self.jobs["publish"]
        self.assertEqual(p["needs"], ["linux-x64", "windows-x64", "android"])
        self.assertIn("!cancelled()", p["if"])
        self.assertIn("needs.linux-x64.result == 'success'", p["if"])
        self.assertIn("github.event_name == 'push'", p["if"])
        self.assertIn("startsWith(github.ref, 'refs/tags/v')", p["if"])

    def test_the_manifest_gets_the_result_of_each_job(self):
        cmd = next(l for l in self.runs("publish").splitlines() if "ci-manifest.sh" in l)
        self.assertLess(cmd.index("needs.windows-x64.result"), cmd.index("needs.android.result"))

    def test_every_downloaded_artifact_is_uploaded_by_a_job(self):
        def names(kind, jobs):
            return {s["with"]["name"] for j in jobs for s in self.jobs[j]["steps"] if kind in s.get("uses", "")}
        down = names("download-artifact", ["publish"])
        self.assertEqual(down, {"chronos-linux-x64", "chronos-windows-x64-setup", "chronos-windows-x64-zip",
                                "chronos-android-apk"})
        self.assertLessEqual(down, names("upload-artifact", ["linux-x64", "windows-x64", "android"]))


if __name__ == "__main__":
    unittest.main()
