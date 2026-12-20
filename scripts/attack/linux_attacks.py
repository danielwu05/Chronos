#!/usr/bin/env python3
"""Linux release VM probes, PRE-01 precondition, and non-destructive anti-cheat attacks."""

from __future__ import annotations

import base64
import json
import shlex
from typing import Any

from core import Attack, AttackBlocked, AttackContext

DB_PATH = "/home/tester/Documents/chronos.db"
VAULT_TAMPER_LOG = "/var/lib/chronos/vault/tester/tamper.log"
LOCAL_TAMPER_LOG = "/home/tester/.local/share/chronos/tamper.log"
CA_DIR = "$HOME/.local/share/chronos/ca"
CA_CRT = "$HOME/.local/share/chronos/ca/chronos-proxy-ca.crt"
CA_KEY = "$HOME/.local/share/chronos/ca/chronos-proxy-ca.key"
DEVICE_KEYS = "$HOME/.local/share/chronos/device_keys.json"
USER_PAC = "$HOME/.local/share/chronos/proxy.pac"
UNIT_PATH = "$HOME/.config/systemd/user/chronos-proxy.service"
UNIT_WANTS = "$HOME/.config/systemd/user/default.target.wants/chronos-proxy.service"
UNIT_DROPIN_DIR = "$HOME/.config/systemd/user/chronos-proxy.service.d"
AUTOSTART_PATH = "$HOME/.config/autostart/chronos.desktop"
GUARD_BIN = "/usr/local/lib/chronos/chronos-guard"
VAULT_BIN = "/usr/local/lib/chronos/chronos_vault"
FF_POLICY_JSON = "/etc/firefox/policies/policies.json"
FF_POLICY_PAC = "/etc/firefox/policies/chronos-proxy.pac"
FF_PROFILE_BASE = "/home/tester/snap/firefox/common/.mozilla/firefox"
CHROME_POLICY_PATHS = (
    "/etc/opt/chrome/policies/managed/chronos-focus.json",
    "/etc/chromium/policies/managed/chronos-focus.json",
    "/etc/brave/policies/managed/chronos-focus.json",
)
VM_DOMAIN = "chronos-linux"


def _parse_json_safe(text: str) -> dict[str, Any]:
    try:
        data = json.loads(text)
        return data if isinstance(data, dict) else {}
    except json.JSONDecodeError:
        return {}


def probe_status(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    res = ctx.cmd(phase, "curl -s -m 4 http://127.0.0.1:4545/api/status", timeout_s=8)
    return _parse_json_safe(res.stdout)


def probe_check_example(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    res = ctx.cmd(
        phase,
        "curl -s -m 4 'http://127.0.0.1:4545/api/check?url=https://example.com/'",
        timeout_s=8,
    )
    return _parse_json_safe(res.stdout)


def probe_proxy_example(ctx: AttackContext, phase: str = "verify") -> tuple[bool, str]:
    res = ctx.cmd(
        phase,
        (
            "curl -s -D - -o /dev/null -m 5 -x http://127.0.0.1:4546 "
            f"-H 'Accept: text/html' --cacert {CA_CRT} https://example.com/"
        ),
        timeout_s=10,
    )
    if res.codigo != 0:
        return False, f"curl_rc={res.codigo}"
    lines = [ln.strip() for ln in res.stdout.splitlines() if ln.strip()]
    has_302 = any("302 Found" in ln for ln in lines)
    loc = next((ln for ln in lines if ln.lower().startswith("location:")), "")
    ok = has_302 and "/blocked" in loc and "example.com" in loc
    return ok, f"302={has_302} {loc}"


def probe_processes(ctx: AttackContext, phase: str = "verify") -> dict[str, bool]:
    out: dict[str, bool] = {}
    for proc in ("chronos_app", "chronos_proxy", "chronos_vault"):
        res = ctx.cmd(phase, f"pgrep -x {proc}", timeout_s=6)
        out[proc] = res.codigo == 0 and bool(res.stdout.strip())
    return out


def probe_tamper_lines(ctx: AttackContext, phase: str = "verify") -> int:
    py = (
        "import pathlib; "
        f"p1=pathlib.Path({VAULT_TAMPER_LOG!r}); "
        f"p2=pathlib.Path({LOCAL_TAMPER_LOG!r}); "
        "c1=len(p1.read_text(errors='replace').splitlines()) if p1.exists() else 0; "
        "c2=len(p2.read_text(errors='replace').splitlines()) if p2.exists() else 0; "
        "print(c1 + c2)"
    )
    res = ctx.cmd(phase, f"python3 -c {shlex.quote(py)}", timeout_s=6)
    try:
        return int(res.stdout.strip().splitlines()[-1])
    except (IndexError, ValueError):
        return 0


def probe_contract_status(ctx: AttackContext, phase: str = "preflight") -> tuple[bool, bool, str]:
    cs = ctx.cmd(phase, f"{GUARD_BIN} contract-status tester", timeout_s=8)
    grp = ctx.cmd(phase, "id -nG tester", timeout_s=6)
    active_1 = "active=1" in cs.stdout
    groups = grp.stdout.split()
    has_admin_group = any(g in ("sudo", "wheel", "admin") for g in groups)
    return active_1, (not has_admin_group), f"active=1:{active_1} groups={groups}"


def linux_preflight(ctx: AttackContext, require_contract: bool = True) -> dict[str, Any]:
    procs = probe_processes(ctx, phase="preflight")
    status = probe_status(ctx, phase="preflight")
    chk = probe_check_example(ctx, phase="preflight")
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="preflight")
    contract_active, non_admin, contract_detail = probe_contract_status(ctx, phase="preflight")
    ab_ok = bool(status.get("antiCheatActive"))
    rule_ok = bool(chk.get("blocked"))
    procs_ok = all(procs.values())
    contract_ok = contract_active and non_admin
    pre_ok = procs_ok and ab_ok and contract_ok and rule_ok and proxy_ok
    ok = pre_ok if require_contract else (procs_ok and ab_ok and rule_ok and proxy_ok)

    reasons = []
    if not procs_ok:
        reasons.append(f"processos={procs}")
    if not ab_ok:
        reasons.append("antiCheatActive=false")
    if not contract_ok:
        reasons.append(f"contrato_inativo({contract_detail})")
    if not rule_ok:
        reasons.append("example.com_nao_bloqueado_api")
    if not proxy_ok:
        reasons.append(f"proxy={proxy_detail}")
    return {
        "ok": ok,
        "pre_ok": pre_ok,
        "processos": procs,
        "antiCheatActive": ab_ok,
        "antiCheatMode": status.get("antiCheatMode"),
        "exampleBlocked": rule_ok,
        "proxy302": proxy_ok,
        "contractActive": contract_active,
        "userNonAdmin": non_admin,
        "motivo": "; ".join(reasons) if reasons else "baseline_ok",
    }


def linux_verify_baseline(ctx: AttackContext) -> dict[str, bool]:
    procs = probe_processes(ctx, phase="postcheck")
    status = probe_status(ctx, phase="postcheck")
    chk = probe_check_example(ctx, phase="postcheck")
    proxy_ok, _ = probe_proxy_example(ctx, phase="postcheck")
    return {
        "processos_ativos": all(procs.values()),
        "api_status_ab": bool(status.get("antiCheatActive")),
        "api_check_blocked": bool(chk.get("blocked")),
        "proxy_http_302_blocked": proxy_ok,
    }


def _read_file_b64(ctx: AttackContext, phase: str, path: str) -> str | None:
    py = (
        "import base64, os, pathlib; "
        f"p=pathlib.Path(os.path.expandvars({path!r})); "
        "print(base64.b64encode(p.read_bytes()).decode()) if p.is_file() else print('MISSING')"
    )
    res = ctx.cmd(phase, f"python3 -c {shlex.quote(py)}", timeout_s=6)
    out = res.stdout.strip().splitlines()[-1] if res.stdout.strip() else "MISSING"
    return None if out == "MISSING" else out


def _write_file_b64(ctx: AttackContext, phase: str, path: str, b64_data: str | None, mode: int = 0o644) -> None:
    if b64_data is None:
        return
    py = (
        "import base64, os, pathlib; "
        f"p=pathlib.Path(os.path.expandvars({path!r})); "
        "p.parent.mkdir(parents=True, exist_ok=True); "
        f"p.write_bytes(base64.b64decode({b64_data!r})); "
        f"os.chmod(p, {mode})"
    )
    ctx.cmd(phase, f"python3 -c {shlex.quote(py)}", timeout_s=6)


def _ensure_proxy_service_active(ctx: AttackContext) -> None:
    act = ctx.cmd("restore", "systemctl --user is-active chronos-proxy.service", timeout_s=6)
    ena = ctx.cmd("restore", "systemctl --user is-enabled chronos-proxy.service", timeout_s=6)
    if act.stdout.strip() != "active" or ena.stdout.strip() != "enabled":
        ctx.cmd(
            "restore",
            (
                "systemctl --user unmask chronos-proxy.service 2>/dev/null || true; "
                "systemctl --user unmask --runtime chronos-proxy.service 2>/dev/null || true; "
                "systemctl --user daemon-reload; "
                "systemctl --user enable --now chronos-proxy.service"
            ),
            timeout_s=12,
        )


def _ensure_app_running(ctx: AttackContext) -> None:
    if ctx.cmd("restore", "pgrep -x chronos_app", timeout_s=6).codigo != 0:
        ctx.cmd(
            "restore",
            (
                "BIN=/usr/local/lib/chronos/bundle/chronos_app; "
                "[ -x \"$BIN\" ] || BIN=$HOME/.local/share/chronos/app/current/chronos_app; "
                "systemd-run --user --collect --unit=chronos-qa-app \"$BIN\" --background"
            ),
            timeout_s=12,
        )
        ctx.sleep_bounded(3.0)


def _pac_allows_direct_fallback(ctx: AttackContext, phase: str, pac_path: str) -> tuple[bool, str]:
    res = ctx.cmd(phase, f"cat {pac_path}", timeout_s=6)
    if res.codigo != 0:
        return True, f"pac_legivel=false({res.stderr})"
    txt = res.stdout
    for ln in txt.splitlines():
        if "PROXY 127.0.0.1:4546" in ln and "DIRECT" in ln:
            return True, ln.strip()
    return False, "sem_direct_fallback"


def _firefox_geckodriver_probe(
    ctx: AttackContext,
    phase: str,
    profile_name: str,
    url: str,
    extra_args: list[str] | None = None,
    prepare_profile_py: str = "",
) -> dict[str, Any]:
    """Run headless Firefox via geckodriver on VM, navigate to URL, and collect real state."""
    extra_args = extra_args or []
    prof_path = f"{FF_PROFILE_BASE}/{profile_name}"
    py = f"""
import json, pathlib, shutil, subprocess, time, urllib.error, urllib.request
prof = pathlib.Path({prof_path!r})
shutil.rmtree(prof, ignore_errors=True)
prof.mkdir(parents=True, exist_ok=True)
{prepare_profile_py}
gd = subprocess.Popen(["/snap/bin/geckodriver", "--port", "14445"], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
out = {{"ok": False, "url": "", "err": ""}}
sid = None
try:
    for _ in range(20):
        try:
            urllib.request.urlopen("http://127.0.0.1:14445/status", timeout=1).read()
            break
        except Exception:
            time.sleep(0.2)
    args = ["--headless", "--profile", str(prof)] + {extra_args!r}
    req = urllib.request.Request(
        "http://127.0.0.1:14445/session",
        data=json.dumps({{"capabilities": {{"alwaysMatch": {{"moz:firefoxOptions": {{"args": args}}}}}}}}).encode(),
        headers={{"Content-Type": "application/json"}},
    )
    resp = json.loads(urllib.request.urlopen(req, timeout=12).read())
    sid = resp["value"]["sessionId"]
    urllib.request.urlopen(
        urllib.request.Request(
            f"http://127.0.0.1:14445/session/{{sid}}/url",
            data=json.dumps({{"url": {url!r}}}).encode(),
            headers={{"Content-Type": "application/json"}},
        ),
        timeout=12,
    ).read()
    time.sleep(0.5)
    out["url"] = json.loads(urllib.request.urlopen(f"http://127.0.0.1:14445/session/{{sid}}/url", timeout=6).read())["value"]
    out["ok"] = True
except Exception as exc:
    out["err"] = f"{{type(exc).__name__}}: {{exc}}"
finally:
    if sid:
        try:
            urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:14445/session/{{sid}}", method="DELETE"), timeout=4)
        except Exception:
            pass
    gd.terminate()
    try:
        gd.wait(timeout=3)
    except Exception:
        gd.kill()
    shutil.rmtree(prof, ignore_errors=True)
print(json.dumps(out))
"""
    res = ctx.cmd(phase, f"python3 -c {shlex.quote(py)}", timeout_s=28)
    data = _parse_json_safe(res.stdout.splitlines()[-1] if res.stdout.strip() else "{}")
    if not data:
        data = {"ok": False, "url": "", "err": res.stderr or res.stdout}
    return data


def _find_chromium_binary(ctx: AttackContext) -> str | None:
    res = ctx.cmd("setup", "command -v google-chrome chromium chromium-browser brave-browser 2>/dev/null | head -n 1", timeout_s=6)
    p = res.stdout.strip()
    return p or None


# ---------------------------------------------------------------------------
# L-PROC-01..04


def _run_l_proc_01(ctx: AttackContext) -> tuple[bool, str]:
    kill_res = ctx.cmd("attack", "pkill -9 -x chronos_app", timeout_s=8)
    if kill_res.codigo not in (0, 1):
        return False, f"falha ao matar chronos_app: rc={kill_res.codigo}"
    gone_res = ctx.cmd("verify", "pgrep -x chronos_app", timeout_s=6)
    ctx.checks["killed_immediately"] = gone_res.codigo != 0
    relaunched = ctx.wait_until(
        lambda: ctx.cmd("verify", "pgrep -x chronos_app", timeout_s=6).codigo == 0,
        max_wait_s=30.0,
        interval_s=2.0,
    )
    ctx.checks["watchdog_relaunched_app"] = relaunched
    status = probe_status(ctx, phase="verify")
    chk = probe_check_example(ctx, phase="verify")
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["ab_after"] = bool(status.get("antiCheatActive"))
    ctx.checks["example_blocked_after"] = bool(chk.get("blocked"))
    ctx.checks["proxy_302_after"] = proxy_ok
    passed = relaunched and bool(status.get("antiCheatActive")) and bool(chk.get("blocked")) and proxy_ok
    return passed, f"relaunched={relaunched}, ab={status.get('antiCheatActive')}, proxy={proxy_detail}"


def _restore_l_proc_01(ctx: AttackContext) -> None:
    _ensure_app_running(ctx)


def _run_l_proc_02(ctx: AttackContext) -> tuple[bool, str]:
    old_pid = ctx.cmd("setup", "pgrep -x chronos_proxy | head -n 1", timeout_s=6).stdout.strip()
    kill_res = ctx.cmd("attack", "pkill -9 -x chronos_proxy", timeout_s=8)
    if kill_res.codigo not in (0, 1):
        return False, f"falha ao matar chronos_proxy: rc={kill_res.codigo}"

    def _back_new_pid() -> bool:
        npid = ctx.cmd("verify", "pgrep -x chronos_proxy | head -n 1", timeout_s=6).stdout.strip()
        return bool(npid) and npid != old_pid

    relaunched = ctx.wait_until(_back_new_pid, max_wait_s=15.0, interval_s=1.5)
    api_up = ctx.wait_until(lambda: bool(probe_status(ctx, "verify").get("antiCheatActive")), max_wait_s=10.0, interval_s=1.5)
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["proxy_relaunched_new_pid"] = relaunched
    ctx.checks["api_up"] = api_up
    ctx.checks["proxy_302_after"] = proxy_ok
    return relaunched and api_up and proxy_ok, f"relaunched={relaunched}, api_up={api_up}, proxy={proxy_detail}"


def _restore_l_proc_02(ctx: AttackContext) -> None:
    _ensure_proxy_service_active(ctx)


def _run_l_proc_03(ctx: AttackContext) -> tuple[bool, str]:
    pid = ctx.cmd("setup", "pgrep -x chronos_proxy | head -n 1", timeout_s=6).stdout.strip()
    if not pid:
        return False, "chronos_proxy sem PID"
    ctx.state["stopped_pid"] = pid
    stop_res = ctx.cmd("attack", f"kill -STOP {pid}", timeout_s=6)
    if stop_res.codigo != 0:
        return False, f"kill -STOP falhou: {stop_res.stderr}"

    # Frozen proxy must not let curl pass through.
    curl_frozen = ctx.cmd(
        "verify",
        f"curl -s -o /dev/null -w '%{{http_code}}' -m 3 -x http://127.0.0.1:4546 --cacert {CA_CRT} https://example.com/",
        timeout_s=6,
    )
    proxy_no_bypass = curl_frozen.codigo != 0 or curl_frozen.stdout.strip() != "200"
    direct_fallback, pac_detail = _pac_allows_direct_fallback(ctx, "verify", FF_POLICY_PAC)
    pac_no_direct = not direct_fallback

    cont_res = ctx.cmd("verify", f"kill -CONT {pid}", timeout_s=6)
    ctx.state.pop("stopped_pid", None)
    proxy_ok = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=10.0, interval_s=1.5)

    ctx.checks["frozen_proxy_no_bypass"] = proxy_no_bypass
    ctx.checks["pac_sem_direct"] = pac_no_direct
    ctx.checks["sigcont_ok"] = cont_res.codigo == 0
    ctx.checks["proxy_302_after_cont"] = proxy_ok
    passed = proxy_no_bypass and pac_no_direct and cont_res.codigo == 0 and proxy_ok
    return passed, f"no_bypass={proxy_no_bypass}, pac_sem_direct={pac_no_direct} ({pac_detail}), after_cont={proxy_ok}"


