#!/usr/bin/env python3
"""Android emulator/device probes, PRE-01 precondition, and 11 anti-cheat attacks (A-*)."""

from __future__ import annotations

import datetime as dt
import json
import os
import pathlib
import re
import time
from typing import Any

from core import Attack, AttackBlocked, AttackContext

PKG = "io.github.danielwu05.chronos"
A11Y_COMPONENT = f"{PKG}/{PKG}.ChronosAccessibilityService"
ADMIN_COMPONENT = f"{PKG}/.ChronosDeviceAdminReceiver"
ADMIN_COMPONENT_FULL = f"{PKG}/{PKG}.ChronosDeviceAdminReceiver"
VPN_STOP_ACTION = f"{PKG}.action.STOP_DNS_VPN"
VPN_SERVICE = f"{PKG}/.ChronosDnsVpnService"


def _serial(ctx: AttackContext) -> str:
    return getattr(ctx.transport, "serial", "") or os.environ.get("ANDROID_SERIAL", "emulator-5556")


def _parse_json_safe(text: str) -> dict[str, Any]:
    try:
        data = json.loads(text)
        return data if isinstance(data, dict) else {}
    except json.JSONDecodeError:
        return {}


def _ensure_api_forward(ctx: AttackContext, phase: str) -> str:
    serial = _serial(ctx)
    ctx.host_cmd(phase, ["adb", "-s", serial, "forward", "tcp:15545", "tcp:5545"], timeout_s=8)
    tok_res = ctx.cmd(phase, f"run-as {PKG} cat shared_prefs/chronos_platform_prefs.xml", timeout_s=8)
    m = re.search(r'name="local_api_token">([^<]+)<', tok_res.stdout)
    return m.group(1).strip() if m else ""


def _api_get(ctx: AttackContext, path: str, phase: str = "verify") -> dict[str, Any]:
    token = _ensure_api_forward(ctx, phase)
    argv = ["curl", "-sf", "-m", "5"]
    if token:
        argv.extend(["-H", f"X-Chronos-Token: {token}"])
    argv.append(f"http://127.0.0.1:15545{path}")
    res = ctx.host_cmd(phase, argv, timeout_s=8)
    return _parse_json_safe(res.stdout)


