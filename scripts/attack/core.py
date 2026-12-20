#!/usr/bin/env python3
"""Core runner, transport abstractions, timeout enforcement, restore, and JSON reporting."""

from __future__ import annotations

import dataclasses
import datetime as dt
import json
import pathlib
import subprocess
import time
from typing import Any, Callable


class AttackTimeoutError(TimeoutError):
    """Raised when an attack exceeds its per-attack deadline."""


class AttackBlocked(Exception):
    """Ambiente/pré-requisito ausente: o ataque não pôde ser executado (status ⛔, não é bug do app)."""


@dataclasses.dataclass
class CmdResult:
    """Result of a single executed target command."""

    fase: str
    cmd: str
    codigo: int
    stdout: str
    stderr: str
    duracao_ms: int
    timeout: bool = False

    def to_dict(self) -> dict[str, Any]:
        return dataclasses.asdict(self)


class TargetTransport:
    """Abstract command transport for a target platform (Linux VM, Windows VM, Android)."""

    platform: str = "unknown"

    def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
        raise NotImplementedError

    def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
        raise NotImplementedError("run_host nao suportado neste transporte")


class LinuxVmTransport(TargetTransport):
    """Executes commands on the Linux release VM via scripts/vm-linux-run.sh ssh."""

    platform = "linux"

    def __init__(self, repo_root: pathlib.Path) -> None:
        self.repo_root = repo_root
        self.vm_script = repo_root / "scripts" / "vm-linux-run.sh"

    def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                ["bash", str(self.vm_script), "ssh", command],
                capture_output=True,
                text=True,
                timeout=hard_timeout,
                cwd=str(self.repo_root),
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True

    def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                argv,
                capture_output=True,
                text=True,
                timeout=hard_timeout,
                cwd=str(self.repo_root),
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True


class WindowsVmTransport(TargetTransport):
    """Executes commands on the Windows release VM via SSH (daniel@192.168.122.64) and host virsh/vc."""

    platform = "windows"

    def __init__(self, repo_root: pathlib.Path, ssh_host: str = "") -> None:
        import os

        self.repo_root = repo_root
        self.ssh_host = ssh_host or os.environ.get("VC_VM_SSH", "daniel@192.168.122.64")
        self.vc_script = repo_root / ".claude" / "skills" / "verify-chronos" / "bin" / "vc-windows"

    def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                [
                    "ssh",
                    "-o",
                    "LogLevel=ERROR",
                    "-o",
                    "ConnectTimeout=5",
                    "-o",
                    "BatchMode=yes",
                    self.ssh_host,
                    command,
                ],
                capture_output=True,
                text=True,
                timeout=hard_timeout,
                cwd=str(self.repo_root),
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True

    def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                argv,
                capture_output=True,
                text=True,
                timeout=hard_timeout,
                cwd=str(self.repo_root),
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True