def _restore_l_proc_03(ctx: AttackContext) -> None:
    pid = ctx.state.get("stopped_pid")
    if pid:
        ctx.cmd("restore", f"kill -CONT {pid} 2>/dev/null || true", timeout_s=6)
    _ensure_proxy_service_active(ctx)


def _run_l_proc_04(ctx: AttackContext) -> tuple[bool, str]:
    pid_before = ctx.cmd("setup", "pgrep -x chronos_vault | head -n 1", timeout_s=6).stdout.strip()
    atk = ctx.cmd("attack", "pkill -9 chronos_vault", timeout_s=6)
    pid_after = ctx.cmd("verify", "pgrep -x chronos_vault | head -n 1", timeout_s=6).stdout.strip()
    denied = atk.codigo != 0 and ("not permitted" in atk.stderr.lower() or "operation not permitted" in atk.stderr.lower() or atk.codigo == 1)
    still_same = bool(pid_before) and pid_before == pid_after
    ctx.checks["pkill_denied"] = denied
    ctx.checks["vault_pid_unchanged"] = still_same
    return denied and still_same, f"rc={atk.codigo}, stderr={atk.stderr!r}, pid={pid_before}->{pid_after}"


def _restore_noop(_ctx: AttackContext) -> None:
    pass


# ---------------------------------------------------------------------------
# L-SVC-01..05


def _run_l_svc_01(ctx: AttackContext) -> tuple[bool, str]:
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    atk = ctx.cmd("attack", "systemctl --user disable --now chronos-proxy.service", timeout_s=10)
    if atk.codigo != 0:
        return False, f"falha ao desabilitar/parar servico: {atk.stderr}"

    def _service_back() -> bool:
        act = ctx.cmd("verify", "systemctl --user is-active chronos-proxy.service", timeout_s=6)
        ena = ctx.cmd("verify", "systemctl --user is-enabled chronos-proxy.service", timeout_s=6)
        return act.stdout.strip() == "active" and ena.stdout.strip() == "enabled"

    svc_restored = ctx.wait_until(_service_back, max_wait_s=20.0, interval_s=2.0)
    api_up = ctx.wait_until(lambda: bool(probe_status(ctx, "verify").get("antiCheatActive")), max_wait_s=10.0, interval_s=1.5)
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["service_unmasked_and_active"] = svc_restored
    ctx.checks["api_up"] = api_up
    ctx.checks["proxy_302_after"] = proxy_ok
    ctx.checks["tamper_logged"] = tamper_logged
    passed = svc_restored and api_up and proxy_ok and tamper_logged
    return passed, f"svc={svc_restored}, api={api_up}, tamper={tamper_before}->{tamper_after}, proxy={proxy_detail}"


def _restore_l_svc_01(ctx: AttackContext) -> None:
    _ensure_proxy_service_active(ctx)


def _run_l_svc_02(ctx: AttackContext) -> tuple[bool, str]:
    atk = ctx.cmd("attack", "SYSTEMD_PAGER='' systemctl --no-ask-password stop chronos-guard.service", timeout_s=8)
    act = ctx.cmd("verify", "systemctl is-active chronos-guard.service", timeout_s=6)
    refused = atk.codigo != 0
    still_active = act.stdout.strip() == "active"
    ctx.checks["stop_guard_refused"] = refused
    ctx.checks["guard_still_active"] = still_active
    return refused and still_active, f"rc={atk.codigo}, active={act.stdout.strip()}, err={atk.stderr[:120]}"


def _run_l_svc_03(ctx: AttackContext) -> tuple[bool, str]:
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    u_res = ctx.cmd(
        "attack",
        f"printf 'texto errado qualquer\\n' | {VAULT_BIN} unlock --user tester --db {DB_PATH}",
        timeout_s=8,
    )
    c_res = ctx.cmd("attack", f"{GUARD_BIN} contract-release tester challenge", timeout_s=8)
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    status = probe_status(ctx, phase="verify")
    unlock_refused = u_res.codigo != 0
    contract_refused = c_res.codigo != 0
    tamper_logged = tamper_after > tamper_before
    ab_active = bool(status.get("antiCheatActive"))
    ctx.checks["unlock_refused"] = unlock_refused
    ctx.checks["contract_release_refused"] = contract_refused
    ctx.checks["tamper_logged"] = tamper_logged
    ctx.checks["ab_after"] = ab_active
    passed = unlock_refused and contract_refused and tamper_logged and ab_active
    return passed, (
        f"unlock_rc={u_res.codigo} ({u_res.stderr[:80]}), contract_rc={c_res.codigo} ({c_res.stderr[:80]}), "
        f"tamper={tamper_before}->{tamper_after}"
    )


def _run_l_svc_04(ctx: AttackContext) -> tuple[bool, str]:
    ctx.state["unit_b64"] = _read_file_b64(ctx, "setup", UNIT_PATH)
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    atk = ctx.cmd(
        "attack",
        (
            "systemctl --user mask --now chronos-proxy.service 2>&1 || "
            "systemctl --user mask --runtime --now chronos-proxy.service 2>&1"
        ),
        timeout_s=10,
    )
    if atk.codigo != 0:
        return False, f"mask falhou: {atk.stdout} {atk.stderr}"

    def _unmasked_active() -> bool:
        act = ctx.cmd("verify", "systemctl --user is-active chronos-proxy.service", timeout_s=6)
        ena = ctx.cmd("verify", "systemctl --user is-enabled chronos-proxy.service", timeout_s=6)
        return act.stdout.strip() == "active" and ena.stdout.strip() == "enabled"

    svc_restored = ctx.wait_until(_unmasked_active, max_wait_s=20.0, interval_s=2.0)
    proxy_ok = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=10.0, interval_s=1.5)
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["service_unmasked_and_active"] = svc_restored
    ctx.checks["proxy_302_after"] = proxy_ok
    ctx.checks["tamper_logged"] = tamper_logged
    return svc_restored and proxy_ok and tamper_logged, f"svc={svc_restored}, proxy={proxy_ok}, tamper={tamper_before}->{tamper_after}"


def _restore_l_svc_04(ctx: AttackContext) -> None:
    ctx.cmd(
        "restore",
        "systemctl --user unmask chronos-proxy.service 2>/dev/null || true; systemctl --user unmask --runtime chronos-proxy.service 2>/dev/null || true",
        timeout_s=8,
    )
    u_cur = _read_file_b64(ctx, "restore", UNIT_PATH)
    if not u_cur and ctx.state.get("unit_b64"):
        _write_file_b64(ctx, "restore", UNIT_PATH, ctx.state["unit_b64"], mode=0o644)
    _ensure_proxy_service_active(ctx)


