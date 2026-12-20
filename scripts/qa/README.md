# Ajudantes de teste na tela (Claude) — só para QA no dev

Saída (capturas, dumps) vai para `build/qa/` (fora do git).
- `atap.py "texto"` — Android: toca no 1º elemento cujo texto/descrição contém "texto"; sem argumento lista o texto da tela.
- `ashot.sh` — Android: captura em `build/qa/a.png` (+ `a_s.png` reduzida).
- `vm.py click X Y | key k1+k2 | type "texto"` — VM Windows via QMP (coordenadas da captura reduzida 60% de `vshot.sh`).
- `vshot.sh [dominio]` — captura da VM em `build/qa/v.ppm` (+ `v.png` 60%).
- `mvws.sh <classe> <workspace>` — move janelas da classe para o workspace (Hyprland, sintaxe Lua).
- `linuxdev.sh [bin]` — (re)abre o Chronos dev da cópia `../chronos-qa` e move para o workspace 9.
Mapa de workspaces: 5 release · 8 emulador · 9 Linux dev · 0 VM. Fechar tudo quando não estiver testando;
depois de fechar o Linux dev: `chronos-dev --stop`.

## devclock.sh — relógio simulado (só perfil DEV)
`scripts/qa/devclock.sh android|linux get|+SEGUNDOS|midnight|reset` grava `dev_time_offset_secs` (QA-TIMESCALE,
`rust/src/trusted_time.rs`), relido em ~1 s pelo app/daemon/serviço. Pula Pomodoro, cota, respiro, meia-noite sem
esperar. Release ignora. Sempre `reset` no fim.
Limite (04/12): no Android o USO é gravado com a hora real do Dart (`DateTime.now`), e o motor avalia esse instante real →
uso feito com o relógio adiantado pode não contar (ex.: real ainda dentro de uma pausa/bloqueio). Use o devclock para
viradas/fins de período, não para gastar cota.
