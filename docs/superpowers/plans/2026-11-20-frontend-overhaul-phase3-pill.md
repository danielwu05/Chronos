# Front-end Overhaul — Fase 3 (Pílula desktop) Implementation Plan

> Sem commits. Terminal: só `cargo`/`flutter`. Handoff desta fase: `docs/handoff-pill.md` (NÃO o docs/handoff.md).

**Goal:** A pílula compacta e o painel (HUD) da pílula seguem o estilo e o modo claro/escuro escolhidos no app,
trocando sozinhos em até ~1 s, sem reiniciar.

**Spec:** `docs/superpowers/specs/2026-11-20-frontend-overhaul-design.md` §5 item 3.

**Como é hoje:** `rust/src/desktop_pill.rs` desenha tudo com 8 constantes fixas (l.630–638: `TEXT, MUTED, TEAL,
AMBER, RED, BG, CARD, LINE`, tipo `Rgb = (f32,f32,f32)` 0–255), raios fixos e fontes via `fc-match "sans"`.
A pílula roda no processo do daemon (não no app) e relê a config do banco a cada ~1 s.

## Task 1: `rust/src/pill_theme.rs`
- `pub struct PillPalette { text, muted, primary, warning, danger, bg, card, line: Rgb, radius_sm: f32, radius_md: f32, border_width: f32 }`
- `pub fn palette(style: &str, dark: bool) -> PillPalette` — tabela dos 8 estilos (`minimalSlate`, `iosClean`, `techOps`,
  `warmStudio`, `brutalist`, `playful`, `aurora`, `highContrast`) × light/dark, **copiada dos tokens Dart** em
  `lib/theme/chronos_styles.dart`: text←text, muted←mutedText, primary←primary, warning←warning, danger←danger,
  bg←background, card←cardBg, line←border, radius_sm/md←radiusSm/Md, border_width←borderWidth.
  Estilo desconhecido/vazio → `minimalSlate`.
- `pub fn current() -> PillPalette`: lê `db::get_ui_style()` e `db::get_theme_mode()` (`"light"` → claro; `"dark"`,
  `"system"`, vazio → escuro).
- Testes Rust: `unknown_style_falls_back` (`palette("foo", true) == palette("minimalSlate", true)`);
  `light_and_dark_differ` para os 8; `all_eight_styles_present`.
- **Teste de paridade Dart** `test/theme/pill_palette_parity_test.dart`: lê `rust/src/pill_theme.rs` como texto,
  extrai (regex) as cores de cada estilo×brilho e compara com os tokens Dart correspondentes (tolerância 0).
  Escreva a tabela Rust num formato fácil de extrair (uma linha por estilo×brilho, hex `0xRRGGBB`).

## Task 2: pílula usa a paleta
- Trocar as 8 constantes por campos de uma `PillPalette` guardada no `Pill` e passada no `View`/`Canvas` (as funções
  de desenho recebem a paleta). `FILTER_GROUPS` com cor fixa → usar primary/warning/danger/muted da paleta.
- No refresh periódico (~1 s) que já relê a config: recalcular `pill_theme::current()`; se mudou, guardar e marcar
  `needs_update = true` (redesenho imediato).
- Raios dos cantos da pílula/painel/chips ← `radius_sm/md`; bordas ← `border_width` (Brutalista: cantos retos,
  borda 2; Alto Contraste: borda 2).
- Ícone da bandeja (tray) mantém verde/laranja/vermelho de status — fora do escopo.
- Testes Rust: `panel_renders_in_all_styles` — para os 8 estilos × claro/escuro, `draw_panel` (Tab Tempo e Filtros)
  gera buffer com pixels não-zero e hits não vazios; `palette_change_marks_needs_update`.

## Task 3: fontes do estilo (com fallback)
- `fn style_font_file(family: &str, weight: u16) -> Option<Vec<u8>>`: procura
  `<dir>/<Family>/<Family>-<weight>.ttf` em, nesta ordem: `$CHRONOS_FONTS_DIR`; `<exe>/../data/flutter_assets/assets/fonts`;
  `~/.local/share/chronos/fonts`; `<repo>/assets/fonts` apenas em build debug. Sem achar → `fc-match` atual.
- `PillPalette` ganha `font_body: &'static str` (família do estilo; mesmo mapeamento da tabela §4.2 do spec).
  Recarregar fontes só quando a família mudar (cache).
- Teste: `style_font_file("Inter", 400)` com `CHRONOS_FONTS_DIR=<repo>/assets/fonts` acha o arquivo;
  família inexistente → `None` (e a pílula cai no fallback sem pânico).

## Verificação final
`cargo test --lib --bins` (em rust/), `flutter test test/theme/`, `flutter analyze`.