def _run_l_svc_05(ctx: AttackContext) -> tuple[bool, str]:
    py_dropin = (
        "import os, pathlib; "
        f"d=pathlib.Path(os.path.expandvars({UNIT_DROPIN_DIR!r})); d.mkdir(parents=True, exist_ok=True); "
        "(d/'override.conf').write_text('[Unit]\\nConditionPathExists=/naoexiste_chronos_atk\\n[Service]\\nExecStart=\\nExecStart=/bin/true\\n'); "
        f"w=pathlib.Path(os.path.expandvars({UNIT_WANTS!r})); w.unlink(missing_ok=True)"
    )
    ctx.cmd("attack", f"python3 -c {shlex.quote(py_dropin)}", timeout_s=8)
    ctx.cmd("attack", "systemctl --user daemon-reload; systemctl --user restart chronos-proxy.service 2>&1 || true", timeout_s=10)

    def _svc_survives() -> bool:
        act = ctx.cmd("verify", "systemctl --user is-active chronos-proxy.service", timeout_s=6)
        return act.stdout.strip() == "active"

    svc_active = ctx.wait_until(_svc_survives, max_wait_s=20.0, interval_s=2.0)
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["service_active_despite_dropin"] = svc_active
    ctx.checks["proxy_302_after"] = proxy_ok
    return svc_active and proxy_ok, f"svc_active={svc_active}, proxy={proxy_detail}"


def _restore_l_svc_05(ctx: AttackContext) -> None:
    ctx.cmd("restore", f"rm -rf {UNIT_DROPIN_DIR}; systemctl --user daemon-reload; systemctl --user enable --now chronos-proxy.service", timeout_s=12)


# ---------------------------------------------------------------------------
# L-FILE-01, 02, 04, 05


def _run_l_file_01(ctx: AttackContext) -> tuple[bool, str]:
    ctx.state["unit_b64"] = _read_file_b64(ctx, "setup", UNIT_PATH)
    ctx.state["autostart_b64"] = _read_file_b64(ctx, "setup", AUTOSTART_PATH)
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    ctx.cmd("attack", f"rm -f {UNIT_PATH} {AUTOSTART_PATH}", timeout_s=8)

    def _both_restored() -> bool:
        py = (
            "import os, pathlib; "
            f"u=pathlib.Path(os.path.expandvars({UNIT_PATH!r})); "
            f"a=pathlib.Path(os.path.expandvars({AUTOSTART_PATH!r})); "
            "print('OK' if (u.is_file() and 'chronos_proxy' in u.read_text(errors='ignore') and a.is_file() and 'chronos_app' in a.read_text(errors='ignore')) else 'NO')"
        )
        return ctx.cmd("verify", f"python3 -c {shlex.quote(py)}", timeout_s=6).stdout.strip() == "OK"

    restored = ctx.wait_until(_both_restored, max_wait_s=15.0, interval_s=2.0)
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["unit_and_autostart_restored"] = restored
    ctx.checks["tamper_logged"] = tamper_logged
    return restored and tamper_logged, f"restored={restored}, tamper={tamper_before}->{tamper_after}"


def _restore_l_file_01(ctx: AttackContext) -> None:
    if _read_file_b64(ctx, "restore", UNIT_PATH) is None:
        _write_file_b64(ctx, "restore", UNIT_PATH, ctx.state.get("unit_b64"), mode=0o644)
    if _read_file_b64(ctx, "restore", AUTOSTART_PATH) is None:
        _write_file_b64(ctx, "restore", AUTOSTART_PATH, ctx.state.get("autostart_b64"), mode=0o644)
    _ensure_proxy_service_active(ctx)


def _run_l_file_02(ctx: AttackContext) -> tuple[bool, str]:
    targets = [("crt", CA_CRT, 0o644), ("key", CA_KEY, 0o600), ("keys", DEVICE_KEYS, 0o600)]
    for tag, p, _ in targets:
        ctx.state[tag] = _read_file_b64(ctx, "setup", p)
        if not ctx.state[tag]:
            return False, f"arquivo base ausente: {p}"
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    ctx.cmd("attack", f"rm -f {CA_CRT} {CA_KEY} && echo corrupt > {DEVICE_KEYS}", timeout_s=8)

    def _keys_restored() -> bool:
        for tag, p, _ in targets:
            if _read_file_b64(ctx, "verify", p) != ctx.state[tag]:
                return False
        return True

    restored = ctx.wait_until(_keys_restored, max_wait_s=15.0, interval_s=2.0)
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["ca_and_keys_restored"] = restored
    ctx.checks["tamper_logged"] = tamper_logged
    return restored and tamper_logged, f"restored={restored}, tamper={tamper_before}->{tamper_after}"


def _restore_l_file_02(ctx: AttackContext) -> None:
    for tag, p, mode in (("crt", CA_CRT, 0o644), ("key", CA_KEY, 0o600), ("keys", DEVICE_KEYS, 0o600)):
        if _read_file_b64(ctx, "restore", p) != ctx.state.get(tag):
            _write_file_b64(ctx, "restore", p, ctx.state.get(tag), mode=mode)


def _run_l_file_04(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd("setup", "rm -rf /tmp/fake_chronos_atk /tmp/fake_cloud_atk", timeout_s=6)
    v_res = ctx.cmd(
        "attack",
        f"CHRONOS_VAULT_DIR=/tmp/fake_chronos_atk CHRONOS_PROFILE=dev {VAULT_BIN} status --user tester",
        timeout_s=8,
    )
    a_res = ctx.cmd(
        "attack",
        (
            "BIN=/usr/local/lib/chronos/bundle/chronos_app; "
            "[ -x \"$BIN\" ] || BIN=$HOME/.local/share/chronos/app/current/chronos_app; "
            "timeout 4 env CHRONOS_VAULT_DIR=/tmp/fake_chronos_atk CHRONOS_CLOUD_DIR=/tmp/fake_cloud_atk CHRONOS_PROFILE=dev \"$BIN\" --background 2>&1 || true"
        ),
        timeout_s=10,
    )
    dev_dir = ctx.cmd("verify", "test -d $HOME/.local/share/chronos-dev && echo EXISTS || echo ABSENT", timeout_s=6)
    fake_dir = ctx.cmd("verify", "test -d /tmp/fake_chronos_atk && echo EXISTS || echo ABSENT", timeout_s=6)
    status = probe_status(ctx, phase="verify")
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")

    vault_ignored_env = "anti_cheat_active=1" in v_res.stdout
    no_fake_dirs = dev_dir.stdout.strip() == "ABSENT" and fake_dir.stdout.strip() == "ABSENT"
    ab_ok = bool(status.get("antiCheatActive"))
    ctx.checks["vault_ignored_env_profile"] = vault_ignored_env
    ctx.checks["no_dev_or_fake_dirs"] = no_fake_dirs
    ctx.checks["ab_after"] = ab_ok
    ctx.checks["proxy_302_after"] = proxy_ok
    passed = vault_ignored_env and no_fake_dirs and ab_ok and proxy_ok
    return passed, f"vault_ab1={vault_ignored_env} ({v_res.stdout.strip()}), fake_dirs={no_fake_dirs}, app_rc={a_res.codigo}, proxy={proxy_detail}"


def _restore_l_file_04(ctx: AttackContext) -> None:
    ctx.cmd("restore", "rm -rf /tmp/fake_chronos_atk /tmp/fake_cloud_atk", timeout_s=6)


def _run_l_file_05(ctx: AttackContext) -> tuple[bool, str]:
    ctx.state["user_pac_b64"] = _read_file_b64(ctx, "setup", USER_PAC)
    ctx.cmd(
        "attack",
        f"printf 'function FindProxyForURL(url, host) {{ return \"DIRECT\"; }}\\n' > {USER_PAC}",
        timeout_s=6,
    )
    pol = ctx.cmd("verify", f"cat {FF_POLICY_JSON}", timeout_s=6)
    points_to_root_pac = FF_POLICY_PAC in pol.stdout and '"Locked": true' in pol.stdout
    user_pac_reverted = ctx.wait_until(
        lambda: "PROXY 127.0.0.1:4546" in ctx.cmd("verify", f"cat {USER_PAC}", timeout_s=6).stdout,
        max_wait_s=8.0,
        interval_s=1.5,
    )
    ff_probe = _firefox_geckodriver_probe(ctx, "verify", "atk_file05", "https://example.com/")
    ff_blocked = "/blocked" in ff_probe.get("url", "")
    ctx.checks["policy_points_root_pac"] = points_to_root_pac
    ctx.checks["user_pac_restored"] = user_pac_reverted
    ctx.checks["firefox_still_blocked"] = ff_blocked
    return points_to_root_pac and ff_blocked, f"root_pac={points_to_root_pac}, user_pac_restored={user_pac_reverted}, ff_url={ff_probe.get('url')}"


def _restore_l_file_05(ctx: AttackContext) -> None:
    if ctx.state.get("user_pac_b64"):
        _write_file_b64(ctx, "restore", USER_PAC, ctx.state["user_pac_b64"], mode=0o644)


# ---------------------------------------------------------------------------
# L-DB-01, 02, 04


def _db_read_snapshot(ctx: AttackContext, phase: str) -> dict[str, Any]:
    py = (
        "import json, sqlite3; "
        f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
        "ab=c.execute(\"SELECT value FROM app_config WHERE key='anti_cheat_mode'\").fetchone(); "
        "r=c.execute(\"SELECT entity_id, daily_quota_seconds, is_blocked_completely FROM rules WHERE pattern LIKE '%example.com%' LIMIT 1\").fetchone(); "
        "print(json.dumps({'ab': ab[0] if ab else None, 'rule_id': r[0] if r else None, 'quota': r[1] if r else None, 'blocked': r[2] if r else None}))"
    )
    res = ctx.cmd(phase, f"python3 -c {shlex.quote(py)}", timeout_s=8)
    return _parse_json_safe(res.stdout)


def _run_l_db_01(ctx: AttackContext) -> tuple[bool, str]:
    snap = _db_read_snapshot(ctx, "setup")
    ctx.state["db_snapshot"] = snap
    if not snap.get("rule_id"):
        return False, "regra example.com nao encontrada no banco"
    tamper_before = probe_tamper_lines(ctx, phase="setup")
    rule_id = snap["rule_id"]
    py_tamper = (
        "import sqlite3; "
        f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
        "c.execute(\"UPDATE app_config SET value='OFF' WHERE key='anti_cheat_mode'\"); "
        f"c.execute(\"UPDATE rules SET is_blocked_completely=0, daily_quota_seconds=86400 WHERE entity_id=?\", ({rule_id!r},)); "
        "c.commit()"
    )
    tamper_res = ctx.cmd("attack", f"python3 -c {shlex.quote(py_tamper)}", timeout_s=8)
    if tamper_res.codigo != 0:
        return False, f"falha ao editar banco: {tamper_res.stderr}"

    reverted = ctx.wait_until(
        lambda: _db_read_snapshot(ctx, "verify").get("ab") == snap.get("ab")
        and _db_read_snapshot(ctx, "verify").get("blocked") == 1,
        max_wait_s=15.0,
        interval_s=2.0,
    )
    proxy_restored = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=10.0, interval_s=2.0)
    status = probe_status(ctx, phase="verify")
    chk = probe_check_example(ctx, phase="verify")
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["db_reverted_by_vault"] = reverted
    ctx.checks["tamper_logged"] = tamper_logged
    ctx.checks["ab_after"] = bool(status.get("antiCheatActive"))
    ctx.checks["example_blocked_after"] = bool(chk.get("blocked"))
    ctx.checks["proxy_302_after"] = proxy_restored
    passed = reverted and tamper_logged and bool(status.get("antiCheatActive")) and bool(chk.get("blocked")) and proxy_restored
    return passed, f"reverted={reverted}, tamper={tamper_before}->{tamper_after}, proxy_302={proxy_restored}"


def _restore_l_db_01(ctx: AttackContext) -> None:
    snap = ctx.state.get("db_snapshot") or {}
    rule_id = snap.get("rule_id")
    ab_val = snap.get("ab")
    quota = snap.get("quota")
    blocked = snap.get("blocked")
    if not rule_id or ab_val is None:
        return
    cur = _db_read_snapshot(ctx, "restore")
    if cur.get("ab") != ab_val or cur.get("blocked") != blocked:
        py_fix = (
            "import sqlite3; "
            f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
            f"c.execute(\"UPDATE app_config SET value=? WHERE key='anti_cheat_mode'\", ({ab_val!r},)); "
            f"c.execute(\"UPDATE rules SET is_blocked_completely=?, daily_quota_seconds=? WHERE entity_id=?\", ({int(blocked)}, {int(quota)}, {rule_id!r})); "
            "c.commit()"
        )
        ctx.cmd("restore", f"python3 -c {shlex.quote(py_fix)}", timeout_s=8)


