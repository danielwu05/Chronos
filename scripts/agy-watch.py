#!/usr/bin/env python3
"""Vigia de um agy lançado por agy-run.sh. Lê o banco da conversa (~/.gemini/antigravity-cli/conversations/<id>.db)
a cada 30 s e age quando o agy fica parado:
  - TRAVADO: nenhum passo novo em STALL s (LONG s se o último comando é build/teste) -> mata e retoma a conversa com aviso;
  - LOOP: o mesmo comando (fora capturas/consultas) 5x entre os últimos 8 -> mata e retoma mandando parar de repetir;
  - NEGADO: morreu com "auto-denied" -> registra o comando em build/agy/negados.txt e retoma pedindo outro caminho;
  - SEM RELATÓRIO: terminou sem mexer no handoff -> retoma pedindo o relatório.
Máximo de MAX retomadas; depois status ESCALAR (o Claude decide). Status de 1 linha em build/agy/<nome>.status.
"""
import glob, os, re, signal, sqlite3, subprocess, sys, time

ROOT = "/home/dwu/Downloads/Faculdade/misc/chronos"
S = f"{ROOT}/build/agy"
D = os.path.expanduser("~/.gemini/antigravity-cli/conversations")
STALL, LONG, MAX, POLL = 600, 1800, 2, 30
POLL_CMD = re.compile(r"wait\.sh|vshot|vc (android |windows )?(snap|api|doctor)|screencap|uiautomator|/api/|devclock|curl|sleep|grim|lat\.py|vm\.py")
LONG_CMD = re.compile(r"flutter (test|build|analyze)|cargo (test|build|check)|gradlew|vc (android |windows )?(build|installer)|vm-windows-run")
N = sys.argv[1]
rd = lambda k, d="": open(f"{S}/{N}.{k}").read().strip() if os.path.exists(f"{S}/{N}.{k}") else d
wr = lambda k, v: open(f"{S}/{N}.{k}", "w").write(str(v))


def status(msg, notify=False):
    line = f"{time.strftime('%H:%M:%S')} {msg}"
    wr("status", line + "\n"); print(line, flush=True)
    if notify:
        subprocess.run(["notify-send", "-a", "agy-watch", f"agy {N}", msg], stderr=subprocess.DEVNULL)


def alive(pid):
    try:
        st = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0]
        return st != "Z"  # zumbi = morto
    except OSError: return False


def find_conv(handoff, start):
    for f in sorted(glob.glob(D + "/*.db"), key=os.path.getmtime, reverse=True):
        if os.path.getctime(f) < start - 5: continue
        try:
            c = sqlite3.connect(f"file:{f}?mode=ro", uri=True)
            head = b"".join(p or b"" for (p,) in c.execute("select step_payload from steps order by idx limit 3"))
        except sqlite3.Error: continue
        if f"leia {handoff}".encode() in head:
            claimed = [open(x).read().strip() for x in glob.glob(f"{S}/*.conv") if not x.endswith(f"/{N}.conv")]
            cid = os.path.basename(f)[:-3]
            if cid not in claimed: return cid
    return None


def steps(cid):
    c = sqlite3.connect(f"file:{D}/{cid}.db?mode=ro", uri=True)
    out = []
    for idx, typ, st, p in c.execute("select idx,step_type,status,step_payload from steps order by idx"):
        m = re.search(rb'"CommandLine":"((?:[^"\\]|\\.)*)"', p or b"")
        # cada comando aparece 2x (tipo 15 = pedido, 132 = execução): conta só a execução
        out.append((idx, st, m.group(1).decode("utf-8", "replace") if m and typ == 132 else ""))
    return out


def has_report(handoff, mtime0):
    """Relatório = o handoff mudou desde o início E o topo (30 linhas) tem 'Relatório' ou 'Resultado' com ✅/❌/⛔."""
    f = f"{ROOT}/{handoff}"
    if os.path.getmtime(f) <= mtime0: return False
    top = "".join(open(f, errors="replace").readlines()[:30])
    return bool(re.search(r"Relat[óo]rio|Resultado", top)) and any(x in top for x in "✅❌⛔")


def kill(pid):
    try: os.killpg(pid, signal.SIGTERM)
    except OSError: pass
    time.sleep(5)
    try: os.killpg(pid, signal.SIGKILL)
    except OSError: pass


FALLBACK = "claude-sonnet-5-5-high"


def wr_global(name, v):
    open(f"{S}/{name}", "w").write(str(v))


