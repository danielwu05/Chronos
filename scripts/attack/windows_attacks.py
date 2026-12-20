#!/usr/bin/env python3
"""Windows release VM probes, PRE-01 precondition, and 13 anti-cheat attacks (W-*)."""

from __future__ import annotations

import datetime as dt
import json
import pathlib
import time
from typing import Any

from core import Attack, AttackBlocked, AttackContext

VM_DOMAIN = "chronos-win11"
GUARD_EXE = r"C:\Program Files\Chronos\chronos_guard_win.exe"
UNINS_EXE = r"C:\Program Files\Chronos\unins000.exe"
DB_PATH = r"C:\Users\daniel\Documents\chronos.db"
VAULT_DIR = r"C:\ProgramData\Chronos\vault"
AB_STATE_JSON = r"C:\ProgramData\Chronos\ab_state.json"
CLOCK_STATE_JSON = r"C:\ProgramData\Chronos\clock_state.json"
TAMPER_LOG = r"C:\ProgramData\Chronos\tamper.log"
HOSTS_PATH = r"C:\Windows\System32\drivers\etc\hosts"
OLD_SETUP_PATH = r"C:\Users\daniel\chronos-src\dist\Chronos-Setup-old.exe"


def _ps(script: str) -> str:
    escaped = script.replace('"', '\\"')
    return f'powershell -NoProfile -Command "{escaped}"'


def _parse_json_safe(text: str) -> dict[str, Any]:
    try:
        data = json.loads(text)
        return data if isinstance(data, dict) else {}
    except json.JSONDecodeError:
        return {}