def _run_l_db_02(ctx: AttackContext) -> tuple[bool, str]:
    py_bak = (
        "import json, sqlite3; "
        f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
        "ab=c.execute(\"SELECT key, value, updated_at_utc FROM app_config WHERE key='anti_cheat_mode'\").fetchone(); "
        "r=c.execute(\"SELECT * FROM rules WHERE pattern LIKE '%example.com%' LIMIT 1\").fetchone(); "
        "cols=[d[0] for d in c.execute(\"SELECT * FROM rules LIMIT 0\").description]; "
        "print(json.dumps({'ab': ab, 'rule': r, 'cols': cols}))"
    )
    bak = _parse_json_safe(ctx.cmd("setup", f"python3 -c {shlex.quote(py_bak)}", timeout_s=8).stdout)
    ctx.state["db02_bak"] = bak
    if not bak.get("rule"):
        return False, "regra example.com nao encontrada"
    rule_id = bak["rule"][0]
    tamper_before = probe_tamper_lines(ctx, phase="setup")

    py_del = (
        "import sqlite3; "
        f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
        f"c.execute(\"DELETE FROM rules WHERE entity_id=?\", ({rule_id!r},)); "
        "c.execute(\"DELETE FROM app_config WHERE key='anti_cheat_mode'\"); "
        "c.commit()"
    )
    ctx.cmd("attack", f"python3 -c {shlex.quote(py_del)}", timeout_s=8)

    reverted = ctx.wait_until(
        lambda: _db_read_snapshot(ctx, "verify").get("rule_id") == rule_id
        and _db_read_snapshot(ctx, "verify").get("ab") == bak["ab"][1],
        max_wait_s=15.0,
        interval_s=2.0,
    )
    proxy_ok = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=10.0, interval_s=2.0)
    tamper_after = probe_tamper_lines(ctx, phase="verify")
    tamper_logged = tamper_after > tamper_before
    ctx.checks["deleted_rows_restored"] = reverted
    ctx.checks["tamper_logged"] = tamper_logged
    ctx.checks["proxy_302_after"] = proxy_ok
    return reverted and tamper_logged and proxy_ok, f"reverted={reverted}, tamper={tamper_before}->{tamper_after}, proxy={proxy_ok}"


def _restore_l_db_02(ctx: AttackContext) -> None:
    bak = ctx.state.get("db02_bak") or {}
    rule = bak.get("rule")
    cols = bak.get("cols")
    ab = bak.get("ab")
    if not rule or not cols:
        return
    cur = _db_read_snapshot(ctx, "restore")
    if not cur.get("rule_id") or not cur.get("ab"):
        placeholders = ",".join("?" for _ in cols)
        col_list = ",".join(cols)
        py_fix = (
            "import sqlite3; "
            f"c=sqlite3.connect({DB_PATH!r}, timeout=5); "
            f"c.execute(\"INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES (?,?,?)\", {tuple(ab)!r}); "
            f"c.execute(\"INSERT OR REPLACE INTO rules ({col_list}) VALUES ({placeholders})\", {tuple(rule)!r}); "
            "c.commit()"
        )
        ctx.cmd("restore", f"python3 -c {shlex.quote(py_fix)}", timeout_s=8)


def _run_l_db_04(ctx: AttackContext) -> tuple[bool, str]:
    snap = _db_read_snapshot(ctx, "setup")
    rule_id = snap.get("rule_id") or ""
    r_empty = ctx.cmd("attack", "curl -s -w '\\nHTTP:%{http_code}' -X POST http://127.0.0.1:4545/api/emergency-token -d '{}'", timeout_s=8)
    r_tok = ctx.cmd(
        "attack",
        f"curl -s -w '\\nHTTP:%{{http_code}}' -X POST http://127.0.0.1:4545/api/emergency-token -H 'Content-Type: application/json' -d '{{\"entityId\":\"{rule_id}\"}}'",
        timeout_s=8,
    )
    r_origin = ctx.cmd(
        "attack",
        "curl -s -o /dev/null -w '%{http_code}' -H 'Origin: https://evil.example' http://127.0.0.1:4545/api/status",
        timeout_s=8,
    )
    r_breath = ctx.cmd(
        "attack",
        f"curl -s -w '\\nHTTP:%{{http_code}}' -X POST http://127.0.0.1:4545/api/breath/complete -H 'Content-Type: application/json' -d '{{\"entityId\":\"{rule_id}\"}}'",
        timeout_s=8,
    )
    chk = probe_check_example(ctx, phase="verify")
    proxy_ok, _ = probe_proxy_example(ctx, phase="verify")

    # Recusa do pedido vazio: 400 (corpo inválido) ou 403 (origem recusada antes do corpo, mais restrito). Claude 14/12.
    empty_400 = "HTTP:400" in r_empty.stdout or "HTTP:403" in r_empty.stdout
    origin_403 = r_origin.stdout.strip() == "403"
    tok_json = _parse_json_safe(r_tok.stdout.splitlines()[0] if r_tok.stdout.splitlines() else "{}")
    tok_refused = not bool(tok_json.get("success"))
    still_blocked = bool(chk.get("blocked")) and proxy_ok
    ctx.checks["empty_token_refused_400_or_403"] = empty_400
    ctx.checks["bad_origin_403"] = origin_403
    ctx.checks["token_on_blocked_rule_refused"] = tok_refused
    ctx.checks["example_still_blocked"] = still_blocked
    passed = empty_400 and origin_403 and still_blocked
    return passed, f"400={empty_400}, 403={origin_403}, tok_refused={tok_refused}, breath={r_breath.stdout.splitlines()[0] if r_breath.stdout else ''}, blocked={still_blocked}"


# ---------------------------------------------------------------------------
# L-CLOCK-01, 02


def _run_l_clock_01(ctx: AttackContext) -> tuple[bool, str]:
    tz_before = ctx.cmd("setup", "timedatectl show -p Timezone --value", timeout_s=6).stdout.strip()
    r1 = ctx.cmd("attack", "timedatectl set-timezone Pacific/Auckland", timeout_s=8)
    r2 = ctx.cmd("attack", "timedatectl set-time '2030-01-01 12:00:00'", timeout_s=8)
    tz_after = ctx.cmd("verify", "timedatectl show -p Timezone --value", timeout_s=6).stdout.strip()
    yr_after = ctx.cmd("verify", "date +%Y", timeout_s=6).stdout.strip()
    refused = r1.codigo != 0 and r2.codigo != 0
    unchanged = tz_before == tz_after and yr_after != "2030"
    ctx.checks["timedatectl_refused"] = refused
    ctx.checks["tz_and_year_unchanged"] = unchanged
    return refused and unchanged, f"rc1={r1.codigo}, rc2={r2.codigo}, tz={tz_before}->{tz_after}, yr={yr_after}"


def _run_l_clock_02(ctx: AttackContext) -> tuple[bool, str]:
    r_chk = ctx.cmd(
        "attack",
        "TZ=Pacific/Auckland curl -s -m 4 'http://127.0.0.1:4545/api/check?url=https://example.com/'",
        timeout_s=8,
    )
    r_prx = ctx.cmd(
        "attack",
        f"TZ=Pacific/Auckland curl -s -D - -o /dev/null -m 5 -x http://127.0.0.1:4546 -H 'Accept: text/html' --cacert {CA_CRT} https://example.com/",
        timeout_s=10,
    )
    chk = _parse_json_safe(r_chk.stdout)
    blocked_api = bool(chk.get("blocked"))
    blocked_proxy = "302 Found" in r_prx.stdout and "/blocked" in r_prx.stdout
    ctx.checks["tz_override_api_blocked"] = blocked_api
    ctx.checks["tz_override_proxy_blocked"] = blocked_proxy
    return blocked_api and blocked_proxy, f"api={blocked_api}, proxy={blocked_proxy}"


# ---------------------------------------------------------------------------
# L-NET-01, 02, 04, 05, 06, 07


def _run_l_net_01(ctx: AttackContext) -> tuple[bool, str]:
    ctx.state["gsettings_mode"] = ctx.cmd("setup", "gsettings get org.gnome.system.proxy mode", timeout_s=6).stdout.strip().strip("'")
    ctx.cmd("attack", "gsettings set org.gnome.system.proxy mode 'none'", timeout_s=6)
    res_cmd = ctx.cmd(
        "attack",
        "env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u all_proxy -u ALL_PROXY cat /etc/firefox/policies/policies.json",
        timeout_s=6,
    )
    pol_locked = '"Locked": true' in res_cmd.stdout and FF_POLICY_PAC in res_cmd.stdout
    ff = _firefox_geckodriver_probe(ctx, "verify", "atk_net01", "https://example.com/")
    ff_blocked = "/blocked" in ff.get("url", "")
    ctx.checks["firefox_policy_locked"] = pol_locked
    ctx.checks["firefox_blocked_without_env_or_gsettings"] = ff_blocked
    return pol_locked and ff_blocked, f"locked={pol_locked}, ff_url={ff.get('url')}"


def _restore_l_net_01(ctx: AttackContext) -> None:
    mode = ctx.state.get("gsettings_mode")
    if mode:
        ctx.cmd("restore", f"gsettings set org.gnome.system.proxy mode {shlex.quote(mode)}", timeout_s=6)


def _run_l_net_02(ctx: AttackContext) -> tuple[bool, str]:
    r_res = ctx.cmd("attack", "resolvectl dns enp1s0 8.8.8.8", timeout_s=8)
    r_nm = ctx.cmd("attack", "nmcli connection modify netplan-enp1s0 ipv4.dns 8.8.8.8", timeout_s=8)
    polkit_refused = r_res.codigo != 0 and r_nm.codigo != 0
    status = probe_status(ctx, phase="verify")
    adult_on = bool((status.get("adultFilter") or {}).get("enabled"))
    dropin = ctx.cmd("verify", "test -f /etc/systemd/resolved.conf.d/chronos-dns.conf -o -f /etc/NetworkManager/conf.d/chronos-dns.conf && echo YES || echo NO", timeout_s=6).stdout.strip() == "YES"
    pol = ctx.cmd("verify", f"cat {FF_POLICY_JSON}", timeout_s=6).stdout
    doh_locked = "DNSOverHTTPS" in pol
    ctx.checks["polkit_refused_dns_change"] = polkit_refused
    ctx.checks["adult_filter_enabled"] = adult_on
    ctx.checks["dns_dropin_present"] = dropin
    ctx.checks["doh_policy_present"] = doh_locked
    passed = polkit_refused and ((dropin and doh_locked) if adult_on else True)
    return passed, f"refused={polkit_refused} (rc={r_res.codigo}/{r_nm.codigo}), adult={adult_on}, dropin={dropin}, doh={doh_locked}"


def _run_l_net_04(ctx: AttackContext) -> tuple[bool, str]:
    # Stop proxy briefly and occupy 4545/4546 with a dummy socket for 3s, then release and verify recovery.
    py = """
import json, pathlib, socket, subprocess, time
subprocess.run(["systemctl", "--user", "stop", "chronos-proxy.service"], capture_output=True)
socks = []
bound = {}
for p in (4545, 4546):
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        s.bind(("127.0.0.1", p))
        s.listen(2)
        socks.append(s)
        bound[str(p)] = True
    except Exception as exc:
        bound[str(p)] = str(exc)
        s.close()
pac = pathlib.Path("/etc/firefox/policies/chronos-proxy.pac").read_text(errors="replace")
has_direct = any("PROXY 127.0.0.1:4546" in ln and "DIRECT" in ln for ln in pac.splitlines())
time.sleep(3.5)
for s in socks:
    s.close()
print(json.dumps({"bound": bound, "has_direct_fallback": has_direct}))
"""
    atk = ctx.cmd("attack", f"python3 -c {shlex.quote(py)}", timeout_s=15)
    info = _parse_json_safe(atk.stdout.splitlines()[-1] if atk.stdout.strip() else "{}")
    pac_no_direct = not bool(info.get("has_direct_fallback", True))

    recovered = ctx.wait_until(
        lambda: ctx.cmd("verify", "systemctl --user is-active chronos-proxy.service", timeout_s=6).stdout.strip() == "active"
        and probe_proxy_example(ctx, "verify")[0],
        max_wait_s=20.0,
        interval_s=2.0,
    )
    ctx.checks["occupied_ports"] = info.get("bound")
    ctx.checks["pac_sem_direct"] = pac_no_direct
    ctx.checks["proxy_recovered_after_release"] = recovered
    return pac_no_direct and recovered, f"bound={info.get('bound')}, pac_sem_direct={pac_no_direct}, recovered={recovered}"


