# Front-end Overhaul — Fase 1 (Fundação) Implementation Plan

> **For agentic workers:** execute uma task por vez, na ordem. Steps usam checkbox (`- [ ]`).
> **Sem commits** (o working tree tem mudanças não commitadas do usuário): ao fim de cada task, rode a
> verificação e atualize `docs/handoff.md`.

**Goal:** Sistema de tokens com 8 estilos aplicado via ThemeData, persistência do estilo, navegação responsiva,
seção Aparência e os testes de guarda (lint de estilo, contraste, overflow).

**Architecture:** Tokens (`ThemeExtension`) por estilo × brilho → `ThemeData` completo. Widgets leem estilo só
via `Theme.of`/`context.tokens`. Navegação escolhida por largura de janela em `ChronosScaffold`.

**Tech Stack:** Flutter (Material 3), flutter_rust_bridge, Rust (rusqlite em `db.rs`).

**Spec:** `docs/superpowers/specs/2026-11-20-frontend-overhaul-design.md` (leia antes).

## Global Constraints
- Fontes: só as 11 famílias já registradas no `pubspec.yaml` (nomes exatos: `AtkinsonHyperlegible`, `Caveat`, `Fredoka`, `Geist`, `GeistMono`, `Inter`, `JetBrainsMono`, `Manrope`, `Nunito`, `Sora`, `SpaceGrotesk`).
- Escala de texto: displaySmall 32, headlineSmall 24, titleLarge 20, titleMedium 16, bodyLarge 14, bodyMedium 13, bodySmall 12, labelSmall 11.
- Espaçamento: 4, 8, 12, 16, 20, 24, 32, 48 × `density` (0.9–1.1).
- Faixas: compacta < 600, média 600–1024, expandida > 1024. Conteúdo expandido com largura máx. 1200.
- Contraste: ≥ 4.5:1 em todos os 16 temas; Alto Contraste ≥ 7:1.
- Estilo padrão: `minimalSlate`. Não alterar funcionalidades nem textos existentes.
- Todo texto novo visível ao usuário vai para `lib/l10n/app_{pt,en,zh,zh_Hant}.arb` + `flutter gen-l10n`.

## Review Focus
1. Valor de estilo salvo inválido/antigo no banco (ex.: `"foo"`, vazio) → app abre no Minimalista, sem crash. (Task 3)
2. Troca de estilo com diálogo aberto / em qualquer aba → aplica na hora, sem perder estado da aba. (Task 4)
3. Janela redimensionada cruzando 600 e 1024 px → navegação troca sem perder a aba selecionada. (Task 4)
4. Escala de texto do sistema 1.3× na seção Aparência e na navegação → sem overflow. (Task 7)
5. Brutalista/Alto Contraste com borda 2px e raio 0 em campos de texto e switches → nada cortado/ilegível. (Task 2 + 7)

---

### Task 1: Tokens estendidos + 8 estilos + teste de contraste

**Files:**
- Create: `lib/theme/chronos_tokens.dart` (classe `ChronosStyleTokens`, movida de `chronos_styles.dart` e estendida)
- Modify: `lib/theme/chronos_styles.dart` (enum, `ChronosStyleSpec`, `chronosStyleCatalog` com 8 entradas)
- Create: `lib/theme/theme_context.dart`
- Test: `test/theme/tokens_contrast_test.dart`; Modify: `test/style_showcase_test.dart` (catálogo = 8)

**Interfaces — Produces:**
- `enum ChronosStyleId { minimalSlate, iosClean, techOps, warmStudio, brutalist, playful, aurora, highContrast }`
- `ChronosStyleTokens` ganha: `warning, onDanger, info, focusRing` (Color); `fontBody, fontDisplay, fontMono` (String); `radiusSm, radiusMd, radiusLg, borderWidth, density` (double); `shadow` (`enum ChronosShadow { none, soft, hardOffset }`); mantém `lerp`/`copyWith` cobrindo todos os campos. Remover `radius` e `useMonospaceDigits` (substituídos por `radius*` e `fontMono`).
- `ChronosStyleSpec styleSpecFor(ChronosStyleId id)` (já existe; manter).
- `theme_context.dart`: `extension ChronosThemeX on BuildContext { ChronosStyleTokens get tokens; TextTheme get text; double space(int step); }` — `space(1..8)` = [4,8,12,16,20,24,32,48][step-1] × `tokens.density`.
- `double contrastRatio(Color a, Color b)` (WCAG, luminância relativa) em `chronos_tokens.dart`.

- [ ] **Step 1: Testes que falham** — em `tokens_contrast_test.dart`:
  - `catalog has 8 styles with unique ids` → `chronosStyleCatalog.length == 8`, ids == `ChronosStyleId.values`.
  - `every theme meets contrast` → para cada spec × brilho: `contrastRatio(text, background) >= min`, `(text, cardBg)`, `(mutedText, cardBg)`, `(onPrimary, primary)`, `(onDanger, danger)`; `min = 7.0` se `highContrast`, senão `4.5`.
  - `fonts are registered families` → `fontBody/fontDisplay/fontMono` ∈ lista dos Global Constraints.
  - `space scale` → com density 1.0: `space(1)==4`, `space(4)==16`, `space(8)==48`.
  - `contrastRatio(black, white)` ≈ 21.0 (±0.01).
