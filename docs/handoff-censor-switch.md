# Handoff (FILA) — IA na tela: burla por alternar janelas rápido (Hydrogen/Argon)
## Status: APROVADO com 1 pendência (Claude, 2026-11-22, rodada 2) — falta teste ao vivo do usuário; R5 vai na rodada de handoff-censor-fp.md
### Revisão do Claude (rodada 2) — o agy de novo não escreveu relatório; este é o do Claude
- R1 ok: na troca, `apply_fn` (cobertura provisória/cache) roda ANTES de `capture_fn`; captura por janela via
  `hyprland_toplevel_export_v1` (`rust/src/platform/linux/toplevel_capture.rs`, `ScreenCapture::capture_window_by_address_rgb`),
  que lê o buffer da janela sem o overlay; `layerrule noscreenshare` no overlay.
- R2 ok: não há mais `censor_overlay::clear()` antes de captura no loop (os que restam são ao sair/desligar).
- R3 ok no código: log `switch_to_cover`/`capture`/`cover_to_verdict` + teste ignorado `LIVE_TIMINGS`. Números reais: falta medir.
- R4 ok: sem avisos. `cargo test --lib` 194 ok, `cargo build --bins` ok.
- **R5 (pendente, falha aberta):** se o toplevel export falhar, `capture_window_by_address_rgb` cai no `grim` (tela composta),
  que fotografa a própria cobertura (ou preto, com `noscreenshare`) → veredito "limpo" → descobre o conteúdo até a próxima
  varredura. Corrigir: o frame deve dizer se veio da captura por janela; se veio da reserva com cobertura na tela, NÃO
  liberar (manter coberto e tentar de novo); logar a falha do export. Teste: export falhando + cobertura provisória →
  continua coberto.
### Revisão do Claude (rodada 1)
- OK: `CensorSwitchGuard` (cache de veredito, rajada → tela inteira + `tamper_log` "window_switch_burst", varredura
  preemptível que aborta na troca), ligado ao loop real; `cargo test --lib` 191 ok, `flutter analyze` limpo.
- **Faltou relatório no topo** (nem o que foi feito, nem o que não pôde rodar). Escreva-o desta vez.
- **R1 (crítico) — o fail-closed não vale na prática:** em `rust/src/screen_guard.rs`, na troca o loop faz
  `censor_overlay::clear()` + `sleep(16 ms)` + `capture()` (= `grim -g`, processo externo, dezenas a centenas de ms) e
  **só depois** aplica a cobertura provisória. Durante esse tempo a janela nova fica visível sem cobertura, que é
  justamente a burla. Os testes passam porque testam só a máquina de estados, sem o tempo real.
  **Corrigir:** aplicar a cobertura provisória ANTES da captura, e capturar sem o próprio overlay: captura da janela
  (ex.: `hyprland-toplevel-export-v1` / `ext-image-copy-capture` de toplevel, que lê o buffer da janela, não a tela
  composta) ou excluir a superfície do overlay do screencopy, se o compositor permitir. Implementar atrás do trait
  `ScreenCapture` (novo método de captura por janela, com o atual como reserva). Se nenhuma opção funcionar no
  compositor, a reserva tem de manter a cobertura e só liberar o mínimo possível, e o relatório diz quanto tempo fica exposto.
- **R2 — mesmo buraco no caminho da rolagem:** `was_partial_censor && step.needs_inference` limpa as caixas parciais
  para recapturar, o que expõe o conteúdo já marcado. Com R1 resolvido (captura sem overlay), remover esse `clear()`.
- **R3 — medir:** log com o tempo entre a detecção da troca e a cobertura aplicada (alvo < 50 ms) e entre a cobertura
  e o veredito; números no relatório (se não puder rodar, diga).
- **R4:** aviso `run_analysis` sem uso fora dos testes → `#[cfg(test)]` ou remover.
- **Relato (usuário, 2026-11-22):** alternando de janela/aba rápido, a censura nunca chega a cobrir: o conteúdo novo
  aparece durante o intervalo entre a captura e a inferência, e quando a caixa chega a janela já mudou.
- **Regra (fail-closed):** conteúdo ainda **não classificado** não fica visível. Ao detectar mudança de conteúdo
  (troca de janela ativa pelo trait `ActiveWindow`, ou diferença grande entre quadros na região da janela), cobrir
  **na hora** a janela nova com o overlay (borrado/opaco) até a primeira classificação daquele quadro sair limpa.
- **Cache de veredito:** guardar o resultado por (app, título, hash do quadro reduzido) por alguns segundos; voltar
  para algo já marcado cobre sem esperar a inferência, e algo já limpo não pisca.
- **Troca em rajada:** mais de N trocas em T segundos (ex.: 4 em 3 s) → cobrir a tela inteira por um tempo de espera
  (ex.: 5 s) e registrar no log de tentativas de burla (`tamper_log`), como as outras burlas.
- **Medir primeiro:** a latência atual entre a troca e a caixa aparecer (ferramenta `live_scores`/log). A cobertura
  provisória tem de aparecer em < 50 ms depois da troca.
- **Testes:** sequência simulada de trocas mais rápida que o intervalo da inferência → em nenhum quadro um conteúdo
  marcado fica sem cobertura; um conteúdo limpo já visto não é coberto de novo; uma rajada dispara a tela inteira e o log.
- Só comandos simples com cargo, flutter, rg, grep, cat ou head; sem git; sem commit. Relatório no topo.
- NÃO mexa: `system/guard/`, `lib/services/chronos_guard_service.dart`.