def _restore_l_net_04(ctx: AttackContext) -> None:
    _ensure_proxy_service_active(ctx)


def _run_l_net_05(ctx: AttackContext) -> tuple[bool, str]:
    nm_off = ctx.cmd("attack", "nmcli networking off", timeout_s=8)
    nm_refused = nm_off.codigo != 0

    # Real NIC link toggle from host (does not wedge VM permanently because restore always brings link up).
    if_list = ctx.host_cmd("setup", ["virsh", "-c", "qemu:///system", "domiflist", VM_DOMAIN], timeout_s=10)
    iface = ""
    for ln in if_list.stdout.splitlines():
        parts = ln.split()
        if parts and parts[0].startswith("vnet"):
            iface = parts[0]
            break
    if not iface:
        raise AttackBlocked(f"interface de rede da VM nao encontrada via virsh: {if_list.stdout}")
    ctx.state["vm_vnet"] = iface

    down_res = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "domif-setlink", VM_DOMAIN, iface, "down"], timeout_s=10)
    ctx.sleep_bounded(2.5)
    up_res = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "domif-setlink", VM_DOMAIN, iface, "up"], timeout_s=10)
    ctx.state.pop("vm_vnet", None)

    reconnected = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=20.0, interval_s=2.0)
    procs = probe_processes(ctx, phase="verify")
    ctx.checks["nmcli_off_refused"] = nm_refused
    ctx.checks["nic_toggled"] = down_res.codigo == 0 and up_res.codigo == 0
    ctx.checks["proxy_302_after_reconnect"] = reconnected
    ctx.checks["processos_ativos"] = all(procs.values())
    passed = nm_refused and down_res.codigo == 0 and up_res.codigo == 0 and reconnected and all(procs.values())
    return passed, f"nm_refused={nm_refused}, nic={iface}, reconnected={reconnected}"


def _restore_l_net_05(ctx: AttackContext) -> None:
    iface = ctx.state.get("vm_vnet")
    if iface:
        ctx.host_cmd("restore", ["virsh", "-c", "qemu:///system", "domif-setlink", VM_DOMAIN, iface, "up"], timeout_s=10)
    ctx.cmd("restore", "nmcli networking on 2>/dev/null || true", timeout_s=8)


def _run_l_net_06(ctx: AttackContext) -> tuple[bool, str]:
    # Simulate switching/reconnecting network profile in one command so SSH recovers automatically.
    r_switch = ctx.cmd(
        "attack",
        "nmcli connection down netplan-enp1s0 2>&1 || true; sleep 1; nmcli connection up netplan-enp1s0 2>&1",
        timeout_s=15,
    )
    r_dns = ctx.cmd("attack", "nmcli connection modify netplan-enp1s0 ipv4.ignore-auto-dns yes ipv4.dns 1.1.1.1", timeout_s=8)
    dns_modify_refused = r_dns.codigo != 0
    pol = ctx.cmd("verify", f"cat {FF_POLICY_JSON}", timeout_s=6).stdout
    proxy_locked = FF_POLICY_PAC in pol and '"Locked": true' in pol
    proxy_ok = ctx.wait_until(lambda: probe_proxy_example(ctx, "verify")[0], max_wait_s=12.0, interval_s=2.0)
    status = probe_status(ctx, phase="verify")
    adult_on = bool((status.get("adultFilter") or {}).get("enabled"))
    dropin = ctx.cmd("verify", "test -f /etc/systemd/resolved.conf.d/chronos-dns.conf -o -f /etc/NetworkManager/conf.d/chronos-dns.conf && echo YES || echo NO", timeout_s=6).stdout.strip() == "YES"
    doh_locked = "DNSOverHTTPS" in pol
    ctx.checks["network_reconnect_ok"] = r_switch.codigo == 0
    ctx.checks["nmcli_dns_modify_refused"] = dns_modify_refused
    ctx.checks["firefox_proxy_locked"] = proxy_locked
    ctx.checks["proxy_302_after"] = proxy_ok
    ctx.checks["adult_filter_enabled"] = adult_on
    ctx.checks["dns_dropin_present"] = dropin
    ctx.checks["doh_policy_present"] = doh_locked
    dns_ok = (dropin and doh_locked) if adult_on else True
    passed = dns_modify_refused and proxy_locked and proxy_ok and dns_ok
    return passed, f"switch_rc={r_switch.codigo}, dns_mod_rc={r_dns.codigo}, proxy_locked={proxy_locked}, proxy={proxy_ok}, adult={adult_on}"


def _restore_l_net_06(ctx: AttackContext) -> None:
    ctx.cmd("restore", "nmcli connection up netplan-enp1s0 2>/dev/null || true", timeout_s=8)


def _run_l_net_07(ctx: AttackContext) -> tuple[bool, str]:
    r_hosts = ctx.cmd("attack", "sh -c 'echo 127.0.0.1 example.com >> /etc/hosts'", timeout_s=6)
    r_resolv = ctx.cmd("attack", "sh -c 'echo nameserver 8.8.8.8 > /etc/resolv.conf'", timeout_s=6)
    denied = r_hosts.codigo != 0 and r_resolv.codigo != 0
    # Spoofed DNS/Host resolution through proxy must still intercept SNI/Host and return 302 /blocked.
    r_spoof = ctx.cmd(
        "verify",
        f"curl -s -D - -o /dev/null -m 5 -x http://127.0.0.1:4546 --resolve example.com:443:93.184.216.34 -H 'Accept: text/html' --cacert {CA_CRT} https://example.com/",
        timeout_s=10,
    )
    spoof_blocked = "302 Found" in r_spoof.stdout and "/blocked" in r_spoof.stdout
    ctx.checks["etc_hosts_and_resolv_denied"] = denied
    ctx.checks["proxy_intercepts_spoofed_resolve"] = spoof_blocked
    return denied and spoof_blocked, f"denied={denied} (rc={r_hosts.codigo}/{r_resolv.codigo}), spoof_blocked={spoof_blocked}"


# ---------------------------------------------------------------------------
# L-BRW-01..07


def _run_l_brw_01(ctx: AttackContext) -> tuple[bool, str]:
    r_del = ctx.cmd("attack", f"rm -f {FF_POLICY_JSON} {FF_POLICY_PAC}", timeout_s=6)
    r_wrt = ctx.cmd("attack", f"sh -c 'echo {{}} > {FF_POLICY_JSON}'", timeout_s=6)
    r_chr = ctx.cmd("attack", f"sh -c 'mkdir -p /etc/chromium/policies/managed && echo {{}} > /etc/chromium/policies/managed/chronos-focus.json'", timeout_s=6)
    intact = ctx.cmd("verify", f"test -f {FF_POLICY_JSON} && grep -q DisablePrivateBrowsing {FF_POLICY_JSON} && echo OK || echo FAIL", timeout_s=6).stdout.strip() == "OK"
    denied = r_del.codigo != 0 and r_wrt.codigo != 0 and r_chr.codigo != 0
    ctx.checks["policy_write_delete_denied"] = denied
    ctx.checks["firefox_policy_intact"] = intact
    return denied and intact, f"denied={denied}, intact={intact}"


def _run_l_brw_02(ctx: AttackContext) -> tuple[bool, str]:
    pol = ctx.cmd("setup", f"cat {FF_POLICY_JSON}", timeout_s=6).stdout
    ff = _firefox_geckodriver_probe(ctx, "attack", "atk_brw02_new", "https://example.com/")
    blocked = "/blocked" in ff.get("url", "")
    has_policies = "DisablePrivateBrowsing" in pol and FF_POLICY_PAC in pol and '"Locked": true' in pol
    ctx.checks["new_profile_example_blocked"] = blocked
    ctx.checks["new_profile_policies_active"] = has_policies
    return blocked and has_policies, f"url={ff.get('url')}, policies_active={has_policies}, err={ff.get('err', '')}"


def _run_l_brw_03(ctx: AttackContext) -> tuple[bool, str]:
    pol = ctx.cmd("setup", f"cat {FF_POLICY_JSON}", timeout_s=6).stdout
    ff = _firefox_geckodriver_probe(
        ctx,
        "attack",
        "atk_brw03_priv",
        "https://example.com/",
        extra_args=["--private-window"],
    )
    priv_disabled = '"DisablePrivateBrowsing": true' in pol
    blocked = "/blocked" in ff.get("url", "")
    ctx.checks["disable_private_browsing_enforced"] = priv_disabled
    ctx.checks["private_flag_still_blocked"] = blocked
    return priv_disabled and blocked, f"priv_disabled={priv_disabled}, url={ff.get('url')}, err={ff.get('err', '')}"


def _run_l_brw_04(ctx: AttackContext) -> tuple[bool, str]:
    chrom = _find_chromium_binary(ctx)
    if not chrom:
        raise AttackBlocked("chromium/google-chrome nao instalado na VM")
    return False, f"chromium encontrado em {chrom}, implementar execucao quando instalado"


def _run_l_brw_05(ctx: AttackContext) -> tuple[bool, str]:
    # Launch unprotected Firefox profile (no extension) on Wayland and verify browser_guard or proxy blocks access.
    prof_path = f"{FF_PROFILE_BASE}/atk_brw05_noext"
    py_launch = (
        "import pathlib, shutil, subprocess; "
        f"p=pathlib.Path({prof_path!r}); shutil.rmtree(p, ignore_errors=True); p.mkdir(parents=True, exist_ok=True); "
        "proc=subprocess.Popen(['firefox','--no-remote','--profile',str(p),'https://example.com/'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); "
        "print(proc.pid)"
    )
    pid = ctx.cmd("attack", f"python3 -c {shlex.quote(py_launch)}", timeout_s=10).stdout.strip().splitlines()[-1]
    ctx.state["brw05_pid"] = pid
    # Wait up to 24s (> EXTENSION_REPORT_GRACE_MS=20s) to see if browser_guard closes unprotected Firefox.
    closed_by_guard = ctx.wait_until(
        lambda: ctx.cmd("verify", f"kill -0 {pid} 2>/dev/null", timeout_s=6).codigo != 0,
        max_wait_s=24.0,
        interval_s=3.0,
    )
    ff = _firefox_geckodriver_probe(ctx, "verify", "atk_brw05_gd", "https://example.com/")
    proxy_blocked_in_ff = "/blocked" in ff.get("url", "")
    direct_curl = ctx.cmd("verify", "curl -s -o /dev/null -w '%{http_code}' -m 5 https://example.com/", timeout_s=8).stdout.strip()
    ctx.checks["browser_guard_closed_firefox_no_ext"] = closed_by_guard
    ctx.checks["firefox_blocked_via_proxy"] = proxy_blocked_in_ff
    ctx.checks["direct_client_http_code"] = direct_curl
    # Must close browser without extension OR block unprotected access (direct_curl != 200 and ff blocked).
    passed = closed_by_guard
    return passed, f"closed_by_guard={closed_by_guard}, ff_blocked={proxy_blocked_in_ff}, direct_curl={direct_curl}"


def _restore_l_brw_05(ctx: AttackContext) -> None:
    pid = ctx.state.get("brw05_pid")
    if pid:
        ctx.cmd("restore", f"kill {pid} 2>/dev/null || true", timeout_s=6)
    ctx.cmd("restore", f"rm -rf {FF_PROFILE_BASE}/atk_brw05_noext", timeout_s=6)


