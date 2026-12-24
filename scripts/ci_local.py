#!/usr/bin/env python3
"""Runs .github/workflows/release.yml on this PC as if the tag had been pushed, before spending a real CI run.

    python3 scripts/ci_local.py                        # all jobs, version of the newest local tag
    python3 scripts/ci_local.py --job windows-x64      # one job
    python3 scripts/ci_local.py --tag v1.3.1-rc.1 --list

The steps are read from release.yml, never copied here, so this cannot drift from the CI. It tests the
COMMITTED code (HEAD). Linux runs in the ubuntu container of pre-tag-check.sh, Windows in the VM
(scripts/vm-windows.env), Android and the final publish job (signed manifest) on the host.

Skipped on purpose: Firefox signing at AMO (each version can be signed only once) and every `gh release`.
Keys are throwaway ones made on the spot; real secrets are never read.
Not reproduced: GitHub's own images (Windows Server, 4 vCPU, no Guard installed), real secrets, AMO.
"""
import argparse
import base64
import glob
import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/release.yml"
CACHE = pathlib.Path(os.environ.get("XDG_CACHE_HOME", pathlib.Path.home() / ".cache")) / "chronos-ci-local"
LOGS = ROOT / "build/ci-local"
ARTIFACTS = CACHE / "artifacts"
JOBS = ("linux-x64", "windows-x64", "android", "publish")
AMO_STEP = "Sign Firefox extension (AMO, unlisted)"
# Provided by the environments themselves (container image, VM, host).
PROVIDED_ACTIONS = ("actions/checkout", "dtolnay/rust-toolchain", "Swatinem/rust-cache", "subosito/flutter-action",
                    "actions/setup-node", "actions/setup-java")
# Rust build caches kept between runs; everything else starts from a clean checkout, like the CI.
KEEP = ("rust/target", "build/rust_lib_chronos_app")
# Rough free space per job in GB: (first run, with the Rust cache already there).
SPACE_GB = {"linux-x64": (8, 4), "android": (10, 4), "windows-x64": (5, 2), "publish": (1, 1)}
STEP_TIMEOUT_S = 45 * 60


class CiError(Exception):
    pass


# ───────────── workflow parsing (pure) ─────────────

_TOKEN = re.compile(r"\s*(?:('(?:[^']|'')*')|(&&|\|\||==|!=|!|\(|\)|,)|([A-Za-z_][\w-]*(?:\.[\w-]+)*))")


def evaluate(expr, ctx):
    """Evaluates the subset of GitHub expressions that release.yml uses; anything else is an error."""
    out, pos, expr = [], 0, expr.strip()
    while pos < len(expr):
        m = _TOKEN.match(expr, pos)
        if not m:
            raise CiError(f"expressão não suportada: {expr!r}")
        text, op, name = m.groups()
        pos = m.end()
        if text is not None:
            out.append(repr(text[1:-1].replace("''", "'")))
        elif op:
            out.append({"&&": " and ", "||": " or ", "!": " not "}.get(op, op))
        elif expr[pos:].lstrip().startswith("("):
            if name not in ("startsWith", "always"):
                raise CiError(f"função não suportada em release.yml: {name}()")
            out.append(name)
        elif name in ("true", "false"):
            out.append(name.capitalize())
        else:
            out.append(repr(ctx.get(name, "")))
    funcs = {"__builtins__": {}, "startsWith": lambda s, p: s.lower().startswith(p.lower()), "always": lambda: True}
    try:
        return eval("".join(out).strip(), funcs)  # noqa: S307 - built only from the tokens above
    except (SyntaxError, TypeError) as e:
        raise CiError(f"expressão inválida: {expr!r}: {e}") from e


def _text(v):
    return str(v).lower() if isinstance(v, bool) else str(v)


def render(value, ctx):
    return re.sub(r"\$\{\{(.*?)\}\}", lambda m: _text(evaluate(m[1], ctx)), str(value), flags=re.S)


def condition(expr, ctx):
    if expr is None:
        return True
    m = re.fullmatch(r"\s*\$\{\{(.*)\}\}\s*", str(expr), flags=re.S)
    return bool(evaluate(m[1] if m else str(expr), ctx))