- [ ] **Step 2:** `flutter test test/theme/tokens_contrast_test.dart` → FAIL (símbolos inexistentes).
- [ ] **Step 3:** Implementar tokens, helpers e os 8 estilos conforme a tabela §4.2 do spec (fontes exatas da tabela; Brutalista raio 0/borda 2/`hardOffset`; Lúdico raio 20/density 1.1; Alto Contraste borda 2/density 1.1). Atualizar `style_showcase_view.dart` só o necessário para compilar (ela será removida na Task 5).
- [ ] **Step 4:** `flutter test test/theme/ test/style_showcase_test.dart` → PASS; `flutter analyze` → No issues.
- [ ] **Step 5:** Atualizar `docs/handoff.md`.

### Task 2: ThemeData completo

**Files:** Create `lib/theme/chronos_theme.dart` (função `ThemeData buildChronosTheme(ChronosStyleTokens t, Brightness b)`; `ChronosStyleSpec.toThemeData` passa a delegar para ela). Test: `test/theme/theme_data_test.dart`.

**Interfaces — Consumes:** Task 1. **Produces:** `buildChronosTheme`.

- [ ] **Step 1: Teste que falha** — para os 16 temas: `fontFamily` do `textTheme.bodyMedium` == `fontBody`; `textTheme.titleLarge.fontFamily` == `fontDisplay`; tamanhos da escala dos Global Constraints; não-nulos: `filledButtonTheme.style, outlinedButtonTheme.style, textButtonTheme.style, iconButtonTheme.style, inputDecorationTheme.border, switchTheme, checkboxTheme, radioTheme, sliderTheme, chipTheme, cardTheme, dialogTheme, bottomSheetTheme, snackBarTheme, tooltipTheme, listTileTheme, navigationBarTheme, navigationRailTheme, tabBarTheme, segmentedButtonTheme, progressIndicatorTheme, dividerTheme, popupMenuTheme`; raio do `cardTheme` == `radiusMd`, do `dialogTheme` == `radiusLg`, dos botões == `radiusSm`; altura mínima dos botões == 40.
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** Implementar. Sombras: `none` → elevation 0; `soft` → elevation 1–2; `hardOffset` → elevation 0 + borda `borderWidth` (o deslocamento duro é feito pelo componente `ChronosCard` na Fase 2). `focusRing` como cor de foco/outline focado.
- [ ] **Step 4:** `flutter test test/theme/` → PASS; `flutter analyze` → No issues.
- [ ] **Step 5:** handoff.

### Task 3: Persistência do estilo (Rust + main)

**Files:** Modify `rust/src/db.rs` (`get_ui_style() -> String`, `set_ui_style(&str) -> bool`, espelhando `get_theme_mode`/`set_theme_mode`, chave `ui_style` em `app_config`), `rust/src/api/simple.rs` (`pub fn get_ui_style() -> String`, `pub fn set_ui_style(style: String) -> ActionFeedback`), regenerar com `flutter_rust_bridge_codegen generate`; `lib/theme/chronos_styles.dart` (`final ValueNotifier<ChronosStyleId> activeStyle = ValueNotifier(ChronosStyleId.minimalSlate);` substitui `activeStyleOverride`; `ChronosStyleId parseStyleId(String? s)`); `lib/main.dart` (`_loadTheme` carrega também o estilo; `MaterialApp` usa sempre `styleSpecFor(activeStyle.value)`).

- [ ] **Step 1: Testes que falham** — Rust (em `db.rs` tests, banco temporário como os testes existentes): `ui_style_round_trips` (set "aurora" → get "aurora"; sem valor → `""`). Dart (`test/theme/style_id_test.dart`): `parseStyleId('aurora') == aurora`; `parseStyleId('foo')`, `parseStyleId('')`, `parseStyleId(null)` == `minimalSlate`.
- [ ] **Step 2:** `cargo test --lib ui_style` e `flutter test test/theme/style_id_test.dart` → FAIL.
- [ ] **Step 3:** Implementar + codegen.
- [ ] **Step 4:** `cargo test --lib --bins` (em rust/), `flutter test`, `flutter analyze` → tudo verde.
- [ ] **Step 5:** handoff.

### Task 4: Breakpoints + ChronosScaffold

**Files:** Create `lib/theme/breakpoints.dart` (`enum ChronosBreakpoint { compact, medium, expanded }`, `static ChronosBreakpoint of(BuildContext)` / `forWidth(double)`), `lib/widgets/chronos_scaffold.dart` (`ChronosScaffold({required List<ChronosDestination> destinations, required int selectedIndex, required ValueChanged<int> onSelected, required List<Widget> pages, Widget? header})`; `ChronosDestination(icon, selectedIcon, label)`). Modify `lib/main.dart` (`HomeScreen.build` usa `ChronosScaffold`; remover `StyleShowcaseView` das abas e da navegação; manter Quarentena/SQLite condicionais). Test: `test/widgets/chronos_scaffold_test.dart`.