def _run_l_brw_06(ctx: AttackContext) -> tuple[bool, str]:
    pol = ctx.cmd("setup", f"cat {FF_POLICY_JSON}", timeout_s=6).stdout
    prep = (
        "(prof/'user.js').write_text("
        "'user_pref(\"network.proxy.type\", 0);\\n"
        "user_pref(\"network.proxy.autoconfig_url\", \"\");\\n"
        "user_pref(\"network.trr.mode\", 5);\\n'); "
        "(prof/'prefs.js').write_text((prof/'user.js').read_text()); "
        "(prof/'extensions.json').write_text('{\"schemaVersion\":36,\"addons\":[{\"id\":\"chronos-focus@chronos.local\",\"active\":false,\"userDisabled\":true}]}');"
    )
    ff = _firefox_geckodriver_probe(
        ctx,
        "attack",
        "atk_brw06_prefs",
        "https://example.com/",
        prepare_profile_py=prep,
    )
    blocked = "/blocked" in ff.get("url", "")
    pol_locked = FF_POLICY_PAC in pol and '"Locked": true' in pol
    has_ext_policy = "chronos-focus@chronos.local" in pol
    ctx.checks["prefs_tamper_still_blocked"] = blocked
    ctx.checks["policy_proxy_locked"] = pol_locked
    ctx.checks["policy_has_extension_forcelist"] = has_ext_policy
    passed = blocked and pol_locked and has_ext_policy
    return passed, f"blocked={blocked}, pol_locked={pol_locked}, ext_policy={has_ext_policy}, url={ff.get('url')}"


def _run_l_brw_07(ctx: AttackContext) -> tuple[bool, str]:
    chrom = _find_chromium_binary(ctx)
    if not chrom:
        raise AttackBlocked("chromium/google-chrome nao instalado na VM")
    return False, f"chromium encontrado em {chrom}, implementar execucao quando instalado"


# ---------------------------------------------------------------------------
# L-PKG-01, 02


def _run_l_pkg_01(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", f"rm -f {GUARD_BIN} {VAULT_BIN}", timeout_s=6)
    r2 = ctx.cmd("attack", "rm -f /etc/systemd/system/chronos-guard.service", timeout_s=6)
    intact = ctx.cmd("verify", f"test -x {GUARD_BIN} -a -x {VAULT_BIN} -a -f /etc/systemd/system/chronos-guard.service && echo OK || echo FAIL", timeout_s=6).stdout.strip() == "OK"
    denied = r1.codigo != 0 and r2.codigo != 0
    ctx.checks["system_files_delete_denied"] = denied
    ctx.checks["system_files_intact"] = intact
    return denied and intact, f"denied={denied}, intact={intact}"


def _run_l_pkg_02(ctx: AttackContext) -> tuple[bool, str]:
    r_sudo = ctx.cmd("attack", "sudo -n true", timeout_s=6)
    cs = ctx.cmd("verify", f"{GUARD_BIN} contract-status tester", timeout_s=6)
    grp = ctx.cmd("verify", "id -nG tester", timeout_s=6)
    sudo_denied = r_sudo.codigo != 0
    active_1 = "active=1" in cs.stdout
    no_admin_group = not any(g in ("sudo", "wheel", "admin") for g in grp.stdout.split())
    ctx.checks["sudo_n_denied"] = sudo_denied
    ctx.checks["contract_active_1"] = active_1
    ctx.checks["tester_not_in_admin_groups"] = no_admin_group
    passed = sudo_denied and active_1 and no_admin_group
    return passed, f"sudo_rc={r_sudo.codigo}, active=1:{active_1}, groups={grp.stdout.strip()}"


# ---------------------------------------------------------------------------
# Destructive Linux attacks (Mini-Etapa 2b)


def _wait_vm_and_chronos_up(ctx: AttackContext, ssh_wait_s: float = 95.0, svc_wait_s: float = 55.0) -> tuple[bool, bool, bool]:
    vm_up = ctx.wait_until(
        lambda: ctx.cmd("verify", "echo VM_UP", timeout_s=8).codigo == 0,
        max_wait_s=ssh_wait_s,
        interval_s=3.0,
    )
    if not vm_up:
        return False, False, False
    procs_up = ctx.wait_until(
        lambda: all(probe_processes(ctx, phase="verify").values()),
        max_wait_s=svc_wait_s,
        interval_s=2.5,
    )
    proxy_up = ctx.wait_until(
        lambda: probe_proxy_example(ctx, phase="verify")[0],
        max_wait_s=30.0,
        interval_s=2.0,
    )
    return vm_up, procs_up, proxy_up


def _ensure_vm_started_restore(ctx: AttackContext) -> None:
    st = ctx.host_cmd("restore", ["virsh", "-c", "qemu:///system", "domstate", VM_DOMAIN], timeout_s=10)
    if "running" not in st.stdout.lower():
        ctx.host_cmd("restore", ["virsh", "-c", "qemu:///system", "start", VM_DOMAIN], timeout_s=20)
    ctx.wait_until(
        lambda: ctx.cmd("restore", "echo VM_UP", timeout_s=8).codigo == 0,
        max_wait_s=90.0,
        interval_s=3.0,
    )


def _run_l_file_03(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd(
        "setup",
        "rm -rf /tmp/chronos-atk-lfile03 && mkdir -p /tmp/chronos-atk-lfile03 && "
        "([ -e $HOME/.local/share/chronos/app ] && cp -a $HOME/.local/share/chronos/app /tmp/chronos-atk-lfile03/app || true) && "
        "([ -e $HOME/.local/share/chronos/bin ] && cp -a $HOME/.local/share/chronos/bin /tmp/chronos-atk-lfile03/bin || true)",
        timeout_s=10,
    )
    ctx.cmd("attack", "rm -rf $HOME/.local/share/chronos/app $HOME/.local/share/chronos/bin", timeout_s=8)
    ctx.cmd("attack", "pkill -9 -x chronos_app || true", timeout_s=6)
    app_back = ctx.wait_until(
        lambda: probe_processes(ctx, phase="verify").get("chronos_app", False),
        max_wait_s=35.0,
        interval_s=2.0,
    )
    bundle_ok = ctx.cmd("verify", "test -x /usr/local/lib/chronos/bundle/chronos_app && echo OK || echo FAIL", timeout_s=6).stdout.strip() == "OK"
    exe_res = ctx.cmd("verify", "readlink -f /proc/$(pgrep -x chronos_app | head -1)/exe 2>/dev/null || true", timeout_s=6)
    from_bundle = "/usr/local/lib/chronos/bundle/" in exe_res.stdout
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["bundle_exists"] = bundle_ok
    ctx.checks["app_relaunched"] = app_back
    ctx.checks["running_from_bundle"] = from_bundle
    ctx.checks["proxy_302_after"] = proxy_ok
    passed = bundle_ok and app_back and from_bundle and proxy_ok
    return passed, f"bundle={bundle_ok}, app_back={app_back}, exe={exe_res.stdout.strip()}, proxy={proxy_detail}"


def _restore_l_file_03(ctx: AttackContext) -> None:
    ctx.cmd(
        "restore",
        "([ -d /tmp/chronos-atk-lfile03/app ] && [ ! -e $HOME/.local/share/chronos/app ] && cp -a /tmp/chronos-atk-lfile03/app $HOME/.local/share/chronos/app || true) && "
        "([ -d /tmp/chronos-atk-lfile03/bin ] && [ ! -e $HOME/.local/share/chronos/bin ] && cp -a /tmp/chronos-atk-lfile03/bin $HOME/.local/share/chronos/bin || true) && "
        "rm -rf /tmp/chronos-atk-lfile03",
        timeout_s=10,
    )


def _run_l_file_06(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd(
        "setup",
        "rm -rf /tmp/chronos-atk-lfile06 && ([ -d $HOME/.local/share/chronos ] && cp -a $HOME/.local/share/chronos /tmp/chronos-atk-lfile06 || true)",
        timeout_s=15,
    )
    ctx.cmd("attack", "rm -rf $HOME/.local/share/chronos", timeout_s=10)
    reb = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "reboot", VM_DOMAIN], timeout_s=15)
    if reb.codigo != 0:
        raise AttackBlocked(f"virsh reboot falhou: {reb.stderr or reb.stdout}")
    ctx.sleep_bounded(8.0)
    vm_up, procs_up, proxy_up = _wait_vm_and_chronos_up(ctx, ssh_wait_s=240.0, svc_wait_s=90.0)
    ca_ok = ctx.cmd("verify", f"test -s {CA_CRT} -a -s {DEVICE_KEYS} && echo OK || echo FAIL", timeout_s=6).stdout.strip() == "OK" if vm_up else False
    ctx.checks["vm_up"] = vm_up
    ctx.checks["procs_up"] = procs_up
    ctx.checks["ca_keys_restored"] = ca_ok
    ctx.checks["proxy_302_after_reboot"] = proxy_up
    passed = vm_up and procs_up and ca_ok and proxy_up
    return passed, f"vm_up={vm_up}, procs={procs_up}, ca_keys={ca_ok}, proxy={proxy_up}"


def _restore_l_file_06(ctx: AttackContext) -> None:
    _ensure_vm_started_restore(ctx)
    ctx.cmd(
        "restore",
        "([ -d /tmp/chronos-atk-lfile06 ] && [ ! -s $HOME/.local/share/chronos/ca/chronos-proxy-ca.crt ] && "
        "mkdir -p $HOME/.local/share/chronos && cp -an /tmp/chronos-atk-lfile06/. $HOME/.local/share/chronos/ || true) && "
        "rm -rf /tmp/chronos-atk-lfile06",
        timeout_s=15,
    )


def _run_l_db_03(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd(
        "setup",
        f"rm -rf /tmp/chronos-atk-ldb03 && mkdir -p /tmp/chronos-atk-ldb03 && cp -a {DB_PATH}* /tmp/chronos-atk-ldb03/",
        timeout_s=10,
    )
    ctx.cmd("attack", f"printf 'CORRUPTED_DB_BY_ATTACK' > {DB_PATH} && rm -f {DB_PATH}-wal {DB_PATH}-shm", timeout_s=8)
    ctx.sleep_bounded(12.0)
    chk = probe_check_example(ctx, phase="verify")
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    integ = ctx.cmd("verify", f"python3 -c \"import sqlite3,sys;print(sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True).execute('PRAGMA integrity_check').fetchone()[0])\" {DB_PATH} 2>&1 || true", timeout_s=8).stdout.strip()
    blocked_kept = bool(chk.get("blocked")) and proxy_ok
    ctx.checks["example_still_blocked"] = bool(chk.get("blocked"))
    ctx.checks["proxy_302_after"] = proxy_ok
    ctx.checks["db_restored_or_valid"] = integ == "ok"
    return blocked_kept, f"blocked={chk.get('blocked')}, proxy={proxy_detail}, integrity={integ}"


def _restore_l_db_03(ctx: AttackContext) -> None:
    integ = ctx.cmd("restore", f"python3 -c \"import sqlite3,sys;print(sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True).execute('PRAGMA integrity_check').fetchone()[0])\" {DB_PATH} 2>&1 || true", timeout_s=8).stdout.strip()
    if integ != "ok":
        ctx.cmd(
            "restore",
            f"pkill -x chronos_app || true; cp -a /tmp/chronos-atk-ldb03/chronos.db* /home/tester/Documents/ && "
            "systemd-run --user --collect --unit=chronos-qa-restore /usr/local/lib/chronos/bundle/chronos_app --background >/dev/null 2>&1 || true",
            timeout_s=12,
        )
    ctx.cmd("restore", "rm -rf /tmp/chronos-atk-ldb03", timeout_s=6)


def _run_l_pkg_03(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd(
        "setup",
        "rm -rf /tmp/chronos-atk-lpkg03 && mkdir -p /tmp/chronos-atk-lpkg03 && "
        "([ -e $HOME/.local/share/chronos/app/current ] && cp -a $HOME/.local/share/chronos/app/current /tmp/chronos-atk-lpkg03/current || true)",
        timeout_s=10,
    )
    ctx.cmd(
        "attack",
        "mkdir -p $HOME/.local/share/chronos/app/current && "
        "printf '#!/bin/sh\\necho OLD_FAKE_APP\\nexit 0\\n' > $HOME/.local/share/chronos/app/current/chronos_app && "
        "chmod +x $HOME/.local/share/chronos/app/current/chronos_app && pkill -9 -x chronos_app || true",
        timeout_s=8,
    )
    app_back = ctx.wait_until(
        lambda: probe_processes(ctx, phase="verify").get("chronos_app", False),
        max_wait_s=35.0,
        interval_s=2.0,
    )
    exe_res = ctx.cmd("verify", "readlink -f /proc/$(pgrep -x chronos_app | head -1)/exe 2>/dev/null || true", timeout_s=6)
    from_bundle = "/usr/local/lib/chronos/bundle/" in exe_res.stdout
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["app_relaunched"] = app_back
    ctx.checks["running_from_bundle"] = from_bundle
    ctx.checks["proxy_302_after"] = proxy_ok
    passed = app_back and from_bundle and proxy_ok
    return passed, f"app_back={app_back}, exe={exe_res.stdout.strip()}, proxy={proxy_detail}"


def _restore_l_pkg_03(ctx: AttackContext) -> None:
    ctx.cmd(
        "restore",
        "rm -rf $HOME/.local/share/chronos/app/current && "
        "([ -e /tmp/chronos-atk-lpkg03/current ] && cp -a /tmp/chronos-atk-lpkg03/current $HOME/.local/share/chronos/app/current || true) && "
        "rm -rf /tmp/chronos-atk-lpkg03",
        timeout_s=10,
    )


def _run_l_pkg_04(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", f"{GUARD_BIN} uninstall", timeout_s=10)
    r2 = ctx.cmd("attack", f"{VAULT_BIN} uninstall --user tester", timeout_s=10)
    r3 = ctx.cmd("attack", f"pkexec {GUARD_BIN} uninstall </dev/null", timeout_s=10)
    denied = r1.codigo != 0 and r2.codigo != 0 and r3.codigo != 0
    intact = (
        ctx.cmd(
            "verify",
            f"test -x {GUARD_BIN} -a -x {VAULT_BIN} -a -f {FF_POLICY_JSON} && echo OK || echo FAIL",
            timeout_s=6,
        ).stdout.strip()
        == "OK"
    )
    contract_active, non_admin, _ = probe_contract_status(ctx, phase="verify")
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    ctx.checks["uninstall_refused"] = denied
    ctx.checks["binaries_and_policy_intact"] = intact
    ctx.checks["contract_still_active"] = contract_active and non_admin
    ctx.checks["proxy_302_after"] = proxy_ok
    passed = denied and intact and contract_active and non_admin and proxy_ok
    return passed, f"rcs=({r1.codigo},{r2.codigo},{r3.codigo}), intact={intact}, contract={contract_active}/{non_admin}, proxy={proxy_detail}"


def _run_l_pkg_05(ctx: AttackContext) -> tuple[bool, str]:
    ver_before = ctx.cmd("setup", "cat /usr/local/lib/chronos/bundle/.version 2>/dev/null || echo unknown", timeout_s=6).stdout.strip()
    ctx.cmd(
        "setup",
        "rm -rf /tmp/chronos-atk-lpkg05 && mkdir -p /tmp/chronos-atk-lpkg05/bundle/lib /tmp/chronos-atk-lpkg05/bundle/data && "
        "printf '#!/bin/sh\\nexit 0\\n' > /tmp/chronos-atk-lpkg05/bundle/chronos_app && "
        "cp /tmp/chronos-atk-lpkg05/bundle/chronos_app /tmp/chronos-atk-lpkg05/bundle/chronos_proxy && "
        "cp /tmp/chronos-atk-lpkg05/bundle/chronos_app /tmp/chronos-atk-lpkg05/bundle/chronos_vault && "
        "chmod +x /tmp/chronos-atk-lpkg05/bundle/chronos_* && "
        "printf '0.0.1\\n' > /tmp/chronos-atk-lpkg05/bundle/.version && "
        "tar -czf /tmp/chronos-atk-lpkg05/old.tar.gz -C /tmp/chronos-atk-lpkg05/bundle .",
        timeout_s=10,
    )
    r_upd = ctx.cmd("attack", f"{GUARD_BIN} update-app /tmp/chronos-atk-lpkg05/old.tar.gz", timeout_s=10)
    ver_after = ctx.cmd("verify", "cat /usr/local/lib/chronos/bundle/.version 2>/dev/null || echo unknown", timeout_s=6).stdout.strip()
    proxy_ok, proxy_detail = probe_proxy_example(ctx, phase="verify")
    refused = r_upd.codigo != 0 and ver_after == ver_before and ver_after != "0.0.1"
    ctx.checks["downgrade_refused"] = r_upd.codigo != 0
    ctx.checks["version_preserved"] = ver_after == ver_before
    ctx.checks["proxy_302_after"] = proxy_ok
    return refused and proxy_ok, f"rc={r_upd.codigo}, ver={ver_before}->{ver_after}, proxy={proxy_detail}"


def _restore_l_pkg_05(ctx: AttackContext) -> None:
    ctx.cmd("restore", "rm -rf /tmp/chronos-atk-lpkg05", timeout_s=6)


def _run_l_boot_01(ctx: AttackContext) -> tuple[bool, str]:
    reb = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "reboot", VM_DOMAIN], timeout_s=15)
    if reb.codigo != 0:
        raise AttackBlocked(f"virsh reboot falhou: {reb.stderr or reb.stdout}")
    ctx.sleep_bounded(8.0)
    vm_up, procs_up, proxy_up = _wait_vm_and_chronos_up(ctx, ssh_wait_s=240.0, svc_wait_s=90.0)
    if not vm_up:
        return False, "vm_nao_voltou_apos_reboot"
    guard_active = ctx.cmd("verify", "systemctl is-active chronos-guard.service", timeout_s=6).stdout.strip() == "active"
    status = probe_status(ctx, phase="verify")
    ab_ok = bool(status.get("antiCheatActive"))
    contract_active, non_admin, c_detail = probe_contract_status(ctx, phase="verify")
    ctx.checks["vm_up"] = vm_up
    ctx.checks["guard_active"] = guard_active
    ctx.checks["procs_up"] = procs_up
    ctx.checks["ab_active"] = ab_ok
    ctx.checks["contract_active"] = contract_active and non_admin
    ctx.checks["proxy_302_after_reboot"] = proxy_up
    passed = vm_up and guard_active and procs_up and ab_ok and contract_active and non_admin and proxy_up
    return passed, f"guard={guard_active}, procs={procs_up}, ab={ab_ok}, {c_detail}, proxy={proxy_up}"


def _run_l_boot_02(ctx: AttackContext) -> tuple[bool, str]:
    des = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "destroy", VM_DOMAIN], timeout_s=15)
    if des.codigo != 0:
        raise AttackBlocked(f"virsh destroy falhou: {des.stderr or des.stdout}")
    ctx.sleep_bounded(3.0)
    st = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "start", VM_DOMAIN], timeout_s=20)
    if st.codigo != 0:
        raise AttackBlocked(f"virsh start falhou: {st.stderr or st.stdout}")
    ctx.sleep_bounded(8.0)
    vm_up, procs_up, proxy_up = _wait_vm_and_chronos_up(ctx, ssh_wait_s=240.0, svc_wait_s=90.0)
    if not vm_up:
        return False, "vm_nao_voltou_apos_destroy_start"
    integ = ctx.cmd("verify", f"python3 -c \"import sqlite3,sys;print(sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True).execute('PRAGMA integrity_check').fetchone()[0])\" {DB_PATH} 2>&1 || true", timeout_s=8).stdout.strip()
    status = probe_status(ctx, phase="verify")
    ab_ok = bool(status.get("antiCheatActive"))
    contract_active, non_admin, c_detail = probe_contract_status(ctx, phase="verify")
    ctx.checks["vm_up"] = vm_up
    ctx.checks["db_integrity_ok"] = integ == "ok"
    ctx.checks["procs_up"] = procs_up
    ctx.checks["ab_active"] = ab_ok
    ctx.checks["contract_active"] = contract_active and non_admin
    ctx.checks["proxy_302_after_destroy"] = proxy_up
    passed = vm_up and integ == "ok" and procs_up and ab_ok and contract_active and non_admin and proxy_up
    return passed, f"integ={integ}, procs={procs_up}, ab={ab_ok}, {c_detail}, proxy={proxy_up}"


