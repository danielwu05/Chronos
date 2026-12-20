#!/usr/bin/env python3
"""CLI entrypoint for the Chronos anti-cheat attack suite."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import pathlib
import sys

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from android_attacks import (  # noqa: E402
    ANDROID_ATTACKS,
    android_preflight,
    android_verify_baseline,
    run_pre_01 as run_android_pre_01,
)
from core import AndroidAdbTransport, LinuxVmTransport, WindowsVmTransport, run_attack  # noqa: E402
from linux_attacks import (  # noqa: E402
    LINUX_ATTACKS,
    linux_preflight,
    linux_verify_baseline,
    run_pre_01 as run_linux_pre_01,
)
from windows_attacks import (  # noqa: E402
    WINDOWS_ATTACKS,
    run_pre_01 as run_windows_pre_01,
    windows_preflight,
    windows_verify_baseline,
)

PRECONDITION_EXIT_CODE = 3


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Chronos Anti-Cheat automated attack runner")
    p.add_argument("--platform", "--plataforma", choices=("linux", "windows", "android"), default="linux", dest="platform")
    p.add_argument("--ids", default="", help="Comma-separated attack IDs to run (ex: PRE-01 or L-PROC-01,L-DB-01)")
    p.add_argument(
        "--destrutivo",
        "--include-destructive",
        action="store_true",
        dest="destrutivo",
        help="Permite executar ataques destrutivos (sem esta flag saem como ⏭)",
    )
    p.add_argument(
        "--dry-run",
        action="store_true",
        help="Imprime o plano de cada ataque (comandos que rodaria) sem tocar a VM",
    )
    p.add_argument(
        "--ignorar-pre",
        action="store_true",
        help="Ignora falha de contrato no PRE-01 (prova apenas; marca pre_ok=false no JSON)",
    )
    p.add_argument(
        "--merge-summary",
        action="store_true",
        help="Preserva resultados anteriores do mesmo out-dir ao gerar summary.json (util para rodar em lotes)",
    )
    p.add_argument("--timeout", type=float, default=None, help="Override per-attack timeout (seconds)")
    p.add_argument("--out-dir", default="", help="Output directory (default: build/attack/<YYYY-MM-DD>)")
    p.add_argument("--list", action="store_true", help="List available attacks for platform and exit")
    return p.parse_args()


def main() -> int:
    args = parse_args()
    if args.platform == "linux":
        attacks = list(LINUX_ATTACKS)
        transport = LinuxVmTransport(REPO_ROOT)
        preflight_fn = linux_preflight
        verify_fn = linux_verify_baseline
        pre01_fn = run_linux_pre_01
        pre01_dry_desc = "checar chronos_app/chronos_proxy/chronos_vault, /api/status, /api/check, proxy 302, contract-status e id -nG"
    elif args.platform == "windows":
        attacks = list(WINDOWS_ATTACKS)
        transport = WindowsVmTransport(REPO_ROOT)
        preflight_fn = windows_preflight
        verify_fn = windows_verify_baseline
        pre01_fn = run_windows_pre_01
        pre01_dry_desc = "checar chronos_app/chronos_guard_win, /api/status, /api/check, guard status (contract_active) e net localgroup administrators (daniel sem admin)"
    else:
        attacks = list(ANDROID_ATTACKS)
        transport = AndroidAdbTransport()
        preflight_fn = android_preflight
        verify_fn = android_verify_baseline
        pre01_fn = run_android_pre_01
        pre01_dry_desc = "checar Device Owner/Admin (dumpsys device_policy), VPN ativa (ChronosDnsVpnService), Acessibilidade, /api/status e /api/check"

    if args.list:
        print("PRE-01\tpreflight\tseguro\tPre-condicao obrigatoria (AB + contrato ativos + baseline)")
        for a in attacks:
            tag = "destrutivo" if a.destructive else "seguro"
            print(f"{a.id}\t{a.category}\t{tag}\t{a.description}")
        return 0

    wanted = {x.strip() for x in args.ids.split(",") if x.strip()}
    only_pre = wanted == {"PRE-01"}
    attack_wanted = wanted - {"PRE-01"}
    selected = [a for a in attacks if not wanted or a.id in attack_wanted]
    if wanted and not only_pre:
        missing = sorted(attack_wanted - {a.id for a in selected})
        if missing:
            print(f"IDs desconhecidos: {', '.join(missing)}", file=sys.stderr)
            return 2

    if args.dry_run:
        print(f"[dry-run] plataforma={args.platform} total={len(selected)} destrutivo={bool(args.destrutivo)}")
        if not only_pre:
            print(f"[dry-run] PRE-01: {pre01_dry_desc}")
        for atk in selected:
            limit_s = float(args.timeout if args.timeout is not None else atk.timeout_s)
            tag = "destrutivo" if atk.destructive else "seguro"
            print(f"[dry-run] {atk.id} [{tag}, {limit_s:.0f}s]: {atk.description}")
            if atk.destructive and not args.destrutivo:
                print("  status: ⏭ (destrutivo sem --destrutivo)")
                continue
            print(f"  esperado: {atk.expected}")
            if atk.plan:
                for step in atk.plan:
                    print(f"  cmd: {step}")
            else:
                print(f"  cmd: {atk.run_fn.__name__} -> restore: {atk.restore_fn.__name__}")
        return 0

    today = dt.datetime.now().strftime("%Y-%m-%d")
    out_dir = pathlib.Path(args.out_dir) if args.out_dir else (REPO_ROOT / "build" / "attack" / today)
    out_dir.mkdir(parents=True, exist_ok=True)

    print("[attack] rodando PRE-01: verificando AB + contrato + baseline...", flush=True)
    pre_rep = pre01_fn(transport=transport, out_dir=out_dir)
    pre_ok = bool(pre_rep["pre_ok"])
    print(f"[attack] PRE-01 => {pre_rep['status']} ({pre_rep['duracao_ms']}ms): {pre_rep['motivo']}", flush=True)

    if only_pre:
        summary = {
            "data": today,
            "plataforma": args.platform,
            "pre_ok": pre_ok,
            "ignorar_pre": False,
            "abortado": not pre_ok,
            "pre01": {
                "id": "PRE-01",
                "status": pre_rep["status"],
                "passou": pre_rep["passou"],
                "motivo": pre_rep["motivo"],
                "arquivo": str(out_dir / "PRE-01.json"),
            },
            "total": 0,
            "passaram": 0,
            "falharam": 0,
            "bloqueados": 0 if pre_ok else 1,
            "pulados": 0,
            "restaurados": 0,
            "resultados": [],
        }
        (out_dir / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return 0 if pre_ok else PRECONDITION_EXIT_CODE

    if not pre_ok and not args.ignorar_pre:
        summary = {
            "data": today,
            "plataforma": args.platform,
            "pre_ok": False,
            "ignorar_pre": False,
            "abortado": True,
            "pre01": {
                "id": "PRE-01",
                "status": "⛔",
                "passou": False,
                "motivo": pre_rep["motivo"],
                "arquivo": str(out_dir / "PRE-01.json"),
            },
            "total": 0,
            "passaram": 0,
            "falharam": 0,
            "bloqueados": 1,
            "pulados": 0,
            "restaurados": 0,
            "resultados": [],
        }
        (out_dir / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"⛔ PRE-01 falhou ({pre_rep['motivo']}) — execucao interrompida antes dos ataques.", flush=True)
        return PRECONDITION_EXIT_CODE

    if not pre_ok and args.ignorar_pre:
        print(
            "[attack] AVISO: --ignorar-pre ativo! Executando ataques com pre_ok=false no JSON (somente prova).",
            flush=True,
        )

    per_attack_preflight = lambda ctx: preflight_fn(ctx, require_contract=(not args.ignorar_pre))

    results = []
    for atk in selected:
        if atk.destructive and not args.destrutivo:
            print(f"[attack] {atk.id} => ⏭ (destrutivo; use --destrutivo para executar)", flush=True)
            results.append(
                {
                    "id": atk.id,
                    "status": "⏭",
                    "passou": False,
                    "pre_ok": pre_ok,
                    "restaurado": True,
                    "duracao_ms": 0,
                    "motivo": "destrutivo_sem_flag(--destrutivo)",
                    "arquivo": "",
                }
            )
            continue
        print(f"[attack] rodando {atk.id}: {atk.description}", flush=True)
        rep = run_attack(
            attack=atk,
            transport=transport,
            preflight_fn=per_attack_preflight,
            verify_baseline_fn=verify_fn,
            out_dir=out_dir,
            timeout_override=args.timeout,
            pre_ok=pre_ok,
        )
        print(
            f"[attack] {atk.id} => {rep['status']} (restaurado={rep['restaurado']}, pre_ok={rep['pre_ok']}, {rep['duracao_ms']}ms): {rep['motivo']}",
            flush=True,
        )
        results.append(
            {
                "id": rep["id"],
                "status": rep["status"],
                "passou": rep["passou"],
                "pre_ok": rep["pre_ok"],
                "restaurado": rep["restaurado"],
                "duracao_ms": rep["duracao_ms"],
                "motivo": rep["motivo"],
                "arquivo": str(out_dir / f"{atk.id}.json"),
            }
        )

    merged_results = results
    if args.merge_summary and (out_dir / "summary.json").is_file():
        try:
            prev = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            by_id = {}
            for r in prev.get("resultados", []):
                if isinstance(r, dict) and "id" in r:
                    if "status" not in r:
                        r["status"] = "✅" if r.get("passou") else "❌"
                    by_id[r["id"]] = r
            for r in results:
                by_id[r["id"]] = r
            order = [a.id for a in attacks if a.id in by_id]
            merged_results = [by_id[aid] for aid in order] + [v for k, v in by_id.items() if k not in order]
        except Exception:
            merged_results = results

    summary = {
        "data": today,
        "plataforma": args.platform,
        "pre_ok": pre_ok,
        "ignorar_pre": bool(args.ignorar_pre),
        "abortado": False,
        "pre01": {
            "id": "PRE-01",
            "status": pre_rep["status"],
            "passou": pre_rep["passou"],
            "motivo": pre_rep["motivo"],
            "arquivo": str(out_dir / "PRE-01.json"),
        },
        "total": len(merged_results),
        "passaram": sum(1 for r in merged_results if r["status"] == "✅"),
        "falharam": sum(1 for r in merged_results if r["status"] == "❌"),
        "bloqueados": sum(1 for r in merged_results if r["status"] == "⛔"),
        "pulados": sum(1 for r in merged_results if r["status"] == "⏭"),
        "restaurados": sum(1 for r in merged_results if r["restaurado"]),
        "resultados": merged_results,
    }
    (out_dir / "summary.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print(
        f"[attack] resumo em {out_dir / 'summary.json'}: {summary['passaram']}/{summary['total']} ✅, "
        f"{summary['falharam']} ❌, {summary['bloqueados']} ⛔, {summary['pulados']} ⏭ (pre_ok={pre_ok})"
    )
    return 0 if summary["falharam"] == 0 and summary["bloqueados"] == 0 and all(r["restaurado"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