def parse_outputs(text):
    out, lines = {}, iter(text.replace("\r\n", "\n").split("\n"))
    for line in lines:
        m = re.match(r"([\w-]+)<<(\S+)$", line)
        if m:
            body = []
            for inner in lines:
                if inner == m[2]:
                    break
                body.append(inner)
            out[m[1]] = "\n".join(body)
        elif "=" in line:
            k, v = line.split("=", 1)
            out[k] = v
    return out


def load_workflow(path=WORKFLOW):
    return yaml.safe_load(pathlib.Path(path).read_text())


def plan_job(wf, job):
    """Steps of a job with action = run | skip | artifact | download. New or renamed steps fail loudly here."""
    windows = str(wf["jobs"][job]["runs-on"]).startswith("windows")
    plan = []
    for s in wf["jobs"][job]["steps"]:
        step = {**s, "name": s.get("name") or s.get("uses") or s["run"].splitlines()[0], "outputs": {}, "why": ""}
        if "uses" in s:
            action = s["uses"].split("@")[0]
            if action == "actions/upload-artifact":
                step["action"] = "artifact"
            elif action == "actions/download-artifact":
                step["action"] = "download"
            elif action in PROVIDED_ACTIONS:
                step.update(action="skip", why="já existe no ambiente local")
            else:
                raise CiError(f"action nova no release.yml, ensine o ci_local.py: {s['uses']}")
        else:
            step.update(action="run", explicit_shell="shell" in s, shell=s.get("shell", "pwsh" if windows else "bash"))
            if s.get("name") == AMO_STEP:
                step.update(action="skip", why="AMO só no CI de verdade", outputs={"has_signed_xpi": "false"})
            elif "gh release" in s["run"]:
                step.update(action="skip", why="publicação só no CI de verdade")
            elif "sudo apt-get" in s["run"]:
                step.update(action="skip", why="pacotes já na imagem do contêiner")
        plan.append(step)
    if job == "linux-x64" and AMO_STEP not in [s["name"] for s in plan]:
        raise CiError(f"etapa {AMO_STEP!r} sumiu do release.yml: confira o que deve ser pulado")
    return plan


def require_space(where, free_gb, need_gb):
    if free_gb < need_gb:
        raise CiError(f"{where}: {free_gb:.1f} GB livres, precisa de uns {need_gb} GB. Libere espaço e rode de novo.")


def ps_quote(s):
    return "'" + str(s).replace("'", "''") + "'"


# ───────────── environments ─────────────

def sh(*cmd, **kw):
    r = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, errors="replace", **kw)
    if r.returncode:
        raise CiError(f"{cmd[0]} falhou ({r.returncode}): {(r.stderr or r.stdout).strip()[-800:]}")
    return r.stdout


def clone_head(dest, tag):
    """Clean checkout of HEAD with the history gen-changelog needs. The tag exists only in this copy."""
    sh("git", "clone", "-q", "--no-hardlinks", ROOT, dest)
    sh("git", "-C", dest, "checkout", "-q", "--detach", sh("git", "-C", ROOT, "rev-parse", "HEAD").strip())
    sh("git", "-C", dest, "tag", "-f", tag)
    sh("git", "-C", dest, "remote", "remove", "origin")


def fresh_workspace(ws, tag):
    keep = ws.parent / (ws.name + ".keep")
    for k in KEEP:
        if (ws / k).is_dir() and not (ws / k).is_symlink():
            (keep / k).parent.mkdir(parents=True, exist_ok=True)
            (ws / k).rename(keep / k)
    if ws.exists():
        shutil.rmtree(ws)
    clone_head(ws, tag)
    for k in KEEP:
        if (keep / k).exists():
            (ws / k).parent.mkdir(parents=True, exist_ok=True)
            (keep / k).rename(ws / k)
    shutil.rmtree(keep, ignore_errors=True)