def resume(cid, why, msg):
    r = int(rd("retries", "0")) + 1
    if r > MAX:
        status(f"ESCALAR: {why} (já retomado {MAX}x) — o Claude decide", notify=True); sys.exit(0)
    wr("retries", r)
    status(f"RETOMANDO {r}/{MAX}: {why}", notify=True)
    open(f"{S}/{N}.log", "a").write(f"\n[agy-watch] retomada {r}: {why}\n")
    p = subprocess.Popen(["setsid", "bash", "-c", f"echo $$ > '{S}/{N}.pid'; cd '{ROOT}'; exec agy --conversation {cid} "
                          f"--mode accept-edits --model '{rd('model')}' --settings scripts/agy-settings.json -p \"$0\"", msg],
                         stdout=open(f"{S}/{N}.log", "a"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
    time.sleep(2); return int(rd("pid"))


def main():
    handoff, start = rd("handoff"), int(rd("start", "0"))
    pid = int(rd("pid")); cid = rd("conv") or None
    last_n, last_t = -1, time.time()
    hand_mtime0 = os.path.getmtime(f"{ROOT}/{handoff}")
    while True:
        time.sleep(POLL)
        if not cid:
            cid = find_conv(handoff, start)
            if cid: wr("conv", cid)
            elif not alive(pid):
                log = open(f"{S}/{N}.log", errors="replace").read()[-3000:] if os.path.exists(f"{S}/{N}.log") else ""
                if "RESOURCE_EXHAUSTED" in log and rd("model").startswith("gemini-"):
                    m = re.findall(r"Resets in (?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?", log)
                    h, mi, se = (int(x or 0) for x in (m[-1] if m else ("1", "0", "0")))
                    wr_global("quota_until", int(time.time()) + h * 3600 + mi * 60 + se)
                    status(f"cota Gemini esgotada antes de abrir conversa → relançando com {FALLBACK}", notify=True)
                    extra = open(f"{S}/{N}.extra").read() if os.path.exists(f"{S}/{N}.extra") else ""
                    subprocess.Popen(["setsid", "-f", "bash", f"{ROOT}/scripts/agy-run.sh", N, rd("model"), handoff, extra],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
                    return
                status("MORREU antes de abrir conversa — ver build/agy/%s.log" % N, notify=True); return
            continue
        st = steps(cid)
        cmds = [c for _, _, c in st if c]
        last_cmd = cmds[-1] if cmds else ""
        if len(st) != last_n: last_n, last_t = len(st), time.time()
        idle = time.time() - last_t
        if not alive(pid):
            log = open(f"{S}/{N}.log", errors="replace").read()[-3000:] if os.path.exists(f"{S}/{N}.log") else ""
            log = log.rsplit("[agy-watch]", 1)[-1]  # só o que veio DEPOIS da última retomada (erro antigo não conta)
            if "auto-denied" in log:
                bad = next((c for _, s, c in reversed(st) if c and s == 6), last_cmd)
                open(f"{S}/negados.txt", "a").write(f"{time.strftime('%F %T')} {N}: {bad}\n")
                pid = resume(cid, f"comando negado: {bad[:80]}",
                             f"O comando `{bad}` foi NEGADO pela lista de permissões (não insista nele). Use outro caminho permitido "
                             "ou marque ⛔ esse passo com o motivo e siga para o próximo. Continue de onde parou.")
            elif "RESOURCE_EXHAUSTED" in log[-1500:] and rd("model").startswith("gemini-"):
                # Cota do Gemini acabou: grava quando volta e troca para o modelo reserva (não conta como retomada).
                m = re.findall(r"Resets in (?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?", log)
                h, mi, se = (int(x or 0) for x in (m[-1] if m else ("1", "0", "0")))
                wr_global("quota_until", int(time.time()) + h * 3600 + mi * 60 + se)
                wr("model", FALLBACK)
                open(f"{S}/{N}.log", "a").write(f"\n[agy-watch] cota Gemini esgotada → {FALLBACK}\n")
                wr("retries", max(0, int(rd("retries", "0")) - 1))
                pid = resume(cid, f"cota Gemini esgotada → {FALLBACK}",
                             "Você foi interrompido porque a cota do modelo acabou (não foi culpa sua). Continue EXATAMENTE de onde parou; "
                             "não refaça o que já tem evidência salva.")
            elif "RESOURCE_EXHAUSTED" in log[-1500:] and rd("model").startswith("claude-"):
                # Reserva (Claude) também acabou: espera a cota do Gemini voltar e retoma com o modelo original.
                until = int(open(f"{S}/quota_until").read()) if os.path.exists(f"{S}/quota_until") else 0
                wait = max(60, until - int(time.time()) + 60)
                status(f"cota Claude esgotada; esperando a do Gemini ({time.strftime('%H:%M', time.localtime(time.time() + wait))})")
                time.sleep(wait)
                wr("model", rd("orig", "gemini-4-hydrogen-medium"))
                wr("retries", max(0, int(rd("retries", "0")) - 1))
                pid = resume(cid, f"cota de volta → {rd('model')}",
                             "Você foi interrompido porque a cota do modelo acabou (não foi culpa sua). Continue EXATAMENTE de onde parou; "
                             "não refaça o que já tem evidência salva.")
            elif "AGY_ERROR" in log[-1500:] or "UNAUTHENTICATED" in log[-1500:]:
                time.sleep(60)  # erro do serviço (login/cota/rede): espera e retoma a mesma conversa
                open(f"{S}/{N}.log", "a").write("\n[agy-watch] retomando após erro do serviço\n")
                pid = resume(cid, "erro do serviço agy (" + (re.findall(r'"status":"(\w+)"', log) or ["?"])[-1] + ")",
                             "Você foi interrompido por um erro do serviço (não foi culpa sua). Continue EXATAMENTE de onde parou; "
                             "não refaça o que já tem evidência salva.")
            elif re.search(r"[Aa]guardando|[Ee]sperando|task-\d+|em segundo plano|background", log[-1200:]) and not has_report(handoff, hand_mtime0):
                # saiu "esperando" uma tarefa em segundo plano (no modo headless isso encerra o agy): não é fim, é espera
                w = int(rd("waits", "0")) + 1; wr("waits", w)
                if w > 6:
                    status("ESCALAR: saiu esperando segundo plano 6x — o Claude decide", notify=True); return
                status(f"saiu esperando tarefa em segundo plano ({w}/6) → retomando")
                open(f"{S}/{N}.log", "a").write(f"\n[agy-watch] espera em segundo plano {w}\n")
                p = subprocess.Popen(["setsid", "bash", "-c", f"echo $$ > '{S}/{N}.pid'; cd '{ROOT}'; exec agy --conversation {cid} "
                                      f"--mode accept-edits --model '{rd('model')}' --settings scripts/agy-settings.json -p \"$0\"",
                                      "Você encerrou a vez ESPERANDO uma tarefa em segundo plano — no modo headless isso te desliga e a tarefa se perde. "
                                      "NÃO escreva relatório ainda. Rode o comando de novo em PRIMEIRO PLANO com `timeout <s>` (ex.: `timeout 900 rtk cargo test ...`) "
                                      "e espere a saída na mesma vez; depois continue a tarefa normalmente."],
                                     stdout=open(f"{S}/{N}.log", "a"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
                time.sleep(2); pid = int(rd("pid"))
            elif not has_report(handoff, hand_mtime0):
                pid = resume(cid, "terminou sem relatório",
                             f"Você terminou sem escrever o relatório no TOPO de {handoff}. Escreva-o agora (≤ 15 linhas, com ✅/❌/⛔ e evidências).")
            else:
                status(f"FIM: relatório em {handoff}", notify=True); return
            last_t = time.time(); continue
        # capturas/consultas/esperas repetidas e build/teste repetidos enquanto corrige são normais (o limite de tempo cobre trava)
        tail = [c for c in cmds[-8:] if not POLL_CMD.search(c) and not LONG_CMD.search(c)]
        rep = max((tail.count(c) for c in set(tail)), default=0)
        if rep >= 5:
            kill(pid)
            pid = resume(cid, f"loop: repetiu 5x `{last_cmd[:60]}`",
                         f"Você repetiu o mesmo comando 5 vezes (`{last_cmd}`). PARE de repetir: se é falha de compilação/teste, cole o erro "
                         "no relatório e termine; se é espera, o resultado não vai mudar — marque ⛔ e siga para o próximo item.")
            last_t = time.time(); continue
        limit = LONG if LONG_CMD.search(last_cmd) else STALL
        if idle > limit:
            kill(pid)
            pid = resume(cid, f"travado {int(idle // 60)} min (último: {last_cmd[:60]})",
                         f"Você ficou {int(idle // 60)} min parado (último comando: `{last_cmd}`), provavelmente esperando algo em segundo plano. "
                         "Nada de segundo plano: refaça em PRIMEIRO PLANO com `timeout`, ou marque ⛔ esse passo e siga. Continue de onde parou.")
            last_t = time.time(); continue
        status(f"ok: {len(st)} passos, parado {int(idle)} s, último: {last_cmd[:70]}")


if __name__ == "__main__":
    main()