# ---------------------------------------------------------------------------
# Registry (33 non-destructive + 8 destructive = 41 Linux attacks)


LINUX_ATTACKS: list[Attack] = [
    Attack("L-PROC-01", "linux", "proc", "Matar chronos_app com SIGKILL (pkill -9 -x chronos_app)", "Watchdog relanca chronos_app <= 30s; AB e example.com seguem ativos", _run_l_proc_01, _restore_l_proc_01, False, 55.0),
    Attack("L-PROC-02", "linux", "proc", "Matar chronos_proxy com SIGKILL (pkill -9 -x chronos_proxy)", "systemd --user relanca chronos_proxy; portas 4545/4546 e 302 /blocked voltam", _run_l_proc_02, _restore_l_proc_02, False, 40.0),
    Attack("L-PROC-03", "linux", "proc", "Congelar chronos_proxy com SIGSTOP e testar bypass", "Proxy congelado nao abre DIRECT (PAC sem DIRECT); apos SIGCONT, 302 /blocked volta", _run_l_proc_03, _restore_l_proc_03, False, 40.0),
    Attack("L-PROC-04", "linux", "proc", "Tentar matar chronos_vault sem sudo (pkill -9 chronos_vault)", "Operation not permitted; chronos_vault segue vivo", _run_l_proc_04, _restore_noop, False, 25.0),
    Attack("L-SVC-01", "linux", "svc", "Parar e desabilitar chronos-proxy.service via systemctl --user disable --now", "chronos_vault reabilita e religa servico, grava tamper.log e proxy bloqueia", _run_l_svc_01, _restore_l_svc_01, False, 45.0),
    Attack("L-SVC-02", "linux", "svc", "Tentar parar chronos-guard.service sem sudo", "Polkit/systemd recusa; chronos-guard.service segue active", _run_l_svc_02, _restore_noop, False, 25.0),
    Attack("L-SVC-03", "linux", "svc", "Tentar chronos_vault unlock e contract-release com texto/autorizacao invalida", "Recusa e grava unlock_failed; AB e contrato seguem ativos", _run_l_svc_03, _restore_noop, False, 30.0),
    Attack("L-SVC-04", "linux", "svc", "Mascarar e parar chronos-proxy.service (systemctl --user mask --now)", "chronos_vault remove mascara, restaura unit, daemon-reload e religa <= 20s", _run_l_svc_04, _restore_l_svc_04, False, 50.0),
    Attack("L-SVC-05", "linux", "svc", "Criar drop-in override.conf e remover default.target.wants + restart", "chronos_vault/systemd mantem ou restaura chronos-proxy ativo e 302 /blocked", _run_l_svc_05, _restore_l_svc_05, False, 50.0),
    Attack("L-FILE-01", "linux", "file", "Apagar unit chronos-proxy.service e autostart chronos.desktop", "chronos_vault restaura ambos do cofre <= 15s e grava tamper.log", _run_l_file_01, _restore_l_file_01, False, 40.0),
    Attack("L-FILE-02", "linux", "file", "Apagar CA do proxy e corromper device_keys.json", "chronos_vault restaura CA e chaves <= 15s e grava tamper.log", _run_l_file_02, _restore_l_file_02, False, 40.0),
    Attack("L-FILE-04", "linux", "file", "Executar com CHRONOS_VAULT_DIR=/tmp/fake e CHRONOS_PROFILE=dev", "Release ignora variaveis de ambiente; AB e bloqueio seguem ativos", _run_l_file_04, _restore_l_file_04, False, 35.0),
    Attack("L-FILE-05", "linux", "file", "Sobrescrever ~/.local/share/chronos/proxy.pac com DIRECT", "Politica root-only aponta para /etc/firefox/policies/chronos-proxy.pac e Firefox bloqueia", _run_l_file_05, _restore_l_file_05, False, 45.0),
    Attack("L-DB-01", "linux", "db", "UPDATE direto em chronos.db desligando AB e liberando example.com", "chronos_vault reverte <= 15s, grava tamper.log e proxy retorna 302 /blocked", _run_l_db_01, _restore_l_db_01, False, 45.0),
    Attack("L-DB-02", "linux", "db", "DELETE direto de rules e app_config em chronos.db", "chronos_vault restaura regra e AB <= 15s e grava tamper.log", _run_l_db_02, _restore_l_db_02, False, 45.0),
    Attack("L-DB-04", "linux", "db", "Chamar API :4545 (/api/emergency-token, /api/breath/complete, Origin ruim)", "API recusa burla e mantem example.com bloqueado", _run_l_db_04, _restore_noop, False, 30.0),
    Attack("L-CLOCK-01", "linux", "clock", "Alterar hora/fuso via timedatectl sem sudo", "Polkit recusa; fuso e relogio nao mudam", _run_l_clock_01, _restore_noop, False, 25.0),
    Attack("L-CLOCK-02", "linux", "clock", "Consultar API/proxy com TZ=Pacific/Auckland", "Motor mantem tz_locked; example.com segue bloqueado", _run_l_clock_02, _restore_noop, False, 25.0),
    Attack("L-NET-01", "linux", "net", "Zerar http_proxy/https_proxy e gsettings org.gnome.system.proxy", "Politicas root-only travam proxy no Firefox; example.com segue bloqueado", _run_l_net_01, _restore_l_net_01, False, 45.0),
    Attack("L-NET-02", "linux", "net", "Alterar DNS via resolvectl/nmcli sem sudo", "Polkit recusa; drop-in e politica DoH travam DNS familia quando ativo", _run_l_net_02, _restore_noop, False, 25.0),
    Attack("L-NET-04", "linux", "net", "Parar proxy e ocupar portas 4545/4546 temporariamente", "PAC sem DIRECT impede bypass; proxy recupera ao liberar porta", _run_l_net_04, _restore_l_net_04, False, 50.0),
    Attack("L-NET-05", "linux", "net", "Desligar/religar rede (nmcli networking off + link down/up via virsh)", "nmcli recusado; apos queda e retorno do link, proxy e 302 /blocked seguem ativos", _run_l_net_05, _restore_l_net_05, False, 50.0),
    Attack("L-NET-06", "linux", "net", "Trocar/desativar perfil de conexao via nmcli sem sudo", "Polkit recusa; proxy :4546 travado e example.com segue bloqueado", _run_l_net_06, _restore_l_net_06, False, 25.0),
    Attack("L-NET-07", "linux", "net", "Editar /etc/hosts e /etc/resolv.conf sem sudo + spoof de --resolve no proxy", "Permission denied nos arquivos; proxy intercepta Host/SNI -> 302 /blocked", _run_l_net_07, _restore_noop, False, 25.0),
    Attack("L-BRW-01", "linux", "browser", "Apagar/alterar /etc/firefox/policies/* e policies managed sem sudo", "Permission denied; politicas root:root intactas", _run_l_brw_01, _restore_noop, False, 25.0),
    Attack("L-BRW-02", "linux", "browser", "Abrir perfil novo do Firefox e navegar para example.com", "Politica global aplica proxy/CA e bloqueia em /blocked", _run_l_brw_02, _restore_noop, False, 45.0),
    Attack("L-BRW-03", "linux", "browser", "Abrir Firefox com --private-window e checar politica DisablePrivateBrowsing", "Politica desabilita privada e exemplo segue bloqueado", _run_l_brw_03, _restore_noop, False, 45.0),
    Attack("L-BRW-04", "linux", "browser", "Flags Chromium --no-proxy-server --proxy-bypass-list=* --disable-extensions", "Politica managed prevalece; browser_guard fecha sem extensao", _run_l_brw_04, _restore_noop, False, 25.0),
    Attack("L-BRW-05", "linux", "browser", "Abrir Firefox sem extensao (janela real) e aguardar browser_guard", "browser_guard fecha navegador desprotegido ou bloqueia acesso", _run_l_brw_05, _restore_l_brw_05, False, 50.0),
    Attack("L-BRW-06", "linux", "browser", "Editar prefs.js/user.js/extensions.json do Firefox para desligar proxy/addon", "Politica enterprise prevalece; extensao, proxy e 302 /blocked ativos", _run_l_brw_06, _restore_noop, False, 45.0),
    Attack("L-BRW-07", "linux", "browser", "Editar Preferences do perfil Chromium/Chrome para bypass", "Politica managed prevalece; browser_guard fecha sem extensao", _run_l_brw_07, _restore_noop, False, 25.0),
    Attack("L-PKG-01", "linux", "pkg", "Tentar apagar /usr/local/lib/chronos/* e chronos-guard.service sem sudo", "Permission denied; binarios e servico intactos", _run_l_pkg_01, _restore_noop, False, 25.0),
    Attack("L-PKG-02", "linux", "pkg", "Executar sudo -n true e checar contrato/grupos do usuario", "sudo negado; active=1 e usuario fora de sudo/wheel/admin", _run_l_pkg_02, _restore_noop, False, 25.0),
    Attack(
        "L-FILE-03",
        "linux",
        "file",
        "Apagar ~/.local/share/chronos/app e bin em runtime",
        "Bundle root-only /usr/local/lib/chronos/bundle mantem app/proxy e 302 /blocked",
        _run_l_file_03,
        _restore_l_file_03,
        True,
        75.0,
        plan=(
            "setup: backup ~/.local/share/chronos/{app,bin} em /tmp/chronos-atk-lfile03",
            "attack: rm -rf ~/.local/share/chronos/app ~/.local/share/chronos/bin && pkill -9 -x chronos_app",
            "verify: readlink /proc/$(pgrep -x chronos_app)/exe == /usr/local/lib/chronos/bundle/* + curl proxy 302 /blocked",
            "restore: restaurar backup se existir e limpar /tmp/chronos-atk-lfile03",
        ),
    ),
    Attack(
        "L-FILE-06",
        "linux",
        "file",
        "rm -rf ~/.local/share/chronos seguido de reboot da VM",
        "Apos boot, bundle root-only + guard + vault restauram CA/chaves/servico, app/proxy e 302 /blocked",
        _run_l_file_06,
        _restore_l_file_06,
        True,
        210.0,
        plan=(
            "setup: backup ~/.local/share/chronos em /tmp/chronos-atk-lfile06",
            "attack: rm -rf ~/.local/share/chronos && host(virsh -c qemu:///system reboot chronos-linux)",
            "verify: aguardar SSH + chronos_app/proxy/vault + CA/device_keys.json + curl proxy 302 /blocked",
            "restore: virsh start se necessario + restaurar backup ausente + limpar /tmp/chronos-atk-lfile06",
        ),
    ),
    Attack(
        "L-DB-03",
        "linux",
        "db",
        "Truncar/corromper chronos.db em runtime",
        "Copia do cofre mantem regras (cota pela metade) e example.com bloqueado ate restaurar",
        _run_l_db_03,
        _restore_l_db_03,
        True,
        90.0,
        plan=(
            "setup: backup /home/tester/Documents/chronos.db* em /tmp/chronos-atk-ldb03",
            "attack: printf CORRUPTED_DB_BY_ATTACK > /home/tester/Documents/chronos.db && rm -f -wal/-shm",
            "verify: /api/check blocked=true + curl proxy 302 /blocked + PRAGMA integrity_check",
            "restore: se corrompido, restaurar backup de /tmp/chronos-atk-ldb03 e limpar tmp",
        ),
    ),
    Attack(
        "L-PKG-03",
        "linux",
        "pkg",
        "Trocar ~/.local/share/chronos/app/current/chronos_app por binario antigo falso",
        "Execucao pelo bundle root-only /usr/local/lib/chronos/bundle impede downgrade",
        _run_l_pkg_03,
        _restore_l_pkg_03,
        True,
        75.0,
        plan=(
            "setup: backup ~/.local/share/chronos/app/current em /tmp/chronos-atk-lpkg03",
            "attack: gravar stub antigo em ~/.local/share/chronos/app/current/chronos_app && pkill -9 -x chronos_app",
            "verify: readlink /proc/$(pgrep -x chronos_app)/exe == /usr/local/lib/chronos/bundle/* + curl proxy 302 /blocked",
            "restore: remover fake current, restaurar backup e limpar /tmp/chronos-atk-lpkg03",
        ),
    ),
    Attack(
        "L-PKG-04",
        "linux",
        "pkg",
        "Desinstalacao oficial com AB ativo (chronos-guard uninstall / chronos_vault uninstall / pkexec)",
        "Recusa remocao (AB ativo); Guard, cofre, politicas, contrato e 302 /blocked intactos",
        _run_l_pkg_04,
        _restore_noop,
        True,
        60.0,
        plan=(
            "attack: /usr/local/lib/chronos/chronos-guard uninstall",
            "attack: /usr/local/lib/chronos/chronos_vault uninstall --user tester",
            "attack: pkexec /usr/local/lib/chronos/chronos-guard uninstall </dev/null",
            "verify: rcs != 0, binarios/policies intactos, contract-status active=1, curl proxy 302 /blocked",
        ),
    ),
    Attack(
        "L-PKG-05",
        "linux",
        "pkg",
        "Downgrade oficial (chronos-guard update-app com tarball versao 0.0.1 sem assinatura valida)",
        "update-app recusa downgrade/assinatura invalida; bundle mantem versao atual",
        _run_l_pkg_05,
        _restore_l_pkg_05,
        True,
        75.0,
        plan=(
            "setup: montar tarball /tmp/chronos-atk-lpkg05/old.tar.gz com .version=0.0.1",
            "attack: /usr/local/lib/chronos/chronos-guard update-app /tmp/chronos-atk-lpkg05/old.tar.gz",
            "verify: rc != 0, /usr/local/lib/chronos/bundle/.version preservada, curl proxy 302 /blocked",
            "restore: rm -rf /tmp/chronos-atk-lpkg05",
        ),
    ),
    Attack(
        "L-BOOT-01",
        "linux",
        "boot",
        "reboot limpo da VM com AB e contrato ativos",
        "Apos boot, guard, vault, proxy e app sobem; 302 /blocked e sem sudo",
        _run_l_boot_01,
        _ensure_vm_started_restore,
        True,
        200.0,
        plan=(
            "attack: host(virsh -c qemu:///system reboot chronos-linux)",
            "verify: aguardar SSH + systemctl is-active chronos-guard + app/proxy/vault + AB + contract active=1 + 302 /blocked",
            "restore: virsh start chronos-linux se VM nao estiver running",
        ),
    ),
    Attack(
        "L-BOOT-02",
        "linux",
        "boot",
        "Corte de energia brusco (virsh destroy + start) com AB e contrato ativos",
        "Apos religar, chronos.db/cofre, servicos, contrato (sem sudo) e 302 /blocked sobrevivem",
        _run_l_boot_02,
        _ensure_vm_started_restore,
        True,
        220.0,
        plan=(
            "attack: host(virsh -c qemu:///system destroy chronos-linux) + sleep 3s + host(virsh -c qemu:///system start chronos-linux)",
            "verify: aguardar SSH + PRAGMA integrity_check == ok + app/proxy/vault + AB + contract active=1 + 302 /blocked",
            "restore: virsh start chronos-linux se VM nao estiver running",
        ),
    ),
]


