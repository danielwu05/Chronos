"""PRE-RC1-CI: testes do script scripts/ci-version.sh e invariantes do workflow release.yml."""
import subprocess
import tempfile
import unittest
from pathlib import Path
import yaml

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "ci-version.sh"
WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"
PUBSPEC = ROOT / "pubspec.yaml"


def run_ver(tag: str, pubspec_text: str):
    with tempfile.TemporaryDirectory() as d:
        p = Path(d) / "pubspec.yaml"
        p.write_text(pubspec_text, encoding="utf-8")
        r = subprocess.run(
            ["bash", str(SCRIPT), tag, str(p)],
            capture_output=True,
            text=True,
        )
        out = {}
        for line in r.stdout.splitlines():
            if "=" in line:
                k, v = line.split("=", 1)
                out[k.strip()] = v.strip()
        return r, out


class CiVersionTest(unittest.TestCase):
    def test_release_final_bate_com_pubspec(self):
        r, out = run_ver("v1.3.1", "name: chronos_app\nversion: 1.3.1+7\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(out, {"version": "1.3.1", "build_name": "1.3.1", "prerelease": "false"})

    def test_prerelease_rc_bate_com_pubspec_e_marca_prerelease(self):
        r, out = run_ver("v1.3.1-rc.1", "name: chronos_app\nversion: 1.3.1+7\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(out, {"version": "1.3.1-rc.1", "build_name": "1.3.1", "prerelease": "true"})

    def test_prerelease_rc_dois_digitos(self):
        r, out = run_ver("v1.3.1-rc.12", "name: chronos_app\nversion: 1.3.1+7\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(out, {"version": "1.3.1-rc.12", "build_name": "1.3.1", "prerelease": "true"})

    def test_base_diferente_do_pubspec_falha(self):
        r, _ = run_ver("v1.3.2-rc.1", "name: chronos_app\nversion: 1.3.1+7\n")
        self.assertNotEqual(r.returncode, 0)

    def test_sufixo_invalido_falha(self):
        for bad in ["v1.3.1-beta", "v1.3.1-rc", "v1.3.1-rc.a", "1.3.1", "v1.3"]:
            r, _ = run_ver(bad, "name: chronos_app\nversion: 1.3.1+7\n")
            self.assertNotEqual(r.returncode, 0, f"esperava falha para {bad}")

    def test_workflow_dispatch_tag_vazia_usa_pubspec(self):
        r, out = run_ver("", "name: chronos_app\nversion: 1.3.1+7\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(out, {"version": "1.3.1", "build_name": "1.3.1", "prerelease": "false"})

    def test_pubspec_atual_esta_em_1_3_1_mais_7(self):
        txt = PUBSPEC.read_text(encoding="utf-8")
        self.assertRegex(txt, r"(?m)^version:\s*1\.3\.1\+7\s*$")

    def test_workflow_yaml_valido_e_tem_linux_windows_android_prerelease(self):
        data = yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))
        self.assertIn("jobs", data)
        jobs = data["jobs"]
        self.assertIn("linux-x64", jobs)
        self.assertIn("windows-x64", jobs)
        self.assertIn("android", jobs)
        raw = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn("--prerelease", raw)
        self.assertIn("CHRONOS_ANDROID_KEYSTORE_B64", raw)
        self.assertIn("gh release upload", raw)


if __name__ == "__main__":
    unittest.main()
