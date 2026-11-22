# Front-end Overhaul — Fase 2 (Migração das telas) Implementation Plan

> **For agentic workers:** execute UM lote por vez. **Ordem (prioridade do usuário): A → D → C → B → E.** Sem commits. No terminal só `flutter ...`. Ao fim de cada lote:
> `flutter test test/style_lint_test.dart test/responsive_overflow_test.dart` + `flutter analyze` e atualize `docs/handoff.md`.

**Goal:** Todas as telas seguem o estilo e o modo claro/escuro ativos, sem estilo fixo e sem overflow.

**Spec:** `docs/superpowers/specs/2026-11-20-frontend-overhaul-design.md` · **Fase 1:** `docs/superpowers/plans/2026-11-20-frontend-overhaul-phase1.md`

## Regras de migração (valem para todo lote)
1. Cor → `context.tokens.*` ou `Theme.of(context).colorScheme.*`. Nunca assumir fundo escuro (bug do modo claro:
   `Colors.white`/`white70`/`grey.shade9xx` fixos). Overlays translúcidos → `tokens.text.withValues(alpha: …)`.
2. Texto → `context.text.<papel>` (escala dos Global Constraints da Fase 1); `copyWith` só para `fontWeight`/`color`.
   Números/tempos → `fontFamily: context.tokens.fontMono`.
3. Raio → `tokens.radiusSm` (controles), `radiusMd` (cards), `radiusLg` (diálogos). Espaço → `context.space(n)`.
4. Preferir widgets Material (já tematizados) a `Container`+`BoxDecoration` manuais. Card com sombra `hardOffset`
   → usar `ChronosCard` (Lote A cria).
5. Anti-overflow: texto em `Row` dentro de `Flexible/Expanded` + `overflow: ellipsis`; grupos de botões em `Wrap`;
   sem largura/altura fixa em contêiner de texto.
6. Não mudar comportamento, textos, ordem de seções nem lógica (em especial `anti_cheat_dialog.dart`).
7. Cada lote: remove seus arquivos de `pendingFiles` (lint) e tira suas telas de `pendingScreens` (overflow),
   que passam a rodar a matriz completa (7 tamanhos × 8 estilos × claro/escuro × texto 1.0/1.3).
   Telas que precisam de dados do Rust: estender `test/support/fake_rust_api.dart` com dados de exemplo.

---

### Lote A — Aparência colapsável + gráficos + `ChronosCard`
**Files:** `lib/widgets/appearance_section.dart`, `lib/widgets/analytics_view.dart`, Create `lib/widgets/chronos_card.dart`,
`lib/theme/chronos_theme.dart` (helper de série), testes.
- **Aparência colapsável:** começa **recolhida**, mostrando numa linha: ícone, "Aparência", nome do estilo ativo e modo
  (ex.: "Aurora · Escuro") + chevron. Toque expande/recolhe com animação (respeitar `MediaQuery.disableAnimations`).
  Estado aberto/fechado lembrado só na sessão. Teste: recolhida não mostra a grade; após toque mostra os 8 estilos;
  o resumo muda ao escolher outro estilo.
- **Gráficos:** `List<Color> chartSeries(ChronosStyleTokens t)` = `[primary, accent, success, warning, info]`;
  eixos/grade = `border`, rótulos = `mutedText` + `context.text.labelSmall`, tooltip = tema. Barras/linhas com raio
  `radiusSm`. Teste: `chartSeries` de cada estilo tem 5 cores distintas; o gráfico renderiza em light e dark sem erro.
- **`ChronosCard({required Widget child, EdgeInsetsGeometry? padding, VoidCallback? onTap})`:** usa cardTheme; quando
  `tokens.shadow == hardOffset` desenha sombra sólida deslocada (4,4) na cor `tokens.text`.
- Remover `analytics_view.dart` de `pendingFiles`; "Analytics" sai de `pendingScreens`.

### Lote B — `lib/main.dart` (Início: sessão, monitor ao vivo, cota, header)
Inclui `_SessionCard`, `_LiveMonitorCard`, `_QuotaControlsCard`, `_buildDesktopHeader`. "Início" sai de `pendingScreens`.

### Lote C — `lib/widgets/general_settings_view.dart` (+ `adult_filter_card`, `holidays_card`, `tamper_log_card`,
`browser_protection_panel`). "Configurações" sai de `pendingScreens`.

### Lote D — `lib/widgets/rules_view.dart` + `add_block_dialog.dart` (+ `youtube_custom_types_dialog`). **Bugs relatados: grupos listados em Regras e na whitelist ilegíveis no modo claro; listas colapsáveis bugadas.** Teste: cada lista colapsável abre/fecha e o conteúdo aparece em claro e escuro.
"Regras" e "AddBlockDialog" saem de `pendingScreens`. Diálogos: tela cheia no compacto (spec §4.4).

### Lote E — `lib/screens/onboarding_screen.dart` + restantes (`anti_cheat_dialog`, `challenge_texts_dialog`,
`focus_overlay`, `screen_block_overlay`, `quarantine_view`, `db_test_panel`, `update_dialog`, `uninstall_dialog`).
"Onboarding" sai de `pendingScreens`. **Fim:** `pendingFiles` e `pendingScreens` vazios; suíte inteira verde.

## Review Focus
1. Modo claro em todas as telas: nenhum texto branco/cinza-claro sobre fundo claro (era o bug relatado).
2. Gráficos com 1 só dia / sem dados / valores muito altos → sem erro e legíveis em todos os estilos.
3. Brutalista (`hardOffset`) e Alto Contraste nas telas densas (Regras, Configurações) a 360 px com texto 1.3×.
4. Diálogos do Anti-Burla: mesmo comportamento (sem colar/desfazer), só visual novo.
5. Overlays de bloqueio em tela cheia continuam cobrindo tudo e legíveis nos 16 temas.

### Lote T — Teste de legibilidade (rodar logo após o C1; vale para todos os lotes seguintes)
Motivo: usuário encontrou textos brancos invisíveis no modo claro. O lint pega `Colors.white` fixo, mas não
texto ilegível por combinação errada de tokens.
**File:** Create `test/text_legibility_test.dart` (reusar o harness/FakeRustLibApi do overflow test).
- Para cada tela migrada (mesma lista que NÃO está em `pendingScreens`) × 8 estilos × {light, dark}, em 1366×768:
  percorrer todos os `RenderParagraph` visíveis; cor do texto = cor efetiva do primeiro span; fundo = cor do
  ancestral mais próximo que pinta fundo (`RenderPhysicalModel`/`Material` color, `RenderDecoratedBox` com
  `BoxDecoration.color` opaca, `ColoredBox`), senão `scaffoldBackgroundColor`. Cores com alpha < 1 → compor sobre o
  fundo do ancestral seguinte.
- Falha se `contrastRatio(texto, fundo) < 3.0` (limite de texto grande/UI; o teste de tokens já cobre 4.5 nos pares base),
  listando tela, estilo, brilho e o texto.
- Textos desabilitados (dentro de widget com `onPressed == null`/`enabled: false`) ficam de fora.