**Interfaces — Produces:** `ChronosBreakpoint`, `ChronosScaffold`, `ChronosDestination`.

- [ ] **Step 1: Testes que falham:** `forWidth(599)==compact`, `forWidth(600)==medium`, `forWidth(1024)==medium`, `forWidth(1025)==expanded`; widget: em 400×800 acha `NavigationBar`; em 800×1000 acha `NavigationRail` com `labelType: none`; em 1400×900 acha a barra lateral com labels visíveis; ao redimensionar 1400→400 com índice 2 selecionado, a página 2 continua visível (IndexedStack preserva estado).
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** Implementar. Expandida: conteúdo dentro de `Center` + `ConstrainedBox(maxWidth: 1200)`. Barra lateral atual (`_buildDesktopSidebar`) migra para dentro do `ChronosScaffold` usando tokens.
- [ ] **Step 4:** `flutter test`, `flutter analyze` → verde.
- [ ] **Step 5:** handoff.

### Task 5: Seção Aparência

**Files:** Create `lib/widgets/appearance_section.dart` (`AppearanceSection()`: grade responsiva dos 8 estilos — cada card com nome, descrição curta e miniatura light/dark desenhada com os tokens; seletor Claro/Escuro/Sistema que chama o `set_theme_mode` existente). Modify `lib/widgets/general_settings_view.dart` (inserir a seção no topo das Configurações), `lib/theme/chronos_styles.dart` (nome/descrição vêm do l10n: `String styleName(AppLocalizations tr, ChronosStyleId)`, `String styleDescription(...)`), `.arb` ×4. Delete `lib/widgets/style_showcase_view.dart` e reescrever `test/style_showcase_test.dart` → `test/widgets/appearance_section_test.dart`.

- [ ] **Step 1: Teste que falha:** renderiza `AppearanceSection` (com `RustLib.initMock` da Task 7 se precisar, ou injetando callbacks `onStyleChanged`/`onModeChanged` com default chamando o Rust); acha os 8 nomes em pt; tocar em "Aurora" → `activeStyle.value == aurora` e o callback de persistência é chamado com `"aurora"`.
- [ ] **Step 2:** rodar → FAIL. **Step 3:** implementar + `flutter gen-l10n`. **Step 4:** `flutter test`, `flutter analyze` → verde. **Step 5:** handoff.

### Task 6: Lint de estilo fixo

**Files:** Create `test/style_lint_test.dart`.

- [ ] **Step 1:** Teste: varre `lib/**/*.dart` exceto `lib/theme/`, `lib/src/rust/`, `lib/l10n/`; regex proibidas: `Colors\.(?!transparent\b)`, `Color\(0x`, `fontSize:\s*\d`, `BorderRadius\.circular\(\s*\d`. Constante `pendingFiles` (Set<String>) com todo arquivo que hoje viola — gere a lista rodando o scanner uma vez. Asserções: (a) nenhum arquivo fora de `pendingFiles` viola; (b) todo arquivo em `pendingFiles` ainda viola (força remover da lista quem já foi migrado).
- [ ] **Step 2:** os arquivos novos das Tasks 1–5 (`appearance_section.dart`, `chronos_scaffold.dart`) **não** podem estar em `pendingFiles`. `flutter test test/style_lint_test.dart` → PASS.
- [ ] **Step 3:** handoff.

### Task 7: Fake do Rust + teste de overflow

**Files:** Create `test/support/fake_rust_api.dart` (`class FakeRustLibApi extends RustLibApi` — ver `lib/src/rust/frb_generated.dart`; dados de exemplo: 1 sessão ativa, 3 regras, 2 grupos, filtros de foco, tema "dark", estilo ""; o resto lança `UnimplementedError`), `test/responsive_overflow_test.dart`.

- [ ] **Step 1:** Harness: `setUpAll(() => RustLib.initMock(api: FakeRustLibApi()))`. Matriz: tamanhos `[360×780, 780×360, 768×1024, 1024×768, 1366×768, 1920×1080, 2560×1080]` × 8 estilos × {light, dark} × textScale {1.0, 1.3}. Telas: `AppearanceSection` e `ChronosScaffold` com páginas placeholder (obrigatórias nesta fase) + `pendingScreens` (Início, Regras, Analytics, Configurações, Onboarding, AddBlockDialog) marcadas `skip: 'Fase 2'`. Falha se `tester.takeException()` não for nulo após `pumpAndSettle`.
- [ ] **Step 2:** `flutter test test/responsive_overflow_test.dart` → PASS (telas obrigatórias), pendentes aparecem como skipped.
- [ ] **Step 3:** Verificação final da fase: `flutter analyze`, `flutter test`, `cargo test --lib --bins` → verde. handoff com dono = Claude.
