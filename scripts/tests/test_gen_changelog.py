"""CHANGELOG-TAB: testes do gerador scripts/gen-changelog.py (repositório git temporário)."""
import json, os, subprocess, sys, tempfile, unittest
from pathlib import Path

GEN = Path(__file__).resolve().parents[1] / "gen-changelog.py"

def git(repo, *a, env=None):
    e = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
    if env: e.update(env)
    return subprocess.run(["git", *a], cwd=repo, check=True, capture_output=True, text=True, env=e).stdout

def commit(repo, msg, date):
    Path(repo, "f").write_text(msg + date)
    git(repo, "add", "f")
    git(repo, "commit", "-q", "-m", msg, env={"GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date})

def run(repo, *extra, env=None):
    out = Path(repo, "out.json")
    r = subprocess.run([sys.executable, str(GEN), "--repo", repo, "--out", str(out), *extra], capture_output=True, text=True, errors="replace",
                       env={**os.environ, **(env or {})})
    return r, (json.loads(out.read_text(encoding="utf-8")) if out.exists() else None)

class GenChangelog(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(); self.repo = self.tmp.name
        git(self.repo, "init", "-q", "-b", "main")
    def tearDown(self): self.tmp.cleanup()

    def test_sem_tags_gera_dev_sem_erro(self):
        commit(self.repo, "feat: primeiro", "2026-12-01T10:00:00+00:00")
        r, data = run(self.repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(data["versions"][0]["version"], "0.0.0-dev")
        self.assertEqual([c["subject"] for c in data["versions"][0]["commits"]], ["feat: primeiro"])

    def test_repo_sem_commits_gera_lista_vazia(self):
        r, data = run(self.repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(data, {"versions": []})

    def test_versoes_por_tag_filtra_release_e_coautor(self):
        commit(self.repo, "feat: a", "2026-11-01T10:00:00+00:00")
        commit(self.repo, "Release v1.0.0", "2026-11-02T10:00:00+00:00"); git(self.repo, "tag", "v1.0.0")
        commit(self.repo, "fix: b\n\ncorpo\nsegunda linha\n\nCo-Authored-By: X <x@y>", "2026-11-10T10:00:00+00:00")
        commit(self.repo, "Release v1.10.0", "2026-11-11T10:00:00+00:00"); git(self.repo, "tag", "v1.10.0")
        commit(self.repo, "feat: c", "2026-12-01T10:00:00+00:00")
        commit(self.repo, "Release v1.2.0", "2026-12-02T10:00:00+00:00"); git(self.repo, "tag", "v1.2.0")
        r, data = run(self.repo, "--current", "1.2.0")
        self.assertEqual(r.returncode, 0, r.stderr)
        vs = data["versions"]
        # ordem pela história (tag mais nova primeiro), não pela ordem de texto: v1.2.0 foi a última tag criada
        self.assertEqual([v["version"] for v in vs], ["1.2.0", "1.10.0", "1.0.0"])
        self.assertEqual(vs[1]["commits"], [{"subject": "fix: b", "body": "corpo\nsegunda linha"}])
        self.assertEqual(vs[1]["date"], "2026-11-11")
        allsub = [c["subject"] for v in vs for c in v["commits"]]
        self.assertNotIn("Release v1.0.0", allsub)

    def test_commits_depois_da_ultima_tag_viram_dev_so_em_build_dev(self):
        commit(self.repo, "feat: a", "2026-11-01T10:00:00+00:00"); git(self.repo, "tag", "v1.0.0")
        commit(self.repo, "feat: novo", "2026-12-01T10:00:00+00:00")
        _, dev = run(self.repo)
        self.assertEqual(dev["versions"][0]["version"], "0.0.0-dev")
        _, rel = run(self.repo, "--current", "1.0.0")
        self.assertEqual([v["version"] for v in rel["versions"]], ["1.0.0"])

    def test_tag_nao_semver_e_ignorada(self):
        commit(self.repo, "feat: a", "2026-11-01T10:00:00+00:00"); git(self.repo, "tag", "teste")
        commit(self.repo, "feat: b", "2026-11-02T10:00:00+00:00"); git(self.repo, "tag", "v1.0.0")
        _, data = run(self.repo, "--current", "1.0.0")
        self.assertEqual([c["subject"] for c in data["versions"][0]["commits"]], ["feat: b", "feat: a"])

    def test_tag_prerelease_rc_incluida_e_release_rc_ocultado(self):
        commit(self.repo, "feat: a", "2026-12-01T10:00:00+00:00")
        commit(self.repo, "Release v1.3.0", "2026-12-02T10:00:00+00:00"); git(self.repo, "tag", "v1.3.0")
        commit(self.repo, "fix: rc1", "2026-12-19T10:00:00+00:00")
        commit(self.repo, "Release v1.3.1-rc.1", "2026-12-19T11:00:00+00:00"); git(self.repo, "tag", "v1.3.1-rc.1")
        r, data = run(self.repo, "--current", "1.3.1-rc.1")
        self.assertEqual(r.returncode, 0, r.stderr)
        vs = data["versions"]
        self.assertEqual([v["version"] for v in vs], ["1.3.1-rc.1", "1.3.0"])
        self.assertEqual([c["subject"] for c in vs[0]["commits"]], ["fix: rc1"])

    def test_saida_em_codificacao_do_windows_nao_quebra(self):
        commit(self.repo, "feat: a", "2026-12-01T10:00:00+00:00")
        r, data = run(self.repo, env={"PYTHONIOENCODING": "cp1252"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(data["versions"]), 1)

    def test_acentos_dos_commits_nao_dependem_do_locale(self):
        commit(self.repo, "feat: ação → “ok”", "2026-12-01T10:00:00+00:00")
        r, data = run(self.repo, env={"LC_ALL": "C", "PYTHONUTF8": "0", "PYTHONCOERCECLOCALE": "0"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(data["versions"][0]["commits"][0]["subject"], "feat: ação → “ok”")

    def test_fora_de_um_repositorio_git_gera_lista_vazia(self):
        with tempfile.TemporaryDirectory() as d:
            r, data = run(d)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(data, {"versions": []})

if __name__ == "__main__":
    unittest.main()