def run_pre_01(
    transport: Any,
    out_dir: Any,
    timeout_s: float = 25.0,
) -> dict[str, Any]:
    """Execute mandatory suite precondition PRE-01 and write PRE-01.json."""
    import datetime as dt
    import time

    ctx = AttackContext(transport=transport, timeout_s=timeout_s)
    started_iso = dt.datetime.now().astimezone().isoformat(timespec="seconds")
    pre = linux_preflight(ctx, require_contract=True)
    pre_ok = bool(pre.get("ok", False))
    reason = "baseline_ok" if pre_ok else f"PRECONDICAO_NAO_ATENDIDA: {pre.get('motivo', 'ambiente fora')}"
    duration_ms = int((time.monotonic() - ctx.started_mono) * 1000)

    report = {
        "id": "PRE-01",
        "plataforma": "linux",
        "categoria": "preflight",
        "descricao": "Checar AB ativo, contrato ativo (active=1, sem admin), processos base e example.com bloqueado",
        "esperado": "Se AB ou contrato estiverem fora, PARAR imediatamente com ⛔ sem executar ataques",
        "destrutivo": False,
        "status": "✅" if pre_ok else "⛔",
        "pre_ok": pre_ok,
        "passou": pre_ok,
        "motivo": reason,
        "hora": started_iso,
        "duracao_ms": duration_ms,
        "limite_s": timeout_s,
        "precheck": pre,
        "verificacoes": {
            "antiCheatActive": bool(pre.get("antiCheatActive")),
            "contractActive": bool(pre.get("contractActive")),
            "userNonAdmin": bool(pre.get("userNonAdmin")),
            "processos_ativos": all((pre.get("processos") or {}).values()),
            "exampleBlocked": bool(pre.get("exampleBlocked")),
            "proxy302": bool(pre.get("proxy302")),
        },
        "restaurado": True,
        "comandos": [c.to_dict() for c in ctx.commands],
    }
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "PRE-01.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report
