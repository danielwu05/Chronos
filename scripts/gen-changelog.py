#!/usr/bin/env python3
"""CHANGELOG-TAB: gera assets/changelog.json a partir do git (commits entre tags vX.Y.Z).

Uso: gen-changelog.py [--repo .] [--out assets/changelog.json] [--current X.Y.Z]
- Sem --current (ou com versão -dev): os commits depois da última tag entram como "0.0.0-dev".
- Esconde commits "Release vX.Y.Z" e linhas "Co-Authored-By:". Nunca falha: sem git/sem commits → {"versions": []}.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

SEMVER_TAG = re.compile(r"^v(\d+)\.(\d+)\.(\d+)(?:-rc\.\d+)?$")
RELEASE_SUBJECT = re.compile(r"^Release v\d+\.\d+\.\d+(?:-rc\.\d+)?\s*$")
COAUTHOR = re.compile(r"^\s*co-authored-by:", re.IGNORECASE)
SEP_REC, SEP_FLD = "\x1e", "\x1f"


def git(repo, *args):
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, encoding="utf-8", errors="replace")
    return r.stdout if r.returncode == 0 else None


def clean_body(body):
    lines = [ln.rstrip() for ln in body.splitlines() if not COAUTHOR.match(ln)]
    return "\n".join(lines).strip()


def commits_in(repo, rev_range):
    out = git(repo, "log", f"--format=%s{SEP_FLD}%b{SEP_REC}", rev_range)
    if not out:
        return []
    result = []
    for rec in out.split(SEP_REC):
        rec = rec.strip("\n")
        if not rec.strip():
            continue
        subject, _, body = rec.partition(SEP_FLD)
        subject = subject.strip()
        if not subject or RELEASE_SUBJECT.match(subject):
            continue
        result.append({"subject": subject, "body": clean_body(body)})
    return result


def tag_date(repo, ref):
    out = git(repo, "log", "-1", "--format=%cI", ref)
    return out.strip()[:10] if out else ""


def build(repo, current):
    if git(repo, "rev-parse", "HEAD") is None:
        return {"versions": []}
    # tags semver alcançáveis de HEAD, da mais nova para a mais antiga (ordem da história)
    tags_out = git(repo, "tag", "--merged", "HEAD", "--sort=-creatordate") or ""
    tags = [t for t in tags_out.split() if SEMVER_TAG.match(t)]
    versions = []
    is_dev = not current or current.endswith("-dev")
    if is_dev:
        rng = f"{tags[0]}..HEAD" if tags else "HEAD"
        dev_commits = commits_in(repo, rng)
        if dev_commits:
            versions.append({"version": "0.0.0-dev", "date": tag_date(repo, "HEAD"), "commits": dev_commits})
    for i, tag in enumerate(tags):
        rng = f"{tags[i + 1]}..{tag}" if i + 1 < len(tags) else tag
        commits = commits_in(repo, rng)
        if commits:
            versions.append({"version": tag[1:], "date": tag_date(repo, tag), "commits": commits})
    return {"versions": versions}


def main():
    # Windows pipes default to cp1252, which cannot encode the arrow printed below.
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", default=".")
    ap.add_argument("--out", default="assets/changelog.json")
    ap.add_argument("--current", default="")
    a = ap.parse_args()
    data = build(Path(a.repo), a.current.strip())
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"changelog: {len(data['versions'])} versões → {out}")


if __name__ == "__main__":
    main()