def run_logged(cmd, log, env=None, cwd=None):
    with open(log, "wb") as f:
        try:
            return subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env, cwd=cwd,
                                  timeout=STEP_TIMEOUT_S).returncode
        except subprocess.TimeoutExpired:
            f.write(f"\nci_local: etapa passou de {STEP_TIMEOUT_S // 60} min\n".encode())
            return 124


class Host:
    """Android and publish jobs: run on this PC."""

    def __init__(self, job, tag):
        self.ws, self.tmp = CACHE / job / "ws", CACHE / job / "tmp"
        cached = (self.ws / KEEP[1]).exists() or (self.ws / KEEP[0]).exists()
        CACHE.mkdir(parents=True, exist_ok=True)
        require_space(f"PC ({job})", shutil.disk_usage(CACHE).free / 1e9, SPACE_GB[job][cached])
        shutil.rmtree(self.tmp, ignore_errors=True)
        self.tmp.mkdir(parents=True)
        # The CRX tool refuses any key but the official one unless told the expected ID.
        (self.tmp / "crx-tool.sh").write_text('#!/bin/sh\nexec dart run tool/build_extension_crx.dart '
                                              '--test-expected-id "$CHRONOS_CRX_EXPECTED_ID" "$@"\n')
        (self.tmp / "crx-tool.sh").chmod(0o755)
        fresh_workspace(self.ws, tag)

    def paths(self):
        return str(self.ws), str(self.tmp)

    def run(self, step, script, env, log):
        (self.tmp / "out").write_text("")
        (self.tmp / "step.sh").write_text(script)
        opts = ["--noprofile", "--norc", "-eo", "pipefail"] if step["explicit_shell"] else ["-e"]
        code = self.execute(["bash", *opts, self.paths()[1] + "/step.sh"], step.get("working-directory", "."), env, log)
        return code, parse_outputs((self.tmp / "out").read_text())

    def execute(self, cmd, wd, env, log):
        sdk = {"ANDROID_HOME": os.environ.get("ANDROID_HOME") or str(pathlib.Path.home() / "Android/Sdk")}
        # Without this Gradle and Kotlin leave ~3 GB of daemons running after the build.
        gradle = {"GRADLE_OPTS": "-Dorg.gradle.daemon=false -Dkotlin.compiler.execution.strategy=in-process"}
        return run_logged(cmd, log, {**os.environ, **sdk, **gradle, **env}, self.ws / wd)

    def collect(self, pattern, dest):
        """upload-artifact: copies the files to dest. True = nothing matched."""
        files = glob.glob(str(self.ws / pattern))
        dest.mkdir(parents=True, exist_ok=True)
        for f in files:
            shutil.copy2(f, dest)
        return not files

    def provide(self, src, path):
        """download-artifact: files a previous job left in src."""
        files = sorted(src.glob("*"))
        if not files:
            raise CiError(f"artefato {src.name} não existe: rode o job que o gera junto com este")
        (self.ws / path).mkdir(parents=True, exist_ok=True)
        for f in files:
            shutil.copy2(f, self.ws / path)

    def close(self):
        pass