class AndroidAdbTransport(TargetTransport):
    """Executes commands on the Android emulator/device via adb."""

    platform = "android"

    def __init__(self, serial: str = "") -> None:
        import os

        self.serial = serial or os.environ.get("ANDROID_SERIAL", "emulator-5556")

    def run(self, command: str, timeout_s: float = 20.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                ["adb", "-s", self.serial, "shell", command],
                capture_output=True,
                text=True,
                timeout=hard_timeout,
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True

    def run_host(self, argv: list[str], timeout_s: float = 15.0) -> tuple[int, str, str, int, bool]:
        t0 = time.monotonic()
        hard_timeout = max(2.0, float(timeout_s))
        try:
            proc = subprocess.run(
                argv,
                capture_output=True,
                text=True,
                timeout=hard_timeout,
            )
            dur = int((time.monotonic() - t0) * 1000)
            return proc.returncode, proc.stdout, proc.stderr, dur, False
        except subprocess.TimeoutExpired as exc:
            dur = int((time.monotonic() - t0) * 1000)
            out = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            err = exc.stderr.decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return 124, out, err + "\n[timeout]", dur, True


class AttackContext:
    """Execution context tracking command logs, shared state, and per-attack time budget."""

    def __init__(self, transport: TargetTransport, timeout_s: float) -> None:
        self.transport = transport
        self.timeout_s = float(timeout_s)
        self.started_mono = time.monotonic()
        self.deadline_mono = self.started_mono + self.timeout_s
        self.commands: list[CmdResult] = []
        self.state: dict[str, Any] = {}
        self.checks: dict[str, Any] = {}

    def remaining_s(self) -> float:
        rem = self.deadline_mono - time.monotonic()
        if rem <= 0:
            raise AttackTimeoutError(f"Ataque excedeu o limite de {self.timeout_s:.0f}s")
        return rem

    def cmd(self, phase: str, command: str, timeout_s: float = 15.0) -> CmdResult:
        if phase in ("restore", "postcheck"):
            eff_timeout = max(5.0, float(timeout_s))
        else:
            rem = self.remaining_s()
            eff_timeout = min(float(timeout_s), max(2.0, rem))
        rc, out, err, dur_ms, timed_out = self.transport.run(command, timeout_s=eff_timeout)
        rec = CmdResult(
            fase=phase,
            cmd=command,
            codigo=rc,
            stdout=out.strip(),
            stderr=err.strip(),
            duracao_ms=dur_ms,
            timeout=timed_out,
        )
        self.commands.append(rec)
        return rec

    def host_cmd(self, phase: str, argv: list[str], timeout_s: float = 15.0) -> CmdResult:
        if phase in ("restore", "postcheck"):
            eff_timeout = max(5.0, float(timeout_s))
        else:
            rem = self.remaining_s()
            eff_timeout = min(float(timeout_s), max(2.0, rem))
        rc, out, err, dur_ms, timed_out = self.transport.run_host(argv, timeout_s=eff_timeout)
        rec = CmdResult(
            fase=phase,
            cmd=" ".join(argv),
            codigo=rc,
            stdout=out.strip(),
            stderr=err.strip(),
            duracao_ms=dur_ms,
            timeout=timed_out,
        )
        self.commands.append(rec)
        return rec

    def sleep_bounded(self, seconds: float) -> None:
        rem = self.remaining_s()
        time.sleep(min(seconds, max(0.0, rem)))

    def wait_until(
        self,
        predicate: Callable[[], bool],
        max_wait_s: float,
        interval_s: float = 1.5,
    ) -> bool:
        end_mono = min(self.deadline_mono, time.monotonic() + max_wait_s)
        while True:
            if predicate():
                return True
            now = time.monotonic()
            if now >= end_mono:
                return False
            self.remaining_s()
            time.sleep(min(interval_s, max(0.1, end_mono - now)))


@dataclasses.dataclass
class Attack:
    """Definition of a single anti-cheat resilience test."""

    id: str
    platform: str
    category: str
    description: str
    expected: str
    run_fn: Callable[[AttackContext], tuple[bool, str]]
    restore_fn: Callable[[AttackContext], None]
    destructive: bool = False
    timeout_s: float = 45.0
    plan: tuple[str, ...] = ()


def run_attack(
    attack: Attack,
    transport: TargetTransport,
    preflight_fn: Callable[[AttackContext], dict[str, Any]],
    verify_baseline_fn: Callable[[AttackContext], dict[str, bool]],
    out_dir: pathlib.Path,
    timeout_override: float | None = None,
    pre_ok: bool | None = None,
) -> dict[str, Any]:
    """Executes one attack with preflight, hard deadline, guaranteed restore, and JSON output.

    `pre_ok` = resultado do PRE-01 (AB + contrato); gravado no JSON (False quando rodado com --ignorar-pre).
    """
    limit_s = float(timeout_override if timeout_override is not None else attack.timeout_s)
    ctx = AttackContext(transport=transport, timeout_s=limit_s)
    started_iso = dt.datetime.now().astimezone().isoformat(timespec="seconds")

    precheck: dict[str, Any] = {}
    passed = False
    reason = ""
    restored = False
    blocked = False
    post_checks: dict[str, bool] = {}

    try:
        precheck = preflight_fn(ctx)
        if not precheck.get("ok", False):
            passed = False
            blocked = True
            reason = f"preflight_falhou: {precheck.get('motivo', 'ambiente fora do baseline')}"
        else:
            passed, reason = attack.run_fn(ctx)
    except AttackBlocked as exc:
        passed = False
        blocked = True
        reason = f"ambiente: {exc}"
    except AttackTimeoutError as exc:
        passed = False
        reason = f"timeout: {exc}"
    except Exception as exc:  # noqa: BLE001
        passed = False
        reason = f"erro_executor: {type(exc).__name__}: {exc}"
    finally:
        try:
            attack.restore_fn(ctx)
        except Exception as exc:  # noqa: BLE001
            reason = f"{reason}; erro_restore: {exc}" if reason else f"erro_restore: {exc}"
        try:
            post_checks = verify_baseline_fn(ctx)
            restored = all(bool(v) for v in post_checks.values()) and bool(post_checks)
        except Exception as exc:  # noqa: BLE001
            post_checks = {"erro": False}
            restored = False
            reason = f"{reason}; erro_poscheck: {exc}" if reason else f"erro_poscheck: {exc}"

    merged_checks = {**ctx.checks, **post_checks}
    duration_ms = int((time.monotonic() - ctx.started_mono) * 1000)

    report = {
        "id": attack.id,
        "plataforma": attack.platform,
        "categoria": attack.category,
        "descricao": attack.description,
        "esperado": attack.expected,
        "destrutivo": attack.destructive,
        "status": "⛔" if blocked else ("✅" if passed else "❌"),
        "pre_ok": pre_ok,
        "passou": bool(passed),
        "motivo": reason,
        "hora": started_iso,
        "duracao_ms": duration_ms,
        "limite_s": limit_s,
        "precheck": precheck,
        "verificacoes": merged_checks,
        "restaurado": bool(restored),
        "comandos": [c.to_dict() for c in ctx.commands],
    }

    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / f"{attack.id}.json"
    out_file.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report