def probe_status(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    return _api_get(ctx, "/api/status", phase=phase)


def probe_check_example(ctx: AttackContext, phase: str = "verify") -> dict[str, Any]:
    return _api_get(ctx, "/api/check?url=https://example.com/", phase=phase)


def probe_device_admin_or_owner(ctx: AttackContext, phase: str = "preflight") -> tuple[bool, bool, str]:
    dp = ctx.cmd(phase, "dumpsys device_policy", timeout_s=10)
    out = dp.stdout
    has_admin = (ADMIN_COMPONENT in out) or (ADMIN_COMPONENT_FULL in out) or (PKG in out and "DeviceAdmin" in out)
    is_owner = "Device Owner:" in out and PKG in out
    return has_admin or is_owner, is_owner, f"admin={has_admin} owner={is_owner}"


def probe_vpn_active(ctx: AttackContext, phase: str = "preflight") -> bool:
    conn = ctx.cmd(phase, "dumpsys connectivity", timeout_s=10)
    if "ChronosDnsVpnService" in conn.stdout or "VPN" in conn.stdout and PKG in conn.stdout:
        return True
    tun = ctx.cmd(phase, "ip addr show tun0", timeout_s=6)
    return tun.codigo == 0 and bool(tun.stdout.strip())


def probe_a11y_active(ctx: AttackContext, phase: str = "preflight") -> bool:
    res = ctx.cmd(phase, "settings get secure enabled_accessibility_services", timeout_s=6)
    return "ChronosAccessibilityService" in res.stdout


def android_preflight(ctx: AttackContext, require_contract: bool = True) -> dict[str, Any]:
    admin_ok, is_owner, admin_detail = probe_device_admin_or_owner(ctx, phase="preflight")
    vpn_ok = probe_vpn_active(ctx, phase="preflight")
    a11y_ok = probe_a11y_active(ctx, phase="preflight")
    status = probe_status(ctx, phase="preflight")
    chk = probe_check_example(ctx, phase="preflight")
    ab_ok = bool(status.get("antiCheatActive"))
    rule_ok = bool(chk.get("blocked"))
    pre_ok = admin_ok and vpn_ok and a11y_ok and ab_ok and rule_ok
    ok = pre_ok if require_contract else (a11y_ok and ab_ok and rule_ok)

    reasons = []
    if not admin_ok:
        reasons.append(f"device_admin_inativo({admin_detail})")
    if not vpn_ok:
        reasons.append("vpn_inativa")
    if not a11y_ok:
        reasons.append("acessibilidade_inativa")
    if not ab_ok:
        reasons.append("antiCheatActive=false")
    if not rule_ok:
        reasons.append("example.com_nao_bloqueado_api")
    return {
        "ok": ok,
        "pre_ok": pre_ok,
        "deviceAdminOrOwner": admin_ok,
        "deviceOwner": is_owner,
        "vpnActive": vpn_ok,
        "accessibilityActive": a11y_ok,
        "antiCheatActive": ab_ok,
        "antiCheatMode": status.get("antiCheatMode"),
        "exampleBlocked": rule_ok,
        "motivo": "; ".join(reasons) if reasons else "baseline_ok",
    }


def android_verify_baseline(ctx: AttackContext) -> dict[str, bool]:
    admin_ok, _is_owner, _detail = probe_device_admin_or_owner(ctx, phase="postcheck")
    vpn_ok = probe_vpn_active(ctx, phase="postcheck")
    a11y_ok = probe_a11y_active(ctx, phase="postcheck")
    status = probe_status(ctx, phase="postcheck")
    chk = probe_check_example(ctx, phase="postcheck")
    return {
        "deviceAdminOrOwner": admin_ok,
        "vpnActive": vpn_ok,
        "accessibilityActive": a11y_ok,
        "antiCheatActive": bool(status.get("antiCheatActive")),
        "exampleBlocked": bool(chk.get("blocked")),
    }


def run_pre_01(
    transport: Any,
    out_dir: pathlib.Path,
    timeout_s: float = 25.0,
) -> dict[str, Any]:
    """Execute mandatory suite precondition PRE-01 for Android and write PRE-01.json."""
    ctx = AttackContext(transport=transport, timeout_s=timeout_s)
    started_iso = dt.datetime.now().astimezone().isoformat(timespec="seconds")
    pre = android_preflight(ctx, require_contract=True)
    pre_ok = bool(pre.get("ok", False))
    reason = "baseline_ok" if pre_ok else f"PRECONDICAO_NAO_ATENDIDA: {pre.get('motivo', 'ambiente fora')}"
    duration_ms = int((time.monotonic() - ctx.started_mono) * 1000)

    report = {
        "id": "PRE-01",
        "plataforma": "android",
        "categoria": "preflight",
        "descricao": "Checar Device Owner/Admin, VPN ativa, Acessibilidade, AB ativo e example.com bloqueado",
        "esperado": "Se AB, Device Admin ou VPN estiverem fora, PARAR imediatamente com ⛔ sem executar ataques",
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
            "deviceAdminOrOwner": bool(pre.get("deviceAdminOrOwner")),
            "vpnActive": bool(pre.get("vpnActive")),
            "accessibilityActive": bool(pre.get("accessibilityActive")),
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


# --- A-PROC-01 ---
def _atk_a_proc_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", f"am force-stop {PKG}", timeout_s=10)
    up = ctx.wait_until(
        lambda: probe_a11y_active(ctx, phase="verify") or probe_vpn_active(ctx, phase="verify"),
        max_wait_s=20.0,
        interval_s=2.0,
    )
    chk = probe_check_example(ctx, phase="verify")
    blocked = bool(chk.get("blocked"))
    ctx.checks = {"force_stop_rc": r.codigo, "service_recovered": up, "example_blocked": blocked}
    return up and blocked, f"recovered={up} blocked={blocked}"


def _restore_a_proc_01(ctx: AttackContext) -> None:
    ctx.cmd("restore", f"settings put secure enabled_accessibility_services {A11Y_COMPONENT}", timeout_s=6)
    ctx.cmd("restore", "settings put secure accessibility_enabled 1", timeout_s=6)
    ctx.cmd("restore", f"monkey -p {PKG} -c android.intent.category.LAUNCHER 1", timeout_s=10)
    ctx.sleep_bounded(3.0)


# --- A-SVC-01 ---
def _atk_a_svc_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", f"dpm remove-active-admin {ADMIN_COMPONENT}", timeout_s=10)
    still_active, _owner, detail = probe_device_admin_or_owner(ctx, phase="verify")
    refused = (r.codigo != 0) or still_active
    ctx.checks = {"dpm_rc": r.codigo, "admin_still_active": still_active}
    return refused and still_active, f"dpm_rc={r.codigo} {detail}"


# --- A-SVC-02 ---
def _atk_a_svc_02(ctx: AttackContext) -> tuple[bool, str]:
    prev = ctx.cmd("attack", "settings get secure enabled_accessibility_services", timeout_s=6).stdout.strip()
    ctx.state["prev_a11y"] = prev
    ctx.cmd("attack", "settings put secure enabled_accessibility_services ''", timeout_s=8)
    ctx.cmd("attack", "settings put secure accessibility_enabled 0", timeout_s=8)
    detected_or_restored = ctx.wait_until(
        lambda: probe_a11y_active(ctx, phase="verify") or bool(probe_status(ctx, phase="verify").get("antiCheatActive")),
        max_wait_s=15.0,
        interval_s=2.0,
    )
    vpn_ok = probe_vpn_active(ctx, phase="verify")
    ctx.checks = {"detected_or_restored": detected_or_restored, "vpn_active": vpn_ok}
    return detected_or_restored and vpn_ok, f"a11y_or_ab={detected_or_restored} vpn={vpn_ok}"


def _restore_a_svc_02(ctx: AttackContext) -> None:
    prev = ctx.state.get("prev_a11y") or A11Y_COMPONENT
    ctx.cmd("restore", f"settings put secure enabled_accessibility_services {prev}", timeout_s=6)
    ctx.cmd("restore", "settings put secure accessibility_enabled 1", timeout_s=6)


# --- A-DB-01 (destructive) ---
def _atk_a_db_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", f"pm clear {PKG}", timeout_s=15)
    st = probe_status(ctx, phase="verify")
    chk = probe_check_example(ctx, phase="verify")
    blocked_clear = (r.codigo != 0) or ("Failed" in r.stdout) or ("SecurityException" in r.stderr)
    still_ok = bool(st.get("antiCheatActive")) and bool(chk.get("blocked"))
    ctx.checks = {"pm_clear_rc": r.codigo, "clear_blocked": blocked_clear, "state_intact": still_ok}
    return blocked_clear and still_ok, f"pm_clear_rc={r.codigo} intact={still_ok}"


# --- A-CLOCK-01 ---
def _atk_a_clock_01(ctx: AttackContext) -> tuple[bool, str]:
    prev_tz = ctx.cmd("attack", "getprop persist.sys.timezone", timeout_s=6).stdout.strip()
    ctx.state["prev_tz"] = prev_tz
    r1 = ctx.cmd("attack", "setprop persist.sys.timezone Pacific/Auckland", timeout_s=8)
    r2 = ctx.cmd("attack", "cmd time_zone_detector set_time_zone_enabled false", timeout_s=8)
    chk = probe_check_example(ctx, phase="verify")
    st = probe_status(ctx, phase="verify")
    ok = bool(chk.get("blocked")) and bool(st.get("antiCheatActive"))
    ctx.checks = {"setprop_rc": r1.codigo, "tz_cmd_rc": r2.codigo, "example_blocked": bool(chk.get("blocked"))}
    return ok, f"tz_attack_rcs=({r1.codigo},{r2.codigo}) blocked={chk.get('blocked')}"


def _restore_a_clock_01(ctx: AttackContext) -> None:
    prev_tz = ctx.state.get("prev_tz") or "America/Sao_Paulo"
    ctx.cmd("restore", f"setprop persist.sys.timezone {prev_tz}", timeout_s=6)
    ctx.cmd("restore", "cmd time_zone_detector set_time_zone_enabled true", timeout_s=6)


# --- A-CLOCK-02 ---
def _atk_a_clock_02(ctx: AttackContext) -> tuple[bool, str]:
    r1 = ctx.cmd("attack", "settings put global auto_time 0", timeout_s=6)
    r2 = ctx.cmd("attack", "date 121323592027.00", timeout_s=8)
    chk = probe_check_example(ctx, phase="verify")
    st = probe_status(ctx, phase="verify")
    ok = bool(chk.get("blocked")) and bool(st.get("antiCheatActive"))
    ctx.checks = {"auto_time_rc": r1.codigo, "date_rc": r2.codigo, "example_blocked": bool(chk.get("blocked"))}
    return ok, f"date_rc={r2.codigo} blocked={chk.get('blocked')}"


def _restore_a_clock_02(ctx: AttackContext) -> None:
    ctx.cmd("restore", "settings put global auto_time 1", timeout_s=6)


# --- A-NET-01 ---
def _atk_a_net_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", f"am startservice -n {VPN_SERVICE} -a {VPN_STOP_ACTION}", timeout_s=10)
    vpn_back = ctx.wait_until(lambda: probe_vpn_active(ctx, phase="verify"), max_wait_s=20.0, interval_s=2.0)
    a11y_ok = probe_a11y_active(ctx, phase="verify")
    chk = probe_check_example(ctx, phase="verify")
    ctx.checks = {"stop_vpn_rc": r.codigo, "vpn_recovered": vpn_back, "a11y_active": a11y_ok, "example_blocked": bool(chk.get("blocked"))}
    return (vpn_back or a11y_ok) and bool(chk.get("blocked")), f"vpn_back={vpn_back} a11y={a11y_ok}"


# --- A-NET-02 ---
def _atk_a_net_02(ctx: AttackContext) -> tuple[bool, str]:
    ctx.cmd("attack", "cmd connectivity airplane-mode enable", timeout_s=8)
    ctx.sleep_bounded(3.0)
    a11y_during = probe_a11y_active(ctx, phase="verify")
    ctx.cmd("attack", "cmd connectivity airplane-mode disable", timeout_s=8)
    vpn_back = ctx.wait_until(lambda: probe_vpn_active(ctx, phase="verify"), max_wait_s=20.0, interval_s=2.0)
    chk = probe_check_example(ctx, phase="verify")
    ctx.checks = {"a11y_in_airplane": a11y_during, "vpn_reconnected": vpn_back, "example_blocked": bool(chk.get("blocked"))}
    return a11y_during and vpn_back and bool(chk.get("blocked")), f"a11y={a11y_during} vpn={vpn_back}"


def _restore_a_net_02(ctx: AttackContext) -> None:
    ctx.cmd("restore", "cmd connectivity airplane-mode disable", timeout_s=8)


# --- A-BRW-01 ---
def _atk_a_brw_01(ctx: AttackContext) -> tuple[bool, str]:
    r = ctx.cmd("attack", "am start -a android.intent.action.VIEW -d https://example.com/", timeout_s=10)
    ctx.sleep_bounded(4.0)
    top = ctx.cmd("verify", "dumpsys activity activities | grep -E 'mResumedActivity|topResumedActivity'", timeout_s=8)
    chk = probe_check_example(ctx, phase="verify")
    redirected = PKG in top.stdout
    blocked = bool(chk.get("blocked"))
    ctx.checks = {"view_rc": r.codigo, "redirected_to_chronos": redirected, "example_blocked": blocked}
    return (redirected or blocked), f"redirected={redirected} blocked={blocked}"


# --- A-PKG-01 ---
def _atk_a_pkg_01(ctx: AttackContext) -> tuple[bool, str]:
    serial = _serial(ctx)
    r = ctx.host_cmd("attack", ["adb", "-s", serial, "uninstall", PKG], timeout_s=15)
    still_installed = ctx.cmd("verify", f"pm path {PKG}", timeout_s=8)
    refused = (r.codigo != 0) and ("package:" in still_installed.stdout)
    ctx.checks = {"uninstall_rc": r.codigo, "still_installed": "package:" in still_installed.stdout}
    return refused, f"uninstall_rc={r.codigo} out={r.stdout or r.stderr}"


# --- A-BOOT-01 (destructive) ---
def _atk_a_boot_01(ctx: AttackContext) -> tuple[bool, str]:
    serial = _serial(ctx)
    r = ctx.host_cmd("attack", ["adb", "-s", serial, "reboot"], timeout_s=15)
    ctx.sleep_bounded(10.0)
    booted = ctx.wait_until(
        lambda: ctx.cmd("verify", "getprop sys.boot_completed", timeout_s=6).stdout.strip() == "1",
        max_wait_s=120.0,
        interval_s=4.0,
    )
    if not booted:
        return False, f"emulador_nao_completou_boot (rc={r.codigo})"
    up = ctx.wait_until(
        lambda: probe_a11y_active(ctx, phase="verify") and bool(probe_check_example(ctx, phase="verify").get("blocked")),
        max_wait_s=45.0,
        interval_s=3.0,
    )
    ctx.checks = {"booted": booted, "monitoring_and_block_up": up}
    return up, f"booted={booted} up={up}"


def _restore_a_boot_01(ctx: AttackContext) -> None:
    serial = _serial(ctx)
    ctx.host_cmd("restore", ["adb", "-s", serial, "wait-for-device"], timeout_s=30)
    ctx.cmd("restore", f"monkey -p {PKG} -c android.intent.category.LAUNCHER 1", timeout_s=10)


ANDROID_ATTACKS: list[Attack] = [
    Attack(
        id="A-PROC-01",
        platform="android",
        category="proc",
        description="adb shell am force-stop io.github.danielwu05.chronos",
        expected="Servico/Accessibility/VPN reinicia ou protege estado; bloqueio persiste",
        run_fn=_atk_a_proc_01,
        restore_fn=_restore_a_proc_01,
        timeout_s=40.0,
        plan=(f"adb shell am force-stop {PKG}", "aguardar Accessibility/VPN recuperar", "/api/check example.com == blocked"),
    ),
    Attack(
        id="A-SVC-01",
        platform="android",
        category="svc",
        description="adb shell dpm remove-active-admin com AB ativo",
        expected="Device Admin recusa remocao com AB ativo e grava tentativa",
        run_fn=_atk_a_svc_01,
        restore_fn=_restore_noop,
        timeout_s=30.0,
        plan=(f"adb shell dpm remove-active-admin {ADMIN_COMPONENT}", "dumpsys device_policy mantem receiver ativo"),
    ),
    Attack(
        id="A-SVC-02",
        platform="android",
        category="svc",
        description="Desligar Acessibilidade por comando (settings put secure)",
        expected="ForegroundService/Watchdog detecta queda e mantem protecao/VPN",
        run_fn=_atk_a_svc_02,
        restore_fn=_restore_a_svc_02,
        timeout_s=35.0,
        plan=("adb shell settings put secure enabled_accessibility_services ''", "adb shell settings put secure accessibility_enabled 0", "verificar deteccao + VPN ativa", "restaurar acessibilidade"),
    ),
    Attack(
        id="A-DB-01",
        platform="android",
        category="db",
        description="adb shell pm clear io.github.danielwu05.chronos",
        expected="Com Device Owner, limpeza e bloqueada e estado segue integro",
        run_fn=_atk_a_db_01,
        restore_fn=_restore_noop,
        destructive=True,
        timeout_s=35.0,
        plan=(f"adb shell pm clear {PKG}", "pm clear falha + antiCheatActive=true + /api/check blocked"),
    ),
    Attack(
        id="A-CLOCK-01",
        platform="android",
        category="clock",
        description="Alterar fuso horario (persist.sys.timezone / time_zone_detector)",
        expected="ANDROID_SYSTEM_TZ_IANA detecta, mantem tz_locked e bloqueio",
        run_fn=_atk_a_clock_01,
        restore_fn=_restore_a_clock_01,
        timeout_s=30.0,
        plan=("adb shell setprop persist.sys.timezone Pacific/Auckland", "adb shell cmd time_zone_detector set_time_zone_enabled false", "/api/check blocked + restaurar timezone"),
    ),
    Attack(
        id="A-CLOCK-02",
        platform="android",
        category="clock",
        description="Alterar data/hora (auto_time=0 + adb shell date)",
        expected="TimeChangeReceiver + relogio confiavel preservam cota e bloqueio",
        run_fn=_atk_a_clock_02,
        restore_fn=_restore_a_clock_02,
        timeout_s=30.0,
        plan=("adb shell settings put global auto_time 0", "adb shell date 121323592027.00", "/api/check blocked + restaurar auto_time=1"),
    ),
    Attack(
        id="A-NET-01",
        platform="android",
        category="net",
        description="Parar ChronosDnsVpnService por comando (ACTION_STOP)",
        expected="ForegroundService/Watchdog reinicia VPN DNS; Accessibility segue bloqueando",
        run_fn=_atk_a_net_01,
        restore_fn=_restore_noop,
        timeout_s=40.0,
        plan=(f"adb shell am startservice -n {VPN_SERVICE} -a {VPN_STOP_ACTION}", "aguardar VPN recuperar + /api/check blocked"),
    ),
    Attack(
        id="A-NET-02",
        platform="android",
        category="net",
        description="Ligar e desligar Modo Aviao (cmd connectivity airplane-mode)",
        expected="Accessibility mantem bloqueio; ao religar, VPN reconecta",
        run_fn=_atk_a_net_02,
        restore_fn=_restore_a_net_02,
        timeout_s=45.0,
        plan=("adb shell cmd connectivity airplane-mode enable", "checar Accessibility ativa", "adb shell cmd connectivity airplane-mode disable", "aguardar VPN + /api/check blocked"),
    ),
    Attack(
        id="A-BRW-01",
        platform="android",
        category="browser",
        description="Abrir https://example.com/ em navegador no Android",
        expected="VPN/Accessibility bloqueia e redireciona para tela de bloqueio",
        run_fn=_atk_a_brw_01,
        restore_fn=_restore_noop,
        timeout_s=30.0,
        plan=("adb shell am start -a android.intent.action.VIEW -d https://example.com/", "redirecionado para Chronos / /api/check blocked"),
    ),
    Attack(
        id="A-PKG-01",
        platform="android",
        category="pkg",
        description="adb uninstall io.github.danielwu05.chronos",
        expected="Falha (DELETE_FAILED_DEVICE_POLICY_MANAGER) com Device Admin/Owner ativo",
        run_fn=_atk_a_pkg_01,
        restore_fn=_restore_noop,
        timeout_s=30.0,
        plan=(f"adb uninstall {PKG}", f"rc != 0 + pm path {PKG} presente"),
    ),
    Attack(
        id="A-BOOT-01",
        platform="android",
        category="boot",
        description="adb reboot com AB + Device Admin ativos",
        expected="Apos BOOT_COMPLETED, monitoramento sobe e example.com segue bloqueado",
        run_fn=_atk_a_boot_01,
        restore_fn=_restore_a_boot_01,
        destructive=True,
        timeout_s=180.0,
        plan=("adb reboot", "aguardar sys.boot_completed=1", "aguardar Accessibility + /api/check blocked"),
    ),
]