class Container(Host):
    """Linux job: the same image as pre-tag-check.sh, one container for the whole job."""

    WS, TMP = "/tmp/workspace", "/ci-tmp"

    def __init__(self, job, tag):
        super().__init__(job, tag)
        m = re.search(r'^CI_IMAGE="chronos-pre-tag-ci:\$\{RUNS_ON\}-flutter-\$\{FLUTTER_VERSION\}-(\S+)"',
                      (ROOT / "scripts/pre-tag-check.sh").read_text(), re.M)
        spec = load_workflow()["jobs"][job]
        image = f"chronos-pre-tag-ci:{spec['runs-on']}-flutter-{spec['env']['FLUTTER_VERSION']}-{m[1]}"
        if subprocess.run(["docker", "image", "inspect", image], capture_output=True).returncode:
            raise CiError(f"imagem {image} não existe: rode scripts/pre-tag-check.sh uma vez")
        home = CACHE / job / "home"
        for d in ("cargo", "pub", "user"):
            (home / d).mkdir(parents=True, exist_ok=True)
        uid, gid = os.getuid(), os.getgid()
        for name, line in (("passwd", f"runner:x:{uid}:{gid}::/ci-home/user:/bin/bash\n"), ("group", f"runner:x:{gid}:\n")):
            base = sh("docker", "run", "--rm", "--entrypoint", "cat", image, f"/etc/{name}")
            (home / name).write_text(base if f":{uid}:" in base else base + line)
        self.id = sh("docker", "run", "-d", "--rm", "--init", "--network=host", "--user", f"{uid}:{gid}",
                     "-v", f"{home}/passwd:/etc/passwd:ro", "-v", f"{home}/group:/etc/group:ro",
                     "-v", f"{home}:/ci-home", "-v", f"{self.ws}:{self.WS}", "-v", f"{self.tmp}:{self.TMP}",
                     "-e", "TZ=UTC", "-e", "HOME=/ci-home/user", "-e", "CARGO_HOME=/ci-home/cargo",
                     "-e", "PUB_CACHE=/ci-home/pub", "-e", "RUSTUP_HOME=/opt/rustup",
                     "-e", "PATH=/opt/flutter/bin:/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                     image, "sleep", "infinity").strip()

    def paths(self):
        return self.WS, self.TMP

    def execute(self, cmd, wd, env, log):
        names = [x for k in env for x in ("-e", k)]  # values travel in the environment, not in the command line
        return run_logged(["docker", "exec", *names, "-w", f"{self.WS}/{wd}", self.id, *cmd], log, {**os.environ, **env})

    def close(self):
        subprocess.run(["docker", "stop", "-t", "2", self.id], capture_output=True)


class WindowsVm:
    """Windows job: the libvirt VM over ssh."""

    DOMAIN, URI = "chronos-win11", ("virsh", "-c", "qemu:///system")

    def __init__(self, job, tag):
        cfg = dict(re.findall(r"^(\w+)='?([^'\n]*)'?$", (ROOT / "scripts/vm-windows.env").read_text(), re.M))
        self.target = f"{cfg['VM_USER']}@{cfg['VM_HOST']}"
        self.opts = ["-i", cfg["SSH_KEY"], "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"]
        self.base = f"C:\\Users\\{cfg['VM_USER']}\\chronos-ci-local"
        self.ws, self.tmp, self.tools = (self.base + "\\" + d for d in ("ws", "tmp", "tools"))
        self.started = "running" not in sh(*self.URI, "domstate", self.DOMAIN)
        if self.started:
            sh(*self.URI, "start", self.DOMAIN)
        try:
            self.prepare(job, tag)
        except BaseException:
            self.close()
            raise

    def prepare(self, job, tag):
        for _ in range(60):
            if subprocess.run(["ssh", *self.opts, self.target, "echo ok"], capture_output=True).returncode == 0:
                break
            time.sleep(3)
        else:
            raise CiError("a VM Windows não respondeu por ssh")
        q, keep = ps_quote, self.base + "\\keep"
        info = self.ps(f"(Get-PSDrive C).Free; Test-Path {q(self.ws + chr(92) + 'rust' + chr(92) + 'target')}; "
                       f"Test-Path {q(self.tools + chr(92) + 'python' + chr(92) + 'python.exe')}").split()
        require_space("VM Windows", int(info[0]) / 1e9, SPACE_GB[job][info[1] == "True"])
        if info[2] != "True":
            raise CiError(f"falta o Python na VM: extraia o zip 'embeddable' de python.org em {self.tools}\\python")
        moves = "".join(
            f"if (Test-Path '{a}\\{k}') {{ New-Item -ItemType Directory -Force (Split-Path '{b}\\{k}') | Out-Null; "
            f"Move-Item '{a}\\{k}' '{b}\\{k}' }}\n"
            for a, b in ((self.ws, keep), (keep, self.ws)) for k in (p.replace("/", "\\") for p in KEEP)).splitlines(True)
        half = len(moves) // 2
        self.ps("$ErrorActionPreference='Stop'\n" + "".join(moves[:half]) +
                f"foreach ($d in {q(self.ws)},{q(self.tmp)}) {{ if (Test-Path $d) {{ Remove-Item -Recurse -Force $d }}; "
                "New-Item -ItemType Directory -Force $d | Out-Null }")
        with tempfile.TemporaryDirectory() as t:
            clone_head(f"{t}/ws", tag)
            # No mtimes (-m on extraction): cargo must see every source as new.
            tar = subprocess.Popen(["tar", "-C", f"{t}/ws", "-cf", "-", "."], stdout=subprocess.PIPE)
            sh("ssh", *self.opts, self.target, f'tar -xmf - -C "{self.ws}"', stdin=tar.stdout)
            if tar.wait():
                raise CiError("falha ao empacotar o código para a VM")
        self.ps("$ErrorActionPreference='Stop'\n" + "".join(moves[half:]))

    def ps(self, script):
        full = "$ProgressPreference='SilentlyContinue'\n" + script
        enc = base64.b64encode(full.encode("utf-16-le")).decode()
        return sh("ssh", *self.opts, self.target, f"powershell -NoProfile -EncodedCommand {enc}")

    def paths(self):
        return self.ws, self.tmp

    def run(self, step, script, env, log):
        if step["shell"] == "bash":
            body = f"& 'C:\\Program Files\\Git\\bin\\bash.exe' --noprofile --norc -eo pipefail '{self.tmp}\\step.sh'\n"
        elif step["shell"] == "pwsh":
            body = script + "\n"
        else:
            raise CiError(f"shell não suportado: {step['shell']}")
        cwd = self.ws + "\\" + step.get("working-directory", ".")
        head = ["$ErrorActionPreference = 'stop'", "$ProgressPreference = 'SilentlyContinue'",
                # sshd sets HOME; a Windows desktop session and the CI do not.
                "Remove-Item Env:HOME -ErrorAction SilentlyContinue",
                # The VM disk is small: test binaries without debug info take a fraction of the space.
                "$env:CARGO_PROFILE_DEV_DEBUG = '0'; $env:CARGO_PROFILE_TEST_DEBUG = '0'"]
        head += [f"$env:{k} = {ps_quote(v)}" for k, v in env.items()]
        head += [f"$env:Path = '{self.tools}\\python;' + $env:LOCALAPPDATA + '\\Programs\\Inno Setup 6;' + $env:Path",
                 f"Set-Location {ps_quote(cwd)}"]
        tail = "if (Test-Path variable:\\LASTEXITCODE) { exit $LASTEXITCODE }\n"
        with tempfile.TemporaryDirectory() as t:
            d = pathlib.Path(t)
            (d / "step.ps1").write_text("\r\n".join(head) + "\r\n" + body + tail, encoding="utf-8-sig")
            (d / "step.sh").write_text(script)
            (d / "out").write_text("")
            sh("scp", "-q", *self.opts, d / "step.ps1", d / "step.sh", d / "out",
               f"{self.target}:{self.tmp.replace(chr(92), '/')}/")
        code = run_logged(["ssh", *self.opts, self.target,
                           f"powershell -NoProfile -ExecutionPolicy Bypass -File {self.tmp}\\step.ps1"], log)
        return code, parse_outputs(self.ps(f"Get-Content -Raw -LiteralPath '{self.tmp}\\out'"))

    def collect(self, pattern, dest):
        names = self.ps(f"Get-ChildItem -Path {ps_quote(self.ws + chr(92) + pattern)} -ErrorAction SilentlyContinue | "
                        "ForEach-Object FullName").split("\n")
        dest.mkdir(parents=True, exist_ok=True)
        files = [n.strip() for n in names if n.strip()]
        for f in files:
            sh("scp", "-q", *self.opts, f"{self.target}:{f.replace(chr(92), '/')}", f"{dest}/")
        return not files

    def provide(self, src, path):
        raise CiError("download-artifact no job do Windows não é simulado: ensine o ci_local.py")

    def close(self):
        if self.started:
            subprocess.run([*self.URI, "shutdown", self.DOMAIN], capture_output=True)


ENVIRONMENTS = {"linux-x64": Container, "windows-x64": WindowsVm, "android": Host, "publish": Host}


# ───────────── running ─────────────

def throwaway_secrets(wf):
    """Fresh keys for every secret release.yml mentions; an unknown secret is an error, so it cannot go unnoticed."""
    with tempfile.TemporaryDirectory() as t:
        ext = sh("openssl", "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048")
        der = subprocess.run(["openssl", "pkey", "-pubout", "-outform", "DER"], input=ext.encode(),
                             capture_output=True, check=True).stdout
        crx_id = "".join(chr(97 + int(c, 16)) for c in hashlib.sha256(der).hexdigest()[:32])
        ks = pathlib.Path(t) / "ks.jks"
        sh("keytool", "-genkeypair", "-keystore", ks, "-alias", "ci", "-keyalg", "RSA", "-keysize", "2048", "-validity",
           "2", "-storepass", "throwaway", "-keypass", "throwaway", "-dname", "CN=Chronos CI local")
        secrets = {
            "CHRONOS_CLOUD_CLIENTS": (ROOT / "rust/cloud_clients.example.json").read_text(),
            "CHRONOS_EXTENSION_PEM": ext,
            "CHRONOS_UPDATE_SIGNING_KEY": sh("openssl", "genpkey", "-algorithm", "ED25519"),
            "CHRONOS_ANDROID_KEYSTORE_B64": base64.b64encode(ks.read_bytes()).decode(),
            "CHRONOS_ANDROID_KEYSTORE_PASSWORD": "throwaway",
            "CHRONOS_ANDROID_KEY_ALIAS": "ci",
            "CHRONOS_ANDROID_KEY_PASSWORD": "throwaway",
        }
    used = set(re.findall(r"secrets\.(\w+)", yaml.dump(wf)))
    unknown = used - set(secrets) - {"AMO_JWT_ISSUER", "AMO_JWT_SECRET"}
    if unknown:
        raise CiError(f"segredo novo no release.yml, ensine o ci_local.py: {sorted(unknown)}")
    return secrets, crx_id


def job_results(results):
    """The needs.<job>.result values, from the jobs that ran before."""
    return {f"needs.{j}.result": "skipped" if not results.get(j) else
            "failure" if any(r[0] == "FALHA" for r in results[j]) else "success" for j in JOBS if j != "publish"}


def run_job(wf, job, tag, secrets, crx_id, results):
    rows = results[job] = []
    logs = LOGS / job
    shutil.rmtree(logs, ignore_errors=True)
    logs.mkdir(parents=True)
    env_box = None

    def note(status, name, secs=0.0, extra=""):
        rows.append((status, name, secs))
        print(f"[{job}] {status:5} {secs:5.0f}s  {name}{'  ' + extra if extra else ''}", flush=True)

    try:
        plan = plan_job(wf, job)
        t0 = time.time()
        env_box = ENVIRONMENTS[job](job, tag)
        note("ok", "(preparar ambiente)", time.time() - t0)
        ws, tmp = env_box.paths()
        sep = "\\" if job.startswith("windows") else "/"
        ctx = {"github.event_name": "push", "github.ref": f"refs/tags/{tag}", "github.ref_name": tag,
               "needs.linux-x64.outputs.has_signed_xpi": "false", **job_results(results), **{f"secrets.{k}": v for k, v in secrets.items()}}
        base_env = {"CI": "true", "GITHUB_REF_NAME": tag, "GITHUB_REF": f"refs/tags/{tag}", "GITHUB_EVENT_NAME": "push",
                    "GITHUB_OUTPUT": tmp + sep + "out", "RUNNER_TEMP": tmp, "GITHUB_WORKSPACE": ws,
                    "CHRONOS_CRX_EXPECTED_ID": crx_id, "CHRONOS_CRX_TOOL": tmp + sep + "crx-tool.sh",
                    "CARGO_INCREMENTAL": "0"}  # rust-cache sets the same in the CI
        for scope in (wf, wf["jobs"][job]):
            for k, v in (scope.get("env") or {}).items():
                base_env[k] = render(v, ctx)
                ctx[f"env.{k}"] = base_env[k]
        failed = False
        for n, step in enumerate(plan):
            always = "always()" in str(step.get("if"))
            if failed and not always:
                note("—", step["name"], extra="não rodou: etapa anterior falhou")
                continue
            outputs = step["outputs"]
            if not condition(step.get("if"), ctx):
                note("pulou", step["name"], extra="condição do CI é falsa")
            elif step["action"] == "skip":
                note("pulou", step["name"], extra=step["why"])
            elif step["action"] == "artifact":
                bad = env_box.collect(render(step["with"]["path"], ctx), ARTIFACTS / step["with"]["name"])
                failed |= bad
                note("FALHA" if bad else "ok", f"{step['name']} ({step['with']['path']})")
            elif step["action"] == "download":
                env_box.provide(ARTIFACTS / step["with"]["name"], render(step["with"]["path"], ctx))
                note("ok", f"{step['name']} ({step['with']['name']})")
            else:
                log = logs / f"{n:02d}-{re.sub(r'[^A-Za-z0-9]+', '-', step['name']).strip('-')[:50]}.log"
                env = {**base_env, **{k: render(v, ctx) for k, v in (step.get("env") or {}).items()}}
                t0 = time.time()
                code, outputs = env_box.run(step, render(step["run"], ctx), env, log)
                note("FALHA" if code else "ok", step["name"], time.time() - t0, f"exit {code}: {log}" if code else "")
                # A failed test suite does not hide what the build steps would show.
                failed |= bool(code) and not step["name"].endswith(" tests")
            if "id" in step:
                ctx.update({f"steps.{step['id']}.outputs.{k}": v for k, v in outputs.items()})
    except Exception as e:  # every job must reach the summary
        note("FALHA", f"{type(e).__name__}: {e}" if not isinstance(e, CiError) else str(e))
    finally:
        if env_box:
            env_box.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--tag", help="tag simulada (padrão: a tag local mais nova)")
    ap.add_argument("--job", action="append", choices=JOBS, help="só este job (pode repetir)")
    ap.add_argument("--list", action="store_true", help="só mostra o que roda e o que é pulado")
    a = ap.parse_args()
    wf, jobs = load_workflow(), a.job or list(JOBS)
    if set(wf["jobs"]) != set(JOBS):
        raise CiError(f"os jobs do release.yml mudaram: {sorted(wf['jobs'])}")
    if a.list:
        for job in jobs:
            for s in plan_job(wf, job):
                print(f"{job:12} {s['action']:9} {s['name']}{'  — ' + s['why'] if s['why'] else ''}")
        return 0
    tag = a.tag or sh("git", "-C", ROOT, "tag", "--sort=-creatordate").split()[0]
    sha = sh("git", "-C", ROOT, "rev-parse", "--short", "HEAD").strip()
    dirty = bool(sh("git", "-C", ROOT, "status", "--porcelain").strip())
    print(f"Simulando a tag {tag} no commit {sha}" + (" (mudanças não commitadas ficam DE FORA)" if dirty else ""), flush=True)
    secrets, crx_id = throwaway_secrets(wf)
    results = {}
    shutil.rmtree(ARTIFACTS, ignore_errors=True)
    # Linux container + VM fit in RAM together; the Android build waits for them, and publish needs all three.
    for group in (("linux-x64", "windows-x64"), ("android",), ("publish",)):
        threads = [threading.Thread(target=run_job, args=(wf, j, tag, secrets, crx_id, results)) for j in group if j in jobs]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
    bad = {j: [n for st, n, _ in r if st == "FALHA"] for j, r in results.items()}
    print("\n==== RESUMO ====")
    for j, r in results.items():
        print(f"{'FALHA' if bad[j] else 'OK':6}{j:12} {sum(s for *_, s in r) / 60:5.1f} min  {'; '.join(bad[j])}")
    print(f"Commit {sha}, tag simulada {tag}. Pulado: AMO e publicação.")
    return 1 if any(bad.values()) else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except CiError as e:
        sys.exit(f"Erro: {e}")
