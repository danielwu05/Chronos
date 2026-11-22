# Design: Filtro +18 na tela inteira — modo "censurar só a imagem"

**Data:** 2026-11-21 · **Status:** decisões do Claude (usuário pediu a opção; sem rodada de perguntas)

## Hoje
`rust/src/screen_guard.rs`: a cada ~2 s captura a janela ativa (Hyprland: `hyprctl activewindow -j` dá `at`/`size`
em coordenadas lógicas; `grim` captura com lado maior `CAPTURE_SIDE = 448`), roda `classify_frame` (classificador de
5 classes, sem caixas) e, se +18, publica `screen_alert.json` → o app cobre a TELA INTEIRA.

## Novo modo
- Configuração `AdultSettings.screen_mode: String` = `"cover"` (padrão, comportamento atual) | `"censor"`;
  `#[serde(default)]` → `"cover"`. Trocar `cover → censor` conta como **afrouxar** e segue a mesma regra já existente
  para mudanças no filtro sob Anti-Burla (`rust/src/adult.rs` ~l.260).
- **Localização (só quando já houve detecção):** se `classify_frame` der +18 e o modo for `censor`, reclassifica a captura
  numa grade 3×3 de blocos com ~50% de sobreposição (cada bloco = metade da largura/altura, passo = 1/4), marca os
  blocos com `is_nsfw`, une blocos adjacentes/sobrepostos em retângulos e converte para coordenadas da tela:
  `screen = win.at + bloco * (win.size / capture_size)`. Se nenhum bloco der positivo (conteúdo espalhado),
  cair no comportamento `cover` (tela inteira) — nunca deixar passar.
- **Cobertura parcial:** novo módulo `rust/src/censor_overlay.rs` no daemon, no mesmo padrão de layer-shell da pílula
  (`desktop_pill.rs`: `LayerShell`, `Layer::Overlay`, `SlotPool`, `KeyboardInteractivity::None`): uma surface por saída,
  ancorada nas 4 bordas, transparente, **input region vazia** (cliques passam), desenhando caixas sólidas
  (`pill_theme::current()`: `card` com borda `line`, texto "Conteúdo ocultado" na cor `text`, i18n via `crate::i18n`).
  API: `censor_overlay::show(rects: Vec<ScreenRect>, window_address: String)` / `clear()`.
- **Atualização:** cada varredura substitui as caixas; janela ativa mudou → `clear()` imediato; frame seguro → `clear()`.
  Sem layer-shell (GNOME) → cai em `cover`.
- **Log:** continua registrando a tentativa (`adult::log_screen_attempt`).
- **App:** `lib/widgets/adult_filter_card.dart` — sob "IA na tela inteira", um `SegmentedButton` "Cobrir a tela" /
  "Censurar só a imagem" (+ i18n ×4), desabilitado para afrouxar quando o Anti-Burla estiver ativo (mesma lógica dos outros
  controles do card).

## Testes
- Rust: `tiles(w,h)` gera 9 blocos cobrindo tudo; fusão de retângulos (adjacentes unem, distantes não); conversão de
  coordenadas com janela em (100,50) tamanho 1600×900 e captura 448×252; `screen_mode` padrão `cover`; afrouxar
  `cover→censor` com Anti-Burla ativo é recusado; nenhum bloco positivo → fallback `cover`.
- Flutter: o seletor aparece, troca o modo (fake) e fica bloqueado para afrouxar sob Anti-Burla.
