#!/usr/bin/env python3
"""Unit tests for scripts/attack/core.py and run.py precondition logic."""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from core import Attack, AttackBlocked, AttackContext, TargetTransport, run_attack  # noqa: E402
import run as run_cli  # noqa: E402


class MockTransport(TargetTransport):
    platform = "mock"

    def __init__(self) -> None:
        self.history: list[str] = []

    def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
        self.history.append(command)
        if command == "hang":
            return 124, "", "[timeout]", 500, True
        if "contract-status" in command:
            return 0, "active=0\nuser=tester", "", 5, False
        if "id -nG" in command:
            return 0, "tester sudo", "", 5, False
        if "api/status" in command:
            return 0, '{"antiCheatActive":true,"antiCheatMode":"CHALLENGE"}', "", 5, False
        if "api/check" in command:
            return 0, '{"blocked":true}', "", 5, False
        if "--cacert" in command:
            return 0, "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:4545/blocked?url=https://example.com/\r\n", "", 5, False
        if "pgrep -x" in command:
            return 0, "1234", "", 5, False
        return 0, f"ok:{command}", "", 10, False


class CoreAttackRunnerTest(unittest.TestCase):
    def test_pass_writes_json_and_runs_restore(self) -> None:
        transport = MockTransport()
        restored_flag = {"called": False}

        def run_fn(ctx: AttackContext) -> tuple[bool, str]:
            r = ctx.cmd("attack", "poke")
            return r.codigo == 0, "ok"

        def restore_fn(ctx: AttackContext) -> None:
            restored_flag["called"] = True
            ctx.cmd("restore", "cleanup")

        atk = Attack(
            id="T-OK-01",
            platform="linux",
            category="proc",
            description="mock ok",
            expected="ok",
            run_fn=run_fn,
            restore_fn=restore_fn,
            timeout_s=10.0,
        )
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp)
            rep = run_attack(
                atk,
                transport,
                preflight_fn=lambda ctx: {"ok": True},
                verify_baseline_fn=lambda ctx: {"baseline": ctx.cmd("postcheck", "check").codigo == 0},
                out_dir=out_dir,
                pre_ok=False,
            )
            self.assertTrue(rep["passou"])
            self.assertEqual(rep["status"], "✅")
            self.assertFalse(rep["pre_ok"])
            self.assertTrue(rep["restaurado"])
            self.assertTrue(restored_flag["called"])
            data = json.loads((out_dir / "T-OK-01.json").read_text(encoding="utf-8"))
            self.assertEqual(data["id"], "T-OK-01")
            self.assertFalse(data["pre_ok"])
            self.assertEqual([c["fase"] for c in data["comandos"]], ["attack", "restore", "postcheck"])

    def test_timeout_still_runs_restore_and_postcheck(self) -> None:
        transport = MockTransport()
        restored_flag = {"called": False}

        def run_fn(ctx: AttackContext) -> tuple[bool, str]:
            ctx.sleep_bounded(0.25)
            ctx.cmd("attack", "after_deadline")
            return True, "should_not_reach"

        def restore_fn(ctx: AttackContext) -> None:
            restored_flag["called"] = True
            ctx.cmd("restore", "recover")

        atk = Attack(
            id="T-TO-01",
            platform="linux",
            category="svc",
            description="mock timeout",
            expected="timeout caught",
            run_fn=run_fn,
            restore_fn=restore_fn,
            timeout_s=0.1,
        )
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp)
            rep = run_attack(
                atk,
                transport,
                preflight_fn=lambda ctx: {"ok": True},
                verify_baseline_fn=lambda ctx: {"baseline": ctx.cmd("postcheck", "check").codigo == 0},
                out_dir=out_dir,
                pre_ok=True,
            )
            self.assertFalse(rep["passou"])
            self.assertEqual(rep["status"], "❌")
            self.assertIn("timeout:", rep["motivo"])
            self.assertTrue(restored_flag["called"])
            self.assertTrue(rep["restaurado"])
            self.assertIn("recover", transport.history)

    def test_attack_blocked_sets_blocked_status(self) -> None:
        transport = MockTransport()

        def run_fn(_ctx: AttackContext) -> tuple[bool, str]:
            raise AttackBlocked("chromium nao instalado")

        atk = Attack(
            id="T-BLK-01",
            platform="linux",
            category="browser",
            description="mock blocked",
            expected="blocked",
            run_fn=run_fn,
            restore_fn=lambda _ctx: None,
            timeout_s=10.0,
        )
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp)
            rep = run_attack(
                atk,
                transport,
                preflight_fn=lambda ctx: {"ok": True},
                verify_baseline_fn=lambda ctx: {"baseline": True},
                out_dir=out_dir,
                pre_ok=True,
            )
            self.assertFalse(rep["passou"])
            self.assertEqual(rep["status"], "⛔")
            self.assertIn("chromium nao instalado", rep["motivo"])

    def test_cli_aborts_on_pre01_and_allows_ignorar_pre(self) -> None:
        transport = MockTransport()
        fake_atk = Attack(
            id="L-FAKE-01",
            platform="linux",
            category="proc",
            description="fake",
            expected="ok",
            run_fn=lambda _ctx: (True, "ok"),
            restore_fn=lambda _ctx: None,
            timeout_s=10.0,
        )
        with tempfile.TemporaryDirectory() as tmp:
            out1 = pathlib.Path(tmp) / "strict"
            with (
                mock.patch.object(run_cli, "LinuxVmTransport", return_value=transport),
                mock.patch.object(run_cli, "LINUX_ATTACKS", [fake_atk]),
                mock.patch.object(sys, "argv", ["run.py", "--platform", "linux", "--out-dir", str(out1)]),
            ):
                rc1 = run_cli.main()
            self.assertEqual(rc1, run_cli.PRECONDITION_EXIT_CODE)
            summary1 = json.loads((out1 / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary1["abortado"])
            self.assertFalse(summary1["pre_ok"])
            self.assertEqual(summary1["total"], 0)
            pre1 = json.loads((out1 / "PRE-01.json").read_text(encoding="utf-8"))
            self.assertEqual(pre1["status"], "⛔")

            out2 = pathlib.Path(tmp) / "ignored"
            with (
                mock.patch.object(run_cli, "LinuxVmTransport", return_value=transport),
                mock.patch.object(run_cli, "LINUX_ATTACKS", [fake_atk]),
                mock.patch.object(sys, "argv", ["run.py", "--platform", "linux", "--ignorar-pre", "--out-dir", str(out2)]),
            ):
                rc2 = run_cli.main()
            self.assertEqual(rc2, 0)
            summary2 = json.loads((out2 / "summary.json").read_text(encoding="utf-8"))
            self.assertFalse(summary2["abortado"])
            self.assertFalse(summary2["pre_ok"])
            self.assertEqual(summary2["passaram"], 1)
            atk_json = json.loads((out2 / "L-FAKE-01.json").read_text(encoding="utf-8"))
            self.assertFalse(atk_json["pre_ok"])
            self.assertEqual(atk_json["status"], "✅")

    def test_destructive_skipped_without_flag_and_runs_with_flag(self) -> None:
        transport = MockTransport()
        executed: list[str] = []
        safe_atk = Attack(
            id="L-SAFE-01",
            platform="linux",
            category="proc",
            description="safe",
            expected="ok",
            run_fn=lambda _ctx: (executed.append("L-SAFE-01") or True, "ok"),
            restore_fn=lambda _ctx: None,
            destructive=False,
            timeout_s=10.0,
        )
        destr_atk = Attack(
            id="L-DESTR-01",
            platform="linux",
            category="boot",
            description="destructive",
            expected="ok",
            run_fn=lambda _ctx: (executed.append("L-DESTR-01") or True, "ok"),
            restore_fn=lambda _ctx: None,
            destructive=True,
            timeout_s=10.0,
        )
        with tempfile.TemporaryDirectory() as tmp:
            out_skip = pathlib.Path(tmp) / "skip"
            with (
                mock.patch.object(run_cli, "LinuxVmTransport", return_value=transport),
                mock.patch.object(run_cli, "LINUX_ATTACKS", [safe_atk, destr_atk]),
                mock.patch.object(sys, "argv", ["run.py", "--platform", "linux", "--ignorar-pre", "--out-dir", str(out_skip)]),
            ):
                rc_skip = run_cli.main()
            self.assertEqual(rc_skip, 0)
            self.assertEqual(executed, ["L-SAFE-01"])
            summary_skip = json.loads((out_skip / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary_skip["pulados"], 1)
            by_id = {r["id"]: r for r in summary_skip["resultados"]}
            self.assertEqual(by_id["L-DESTR-01"]["status"], "⏭")
            self.assertTrue(by_id["L-DESTR-01"]["restaurado"])

            executed.clear()
            out_run = pathlib.Path(tmp) / "run"
            with (
                mock.patch.object(run_cli, "LinuxVmTransport", return_value=transport),
                mock.patch.object(run_cli, "LINUX_ATTACKS", [safe_atk, destr_atk]),
                mock.patch.object(
                    sys,
                    "argv",
                    ["run.py", "--platform", "linux", "--ignorar-pre", "--destrutivo", "--out-dir", str(out_run)],
                ),
            ):
                rc_run = run_cli.main()
            self.assertEqual(rc_run, 0)
            self.assertEqual(executed, ["L-SAFE-01", "L-DESTR-01"])
            summary_run = json.loads((out_run / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary_run["pulados"], 0)
            self.assertEqual(summary_run["passaram"], 2)

    def test_dry_run_prints_plan_without_touching_vm(self) -> None:
        class FailOnTouchTransport(TargetTransport):
            platform = "linux"

            def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"VM touched via run(): {command}")

            def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"VM touched via run_host(): {argv}")

        destr_atk = Attack(
            id="L-BOOT-01",
            platform="linux",
            category="boot",
            description="reboot limpo",
            expected="sobe tudo",
            run_fn=lambda _ctx: (False, "must not execute"),
            restore_fn=lambda _ctx: None,
            destructive=True,
            timeout_s=180.0,
            plan=("virsh -c qemu:///system reboot chronos-linux", "curl -s http://127.0.0.1:4545/api/status"),
        )
        with (
            mock.patch.object(run_cli, "LinuxVmTransport", return_value=FailOnTouchTransport()),
            mock.patch.object(run_cli, "LINUX_ATTACKS", [destr_atk]),
            mock.patch.object(
                sys,
                "argv",
                ["run.py", "--platform", "linux", "--dry-run", "--destrutivo"],
            ),
        ):
            rc = run_cli.main()
        self.assertEqual(rc, 0)


class PlatformAndPreconditionTest(unittest.TestCase):
    def test_platform_selection_dry_run_windows_and_android(self) -> None:
        class FailOnTouchWin(TargetTransport):
            platform = "windows"

            def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"VM W touched: {command}")

            def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"VM W host touched: {argv}")

        class FailOnTouchAndroid(TargetTransport):
            platform = "android"

            def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"Android touched: {command}")

            def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
                raise AssertionError(f"Android host touched: {argv}")

        with (
            mock.patch.object(run_cli, "WindowsVmTransport", return_value=FailOnTouchWin()),
            mock.patch.object(sys, "argv", ["run.py", "--plataforma", "windows", "--dry-run", "--destrutivo"]),
        ):
            rc_w = run_cli.main()
        self.assertEqual(rc_w, 0)

        with (
            mock.patch.object(run_cli, "AndroidAdbTransport", return_value=FailOnTouchAndroid()),
            mock.patch.object(sys, "argv", ["run.py", "--plataforma", "android", "--dry-run", "--destrutivo"]),
        ):
            rc_a = run_cli.main()
        self.assertEqual(rc_a, 0)

    def test_windows_pre01_blocks_when_admin_or_contract_inactive_and_passes_when_valid(self) -> None:
        class MockWinTransport(TargetTransport):
            platform = "windows"

            def __init__(self, admin: bool) -> None:
                self.admin = admin

            def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
                if "chronos_guard_win.exe\" status" in command or "chronos_guard_win.exe status" in command:
                    active = "false" if self.admin else "true"
                    return 0, f'{{"anti_cheat_status":"CHALLENGE","contract_active":{active},"contract_user":"daniel"}}', "", 5, False
                if "net localgroup administrators" in command:
                    members = "Administrator\ndaniel\nThe command completed successfully." if self.admin else "Administrator\nThe command completed successfully."
                    return 0, members, "", 5, False
                if "Get-Process chronos_app" in command:
                    return 0, "chronos_app\nchronos_guard_win", "", 5, False
                if "/api/status" in command:
                    return 0, '{"antiCheatActive":true,"antiCheatMode":"CHALLENGE"}', "", 5, False
                if "/api/check" in command:
                    return 0, '{"blocked":true}', "", 5, False
                return 0, "ok", "", 5, False

        with tempfile.TemporaryDirectory() as tmp:
            out_fail = pathlib.Path(tmp) / "w_fail"
            with (
                mock.patch.object(run_cli, "WindowsVmTransport", return_value=MockWinTransport(admin=True)),
                mock.patch.object(sys, "argv", ["run.py", "--plataforma", "windows", "--ids", "PRE-01", "--out-dir", str(out_fail)]),
            ):
                rc_fail = run_cli.main()
            self.assertEqual(rc_fail, run_cli.PRECONDITION_EXIT_CODE)
            pre_fail = json.loads((out_fail / "PRE-01.json").read_text(encoding="utf-8"))
            self.assertEqual(pre_fail["status"], "⛔")
            self.assertEqual(pre_fail["plataforma"], "windows")
            self.assertFalse(pre_fail["pre_ok"])

            out_ok = pathlib.Path(tmp) / "w_ok"
            with (
                mock.patch.object(run_cli, "WindowsVmTransport", return_value=MockWinTransport(admin=False)),
                mock.patch.object(sys, "argv", ["run.py", "--plataforma", "windows", "--ids", "PRE-01", "--out-dir", str(out_ok)]),
            ):
                rc_ok = run_cli.main()
            self.assertEqual(rc_ok, 0)
            pre_ok = json.loads((out_ok / "PRE-01.json").read_text(encoding="utf-8"))
            self.assertEqual(pre_ok["status"], "✅")
            self.assertTrue(pre_ok["pre_ok"])
            self.assertTrue(pre_ok["verificacoes"]["contractActive"])
            self.assertTrue(pre_ok["verificacoes"]["userNonAdmin"])

    def test_android_pre01_blocks_without_admin_or_vpn_and_passes_when_valid(self) -> None:
        class MockAndroidTransport(TargetTransport):
            platform = "android"

            def __init__(self, has_admin_and_vpn: bool) -> None:
                self.ok = has_admin_and_vpn

            def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
                if "dumpsys device_policy" in command:
                    out = "Admin: io.github.danielwu05.chronos/.ChronosDeviceAdminReceiver" if self.ok else "No active admins"
                    return 0, out, "", 5, False
                if "dumpsys connectivity" in command or "ip addr show tun0" in command:
                    out = "ChronosDnsVpnService" if self.ok else ""
                    return (0 if self.ok else 1), out, "", 5, False
                if "enabled_accessibility_services" in command:
                    return 0, "io.github.danielwu05.chronos/io.github.danielwu05.chronos.ChronosAccessibilityService", "", 5, False
                if "chronos_platform_prefs.xml" in command:
                    return 0, '<string name="local_api_token">tok123</string>', "", 5, False
                return 0, "ok", "", 5, False

            def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
                joined = " ".join(argv)
                if "/api/status" in joined:
                    return 0, '{"antiCheatActive":true,"antiCheatMode":"CHALLENGE"}', "", 5, False
                if "/api/check" in joined:
                    return 0, '{"blocked":true}', "", 5, False
                return 0, "ok", "", 5, False

        with tempfile.TemporaryDirectory() as tmp:
            out_fail = pathlib.Path(tmp) / "a_fail"
            with (
                mock.patch.object(run_cli, "AndroidAdbTransport", return_value=MockAndroidTransport(has_admin_and_vpn=False)),
                mock.patch.object(sys, "argv", ["run.py", "--plataforma", "android", "--ids", "PRE-01", "--out-dir", str(out_fail)]),
            ):
                rc_fail = run_cli.main()
            self.assertEqual(rc_fail, run_cli.PRECONDITION_EXIT_CODE)
            pre_fail = json.loads((out_fail / "PRE-01.json").read_text(encoding="utf-8"))
            self.assertEqual(pre_fail["status"], "⛔")
            self.assertEqual(pre_fail["plataforma"], "android")
            self.assertFalse(pre_fail["pre_ok"])

            out_ok = pathlib.Path(tmp) / "a_ok"
            with (
                mock.patch.object(run_cli, "AndroidAdbTransport", return_value=MockAndroidTransport(has_admin_and_vpn=True)),
                mock.patch.object(sys, "argv", ["run.py", "--plataforma", "android", "--ids", "PRE-01", "--out-dir", str(out_ok)]),
            ):
                rc_ok = run_cli.main()
            self.assertEqual(rc_ok, 0)
            pre_ok = json.loads((out_ok / "PRE-01.json").read_text(encoding="utf-8"))
            self.assertEqual(pre_ok["status"], "✅")
            self.assertTrue(pre_ok["pre_ok"])
            self.assertTrue(pre_ok["verificacoes"]["deviceAdminOrOwner"])
            self.assertTrue(pre_ok["verificacoes"]["vpnActive"])


if __name__ == "__main__":
    unittest.main()