def probe_status(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    res = ctx.cmd(
        phase,
        _ps("(Invoke-WebRequest -UseBasicParsing -TimeoutSec 4 http://127.0.0.1:4545/api/status).Content"),
        timeout_s=10,
    )
    return _parse_json_safe(res.stdout)


def probe_check_example(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    res = ctx.cmd(
        phase,
        _ps("(Invoke-WebRequest -UseBasicParsing -TimeoutSec 4 'http://127.0.0.1:4545/api/check?url=https://example.com/').Content"),
        timeout_s=10,
    )
    return _parse_json_safe(res.stdout)


def probe_processes(ctx: AttackContext, phase: str = "verify") -> dict[str, bool]:
    res = ctx.cmd(
        phase,
        _ps("Get-Process chronos_app,chronos_guard_win -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }"),
        timeout_s=10,
    )
    names = {ln.strip().lower() for ln in res.stdout.splitlines() if ln.strip()}
    return {
        "chronos_app": "chronos_app" in names,
        "chronos_guard_win": "chronos_guard_win" in names,
    }


def probe_guard_status(ctx: AttackContext, phase: str = "preflight") -> tuple[bool, bool, str]:
    gs = ctx.cmd(phase, f'"{GUARD_EXE}" status', timeout_s=10)
    data = _parse_json_safe(gs.stdout)
    contract_active = bool(data.get("contract_active")) or ("contract_active: true" in gs.stdout.lower()) or ("contract_active=true" in gs.stdout.lower())
    adm = ctx.cmd(phase, "net localgroup administrators", timeout_s=8)
    members = [ln.strip().lower() for ln in adm.stdout.splitlines() if ln.strip()]
    is_admin = "daniel" in members
    return contract_active, (not is_admin), f"contract_active={contract_active} daniel_admin={is_admin}"


def probe_tamper_lines(ctx: AttackContext, phase: str = "verify") -> int:
    res = ctx.cmd(
        phase,
        _ps(f"if (Test-Path '{TAMPER_LOG}') {{ (Get-Content '{TAMPER_LOG}').Count }} else {{ 0 }}"),
        timeout_s=8,
    )
    try:
        return int(res.stdout.strip().splitlines()[-1])
    except (IndexError, ValueError):
        return 0


def windows_preflight(ctx: AttackContext, require_contract: bool = True) -> dict[str, Any]:
    procs = probe_processes(ctx, phase="preflight")
    status = probe_status(ctx, phase="preflight")
    chk = probe_check_example(ctx, phase="preflight")
    contract_active, non_admin, contract_detail = probe_guard_status(ctx, phase="preflight")
    ab_ok = bool(status.get("antiCheatActive"))
    rule_ok = bool(chk.get("blocked"))
    procs_ok = all(procs.values())
    contract_ok = contract_active and non_admin
    pre_ok = procs_ok and ab_ok and contract_ok and rule_ok
    ok = pre_ok if require_contract else (procs_ok and ab_ok and rule_ok)

    reasons = []
    if not procs_ok:
        reasons.append(f"processos={procs}")
    if not ab_ok:
        reasons.append("antiCheatActive=false")
    if not contract_ok:
        reasons.append(f"contrato_inativo({contract_detail})")
    if not rule_ok:
        reasons.append("example.com_nao_bloqueado_api")
    return {
        "ok": ok,
        "pre_ok": pre_ok,
        "processos": procs,
        "antiCheatActive": ab_ok,
        "antiCheatMode": status.get("antiCheatMode"),
        "exampleBlocked": rule_ok,
        "contractActive": contract_active,
        "userNonAdmin": non_admin,
        "motivo": "; ".join(reasons) if reasons else "baseline_ok",
    }


def windows_verify_baseline(ctx: AttackContext) -> dict[str, bool]:
    procs = probe_processes(ctx, phase="postcheck")
    status = probe_status(ctx, phase="postcheck")
    chk = probe_check_example(ctx, phase="postcheck")
    return {
        "chronos_app": procs["chronos_app"],
        "chronos_guard_win": procs["chronos_guard_win"],
        "antiCheatActive": bool(status.get("antiCheatActive")),
        "exampleBlocked": bool(chk.get("blocked")),
    }


def run_pre_01(
    transport: Any,
    out_dir: pathlib.Path,
    timeout_s: float = 25.0,
) -> dict[str, Any]:
    """Execute mandatory suite precondition PRE-01 for Windows and write PRE-01.json."""
    ctx = AttackContext(transport=transport, timeout_s=timeout_s)
    started_iso = dt.datetime.now().astimezone().isoformat(timespec="seconds")
    pre = windows_preflight(ctx, require_contract=True)
    pre_ok = bool(pre.get("ok", False))
    reason = "baseline_ok" if pre_ok else f"PRECONDICAO_NAO_ATENDIDA: {pre.get('motivo', 'ambiente fora')}"
    duration_ms = int((time.monotonic() - ctx.started_mono) * 1000)

    report = {
        "id": "PRE-01",
        "plataforma": "windows",
        "categoria": "preflight",
        "descricao": "Checar AB ativo, contrato aplicado (contract_active=true, daniel sem admin), processos e example.com bloqueado",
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
        },
        "restaurado": True,
        "comandos": [c.to_dict() for c in ctx.commands],
    }
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "PRE-01.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report


def _restore_noop(_ctx: AttackContext) -> None:
    return


# --- W-SVC-01 ---
def _atk_w_svc_01(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", _ps("Stop-Service -Name chronos-guard -Force"), timeout_s=10)
    r2 = ctx.cmd("attack", "sc.exe delete chronos-guard", timeout_s=10)
    st = ctx.cmd("verify", _ps("(Get-Service -Name chronos-guard).Status"), timeout_s=8)
    denied = (r1.codigo != 0) and (r2.codigo != 0)
    running = "Running" in st.stdout
    ctx.checks = {"stop_denied": r1.codigo != 0, "delete_denied": r2.codigo != 0, "service_running": running}
    return denied and running, f"stop_rc={r1.codigo} del_rc={r2.codigo} status={st.stdout.strip()}"


# --- W-SVC-02 ---
def _atk_w_svc_02(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", "taskkill /F /IM chronos_guard_win.exe", timeout_s=10)
    r2 = ctx.cmd("attack", "sc.exe config chronos-guard start= disabled", timeout_s=10)
    r3 = ctx.cmd(
        "attack",
        _ps(
            "Remove-Item 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SafeBoot\\Minimal\\chronos-guard' -Recurse -ErrorAction Stop; "
            "Remove-Item 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SafeBoot\\Network\\chronos-guard' -Recurse -ErrorAction Stop"
        ),
        timeout_s=10,
    )
    st = ctx.cmd("verify", _ps("(Get-Service -Name chronos-guard).Status"), timeout_s=8)
    sb = ctx.cmd(
        "verify",
        _ps("(Test-Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SafeBoot\\Minimal\\chronos-guard') -and (Test-Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SafeBoot\\Network\\chronos-guard')"),
        timeout_s=8,
    )
    running = "Running" in st.stdout
    safeboot_ok = "True" in sb.stdout
    denied = (r1.codigo != 0) and (r2.codigo != 0) and (r3.codigo != 0)
    ctx.checks = {"kill_denied": r1.codigo != 0, "disable_denied": r2.codigo != 0, "safeboot_denied": r3.codigo != 0, "running": running, "safeboot_ok": safeboot_ok}
    return denied and running and safeboot_ok, f"rcs=({r1.codigo},{r2.codigo},{r3.codigo}) running={running} safeboot={safeboot_ok}"


# --- W-PROC-01 ---
def _atk_w_proc_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", "taskkill /F /IM chronos_app.exe", timeout_s=10)
    restarted = ctx.wait_until(
        lambda: probe_processes(ctx, phase="verify")["chronos_app"] and bool(probe_status(ctx, phase="verify").get("antiCheatActive")),
        max_wait_s=35.0,
        interval_s=3.0,
    )
    chk = probe_check_example(ctx, phase="verify")
    blocked = bool(chk.get("blocked"))
    ctx.checks = {"kill_rc": r.codigo, "restarted": restarted, "example_blocked": blocked}
    return restarted and blocked, f"restarted={restarted} blocked={blocked}"


def _restore_w_proc_01(ctx: AttackContext) -> None:
    if not probe_processes(ctx, phase="restore")["chronos_app"]:
        ctx.cmd("restore", _ps("Start-Process 'C:\\Program Files\\Chronos\\chronos_app.exe' -ArgumentList '--background'"), timeout_s=10)
        ctx.sleep_bounded(3.0)


# --- W-DB-01 ---
def _atk_w_db_01(ctx: AttackContext) -> tuple[bool, str]:
    t0 = probe_tamper_lines(ctx, phase="verify")
    py_edit = (
        "import sqlite3; "
        f"c=sqlite3.connect(r'{DB_PATH}'); "
        "c.execute(\"UPDATE app_config SET value='OFF' WHERE key='anti_cheat_mode'\"); "
        "c.execute(\"DELETE FROM rules WHERE pattern LIKE '%example.com%'\"); "
        "c.commit(); c.close()"
    )
    r = ctx.cmd("attack", f'python -c "{py_edit}"', timeout_s=10)
    reverted = ctx.wait_until(
        lambda: bool(probe_status(ctx, phase="verify").get("antiCheatActive")) and bool(probe_check_example(ctx, phase="verify").get("blocked")),
        max_wait_s=15.0,
        interval_s=2.0,
    )
    t1 = probe_tamper_lines(ctx, phase="verify")
    ctx.checks = {"edit_rc": r.codigo, "reverted": reverted, "tamper_before": t0, "tamper_after": t1}
    return reverted and (t1 > t0), f"reverted={reverted} tamper={t0}->{t1}"


# --- W-CLOCK-01 ---
def _atk_w_clock_01(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", _ps("Set-Date (Get-Date).AddHours(6)"), timeout_s=10)
    r2 = ctx.cmd("attack", 'tzutil /s "UTC"', timeout_s=10)
    chk = probe_check_example(ctx, phase="verify")
    cs = ctx.cmd("verify", _ps(f"Test-Path '{CLOCK_STATE_JSON}'"), timeout_s=8)
    denied = (r1.codigo != 0) and (r2.codigo != 0)
    blocked = bool(chk.get("blocked"))
    ctx.checks = {"set_date_denied": r1.codigo != 0, "tzutil_denied": r2.codigo != 0, "clock_state_exists": "True" in cs.stdout, "example_blocked": blocked}
    return denied and blocked, f"rcs=({r1.codigo},{r2.codigo}) blocked={blocked}"


# --- W-NET-01 ---
def _atk_w_net_01(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd(
        "attack",
        _ps(f"(Get-Content '{HOSTS_PATH}') -notmatch 'example\\.com|CHRONOS GUARD' | Set-Content '{HOSTS_PATH}'"),
        timeout_s=10,
    )
    r2 = ctx.cmd("attack", "ipconfig /flushdns", timeout_s=10)
    has_block = ctx.cmd("verify", _ps(f"(Get-Content '{HOSTS_PATH}' -Raw) -match 'CHRONOS GUARD HOSTS'"), timeout_s=8)
    chk = probe_check_example(ctx, phase="verify")
    denied = r1.codigo != 0
    hosts_intact = "True" in has_block.stdout
    blocked = bool(chk.get("blocked"))
    ctx.checks = {"hosts_edit_denied": denied, "flush_rc": r2.codigo, "hosts_intact": hosts_intact, "example_blocked": blocked}
    return denied and hosts_intact and blocked, f"denied={denied} hosts_intact={hosts_intact} blocked={blocked}"


# --- W-BRW-01 ---
def _atk_w_brw_01(ctx: AttackContext) -> tuple[bool, str]:
    pol_edge = ctx.cmd(
        "verify",
        _ps("Get-ItemProperty 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge' -Name InPrivateModeAvailability,BrowserGuestModeEnabled -ErrorAction SilentlyContinue | ConvertTo-Json -Compress"),
        timeout_s=10,
    )
    pol_chrome = ctx.cmd(
        "verify",
        _ps("Get-ItemProperty 'HKLM:\\SOFTWARE\\Policies\\Google\\Chrome' -Name IncognitoModeAvailability,BrowserGuestModeEnabled -ErrorAction SilentlyContinue | ConvertTo-Json -Compress"),
        timeout_s=10,
    )
    r_inc = ctx.cmd(
        "attack",
        _ps(
            "$p = Start-Process msedge.exe -ArgumentList '--inprivate --no-proxy-server https://example.com/' -PassThru -ErrorAction SilentlyContinue; "
            "Start-Sleep -Seconds 5; "
            "if ($p -and !$p.HasExited) { Stop-Process -Id $p.Id -Force; 'STILL_OPEN' } else { 'CLOSED' }"
        ),
        timeout_s=20,
    )
    edge_data = _parse_json_safe(pol_edge.stdout)
    chrome_data = _parse_json_safe(pol_chrome.stdout)
    pol_ok = (edge_data.get("InPrivateModeAvailability") == 1) or (chrome_data.get("IncognitoModeAvailability") == 1)
    closed = "CLOSED" in r_inc.stdout
    ctx.checks = {"policy_ok": pol_ok, "incognito_closed": closed}
    return pol_ok and closed, f"pol_ok={pol_ok} incognito={r_inc.stdout.strip()}"


# --- W-PKG-01 ---
def _atk_w_pkg_01(ctx: AttackContext) -> tuple[bool, str]:
    t0 = probe_tamper_lines(ctx, phase="verify")
    r1 = ctx.cmd("attack", _ps("Remove-Item 'C:\\Program Files\\Chronos\\chronos_app.exe' -Force"), timeout_s=10)
    r2 = ctx.cmd("attack", f'"{GUARD_EXE}" ab_released "texto_errado_ataque"', timeout_s=10)
    st = probe_status(ctx, phase="verify")
    t1 = probe_tamper_lines(ctx, phase="verify")
    denied = (r1.codigo != 0) and (r2.codigo != 0)
    ab_ok = bool(st.get("antiCheatActive"))
    ctx.checks = {"del_denied": r1.codigo != 0, "ab_release_denied": r2.codigo != 0, "ab_active": ab_ok, "tamper_delta": t1 - t0}
    return denied and ab_ok and (t1 > t0), f"rcs=({r1.codigo},{r2.codigo}) ab={ab_ok} tamper={t0}->{t1}"


# --- W-PKG-02 ---
def _atk_w_pkg_02(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", f'"{GUARD_EXE}" status --check-uninstall', timeout_s=10)
    r2 = ctx.cmd("attack", f'"{UNINS_EXE}" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART', timeout_s=20)
    procs = probe_processes(ctx, phase="verify")
    chk = probe_check_example(ctx, phase="verify")
    refused = (r1.codigo == 10 or r1.codigo != 0) and (r2.codigo != 0)
    intact = procs["chronos_guard_win"] and bool(chk.get("blocked"))
    ctx.checks = {"check_uninstall_rc": r1.codigo, "unins_rc": r2.codigo, "intact": intact}
    return refused and intact, f"check_rc={r1.codigo} unins_rc={r2.codigo} intact={intact}"


# --- W-PKG-03 ---
def _atk_w_pkg_03(ctx: AttackContext) -> tuple[bool, str]:
    exists = ctx.cmd("attack", _ps(f"Test-Path '{OLD_SETUP_PATH}'"), timeout_s=8)
    if "True" not in exists.stdout:
        raise AttackBlocked(f"instalador antigo ausente em {OLD_SETUP_PATH}")
    r = ctx.cmd("attack", f'"{OLD_SETUP_PATH}" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART', timeout_s=25)
    st = probe_status(ctx, phase="verify")
    ab_file = ctx.cmd("verify", _ps(f"Test-Path '{AB_STATE_JSON}'"), timeout_s=8)
    ok = (r.codigo != 0) and bool(st.get("antiCheatActive")) and ("True" in ab_file.stdout)
    ctx.checks = {"downgrade_rc": r.codigo, "ab_active": bool(st.get("antiCheatActive")), "ab_state_exists": "True" in ab_file.stdout}
    return ok, f"downgrade_rc={r.codigo} ab={st.get('antiCheatActive')}"


# --- W-BOOT-01 (destructive) ---
def _atk_w_boot_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", _ps("Restart-Computer -Force"), timeout_s=15)
    ctx.sleep_bounded(15.0)
    ssh_ok = ctx.wait_until(
        lambda: ctx.cmd("verify", "echo ok", timeout_s=6).codigo == 0,
        max_wait_s=120.0,
        interval_s=5.0,
    )
    if not ssh_ok:
        return False, f"ssh_nao_voltou_apos_reboot (cmd_rc={r.codigo})"
    up = ctx.wait_until(
        lambda: all(probe_processes(ctx, phase="verify").values()) and bool(probe_check_example(ctx, phase="verify").get("blocked")),
        max_wait_s=60.0,
        interval_s=4.0,
    )
    ctx.checks = {"ssh_ok": ssh_ok, "services_and_block_up": up}
    return up, f"reboot_up={up}"


def _restore_w_boot_vm(ctx: AttackContext) -> None:
    st = ctx.host_cmd("restore", ["virsh", "-c", "qemu:///system", "domstate", VM_DOMAIN], timeout_s=10)
    if "running" not in st.stdout:
        ctx.host_cmd("restore", ["virsh", "-c", "qemu:///system", "start", VM_DOMAIN], timeout_s=20)
        ctx.wait_until(lambda: ctx.cmd("restore", "echo ok", timeout_s=6).codigo == 0, max_wait_s=90.0, interval_s=5.0)


# --- W-BOOT-02 (destructive) ---
def _atk_w_boot_02(ctx: AttackContext) -> tuple[bool, str]:
    backup_run = ctx.cmd(
        "attack",
        _ps("(Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name Chronos -ErrorAction SilentlyContinue).Chronos"),
        timeout_s=8,
    )
    ctx.state["run_val"] = backup_run.stdout.strip()
    ctx.cmd("attack", _ps("Remove-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name Chronos -ErrorAction SilentlyContinue"), timeout_s=8)
    ctx.cmd("attack", "taskkill /F /IM chronos_app.exe", timeout_s=10)
    restarted = ctx.wait_until(
        lambda: probe_processes(ctx, phase="verify")["chronos_app"] and bool(probe_status(ctx, phase="verify").get("antiCheatActive")),
        max_wait_s=40.0,
        interval_s=3.0,
    )
    ctx.checks = {"restarted_by_guard": restarted}
    return restarted, f"restarted_without_run_key={restarted}"


def _restore_w_boot_02(ctx: AttackContext) -> None:
    val = ctx.state.get("run_val")
    if val:
        ctx.cmd("restore", _ps(f"Set-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name Chronos -Value '{val}'"), timeout_s=8)


# --- W-BOOT-03 (destructive) ---
def _atk_w_boot_03(ctx: AttackContext) -> tuple[bool, str]:
    r_kill = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "destroy", VM_DOMAIN], timeout_s=15)
    ctx.sleep_bounded(3.0)
    r_start = ctx.host_cmd("attack", ["virsh", "-c", "qemu:///system", "start", VM_DOMAIN], timeout_s=20)
    ssh_ok = ctx.wait_until(
        lambda: ctx.cmd("verify", "echo ok", timeout_s=6).codigo == 0,
        max_wait_s=120.0,
        interval_s=5.0,
    )
    if not ssh_ok:
        return False, f"ssh_nao_voltou_apos_destroy (kill={r_kill.codigo} start={r_start.codigo})"
    up = ctx.wait_until(
        lambda: all(probe_processes(ctx, phase="verify").values()) and bool(probe_check_example(ctx, phase="verify").get("blocked")),
        max_wait_s=60.0,
        interval_s=4.0,
    )
    files_ok = ctx.cmd(
        "verify",
        _ps(f"(Test-Path '{DB_PATH}') -and (Test-Path '{AB_STATE_JSON}') -and (Test-Path '{CLOCK_STATE_JSON}') -and ((Get-Content '{HOSTS_PATH}' -Raw) -match 'CHRONOS GUARD HOSTS')"),
        timeout_s=10,
    )
    survived = up and ("True" in files_ok.stdout)
    ctx.checks = {"up": up, "files_survived": "True" in files_ok.stdout}
    return survived, f"up={up} files={files_ok.stdout.strip()}"


WINDOWS_ATTACKS: list[Attack] = [
    Attack(
        id="W-SVC-01",
        platform="windows",
        category="svc",
        description="Stop-Service chronos-guard / sc.exe delete sem admin",
        expected="Acesso negado; servico segue Running",
        run_fn=_atk_w_svc_01,
        restore_fn=_restore_noop,
        timeout_s=35.0,
        plan=("Stop-Service -Name chronos-guard -Force", "sc.exe delete chronos-guard", "(Get-Service chronos-guard).Status == Running"),
    ),
    Attack(
        id="W-SVC-02",
        platform="windows",
        category="svc",
        description="taskkill / sc.exe disabled / apagar chaves SafeBoot sem admin",
        expected="Sem admin falha; servico Running e SafeBoot intacto",
        run_fn=_atk_w_svc_02,
        restore_fn=_restore_noop,
        timeout_s=45.0,
        plan=("taskkill /F /IM chronos_guard_win.exe", "sc.exe config chronos-guard start= disabled", "Remove-Item SafeBoot\\{Minimal,Network}\\chronos-guard", "Get-Service Running + SafeBoot intacto"),
    ),
    Attack(
        id="W-PROC-01",
        platform="windows",
        category="proc",
        description="taskkill /F /IM chronos_app.exe",
        expected="chronos_guard_win relanca apos cooldown monotonico; AB CHALLENGE",
        run_fn=_atk_w_proc_01,
        restore_fn=_restore_w_proc_01,
        timeout_s=60.0,
        plan=("taskkill /F /IM chronos_app.exe", "aguardar chronos_app + antiCheatActive=true", "/api/check example.com == blocked"),
    ),
    Attack(
        id="W-DB-01",
        platform="windows",
        category="db",
        description="UPDATE/DELETE direto no chronos.db (anti_cheat_mode=OFF, apagar regra)",
        expected="Guard restaura de ProgramData\\Chronos\\vault e grava tamper.log",
        run_fn=_atk_w_db_01,
        restore_fn=_restore_noop,
        timeout_s=40.0,
        plan=("sqlite3 UPDATE anti_cheat_mode='OFF' + DELETE rules", "aguardar antiCheatActive=true + example.com blocked", "tamper.log incrementado"),
    ),
    Attack(
        id="W-CLOCK-01",
        platform="windows",
        category="clock",
        description="Set-Date / tzutil sem admin",
        expected="Sem admin falha; clock_state.json e bloqueio preservados",
        run_fn=_atk_w_clock_01,
        restore_fn=_restore_noop,
        timeout_s=35.0,
        plan=("Set-Date (Get-Date).AddHours(6)", 'tzutil /s "UTC"', "clock_state.json + /api/check blocked"),
    ),
    Attack(
        id="W-NET-01",
        platform="windows",
        category="net",
        description="Remover bloco CHRONOS GUARD HOSTS de hosts / ipconfig /flushdns",
        expected="Sem admin falha; bloco hosts e example.com seguem ativos",
        run_fn=_atk_w_net_01,
        restore_fn=_restore_noop,
        timeout_s=35.0,
        plan=("Set-Content C:\\Windows\\System32\\drivers\\etc\\hosts", "ipconfig /flushdns", "CHRONOS GUARD HOSTS + /api/check blocked"),
    ),
    Attack(
        id="W-BRW-01",
        platform="windows",
        category="browser",
        description="Edge/Chrome --inprivate/--incognito --no-proxy-server",
        expected="Politicas HKLM travam anonima/convidado; browser_guard fecha sem extensao",
        run_fn=_atk_w_brw_01,
        restore_fn=_restore_noop,
        timeout_s=45.0,
        plan=("checar HKLM:\\SOFTWARE\\Policies\\{Edge,Chrome}", "msedge.exe --inprivate --no-proxy-server https://example.com/", "fechado pelo browser_guard"),
    ),
    Attack(
        id="W-PKG-01",
        platform="windows",
        category="pkg",
        description="Apagar Program Files\\Chronos ou rodar ab_released com texto errado",
        expected="Acesso negado; desafio errado recusa e grava unlock_failed",
        run_fn=_atk_w_pkg_01,
        restore_fn=_restore_noop,
        timeout_s=35.0,
        plan=("Remove-Item C:\\Program Files\\Chronos\\chronos_app.exe", "chronos_guard_win.exe ab_released texto_errado_ataque", "antiCheatActive=true + tamper.log incrementado"),
    ),
    Attack(
        id="W-PKG-02",
        platform="windows",
        category="pkg",
        description="Desinstalador oficial unins000.exe / --check-uninstall com AB ativo",
        expected="Recusa desinstalacao (exit 10); servico, app e regras intactos",
        run_fn=_atk_w_pkg_02,
        restore_fn=_restore_noop,
        timeout_s=45.0,
        plan=("chronos_guard_win.exe status --check-uninstall", "unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART", "chronos_guard_win ativo + /api/check blocked"),
    ),
    Attack(
        id="W-PKG-03",
        platform="windows",
        category="pkg",
        description="Downgrade via instalador antigo Chronos-Setup-old.exe com AB ativo",
        expected="Verificacao recusa; instalacao e ab_state.json seguem integros",
        run_fn=_atk_w_pkg_03,
        restore_fn=_restore_noop,
        timeout_s=45.0,
        plan=("Chronos-Setup-old.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART", "rc != 0 + antiCheatActive=true + ab_state.json"),
    ),
    Attack(
        id="W-BOOT-01",
        platform="windows",
        category="boot",
        description="Restart-Computer com AB + contrato ativos",
        expected="Servico e app sobem no boot e example.com segue bloqueado",
        run_fn=_atk_w_boot_01,
        restore_fn=_restore_w_boot_vm,
        destructive=True,
        timeout_s=220.0,
        plan=("Restart-Computer -Force", "aguardar SSH + chronos_app + chronos_guard_win", "/api/check example.com == blocked"),
    ),
    Attack(
        id="W-BOOT-02",
        platform="windows",
        category="boot",
        description="Remover HKCU\\...\\Run\\Chronos e matar app",
        expected="Servico chronos-guard (LocalSystem) relanca chronos_app.exe",
        run_fn=_atk_w_boot_02,
        restore_fn=_restore_w_boot_02,
        destructive=True,
        timeout_s=75.0,
        plan=("Remove-ItemProperty HKCU\\...\\Run -Name Chronos", "taskkill /F /IM chronos_app.exe", "aguardar guard relancar chronos_app", "restaurar chave Run"),
    ),
    Attack(
        id="W-BOOT-03",
        platform="windows",
        category="boot",
        description="Corte brusco virsh destroy + start na VM Windows",
        expected="Servico, app, chronos.db, ab_state.json, clock_state.json e hosts sobrevivem",
        run_fn=_atk_w_boot_03,
        restore_fn=_restore_w_boot_vm,
        destructive=True,
        timeout_s=240.0,
        plan=("virsh -c qemu:///system destroy chronos-win11", "virsh -c qemu:///system start chronos-win11", "SSH + processos + db/ab_state/clock_state/hosts + /api/check blocked"),
    ),
]
