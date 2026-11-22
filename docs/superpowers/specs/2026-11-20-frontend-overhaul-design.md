# Design: Overhaul do Front-end (padronização, 8 estilos, layout responsivo)

**Data:** 2026-11-20
**Status:** Proposto para aprovação
**Escopo:** App Flutter (`lib/`) e a pílula desktop (Rust, modos compacto e painel). As extensões de navegador ficam de fora.

## 1. Intenção

O front atual não tem padrão: 864 usos de `Colors.*`, 48 `Color(0x…)` soltos, 8 raios diferentes (4–20),
15 tamanhos de fonte e 217 `EdgeInsets` avulsos, além de overflows (botões e textos estourando).
O usuário quer **uniformizar** o app — botões, proporções, cores, fontes — e que ele funcione bem em
qualquer formato de janela: celular, tablet, 4:3, 16:9, ultrawide.

Já existe uma base parcial: `lib/theme/chronos_styles.dart` (4 estilos com tokens light/dark e
`toThemeData`) e `lib/widgets/style_showcase_view.dart` (vitrine). Mas só a vitrine lê os tokens;
as telas reais ignoram tudo e usam estilo fixo. Os 11 pacotes de fonte em `assets/fonts/` estão
registrados no `pubspec.yaml`, mas nenhum estilo os usa.

## 2. Objetivos, não-objetivos, anti-objetivos

**Objetivos**
1. Uma única fonte de verdade de estilo: cor, tipografia, raio, espaçamento, borda, sombra, altura de controle.
2. **8 estilos completos** (4 existentes revisados + 4 novos), cada um com light e dark, aplicados ao app inteiro.
3. Layout responsivo por largura de janela, sem nenhum overflow em nenhum tamanho suportado.
4. Testes automáticos que impedem regressão (estilo fixo e overflow).

**Não-objetivos**
- Editor de estilo pelo usuário (decisão do Claude; pode vir depois — tokens já são dados).
- Mudar funcionalidades, textos ou fluxos. É uma mudança visual/de layout.
- Popup/HUD das extensões de navegador.

**Anti-objetivos (falha mesmo que "funcione")**
- Estados de perigo/aviso (bloqueio, Anti-Burla, cota estourando) ficarem menos visíveis em algum estilo.
- Quebrar comportamentos deliberados dos diálogos do Anti-Burla (ex.: `anti_cheat_dialog.dart` desativa
  desfazer/colar de propósito). Migrar só o visual.
- Contraste ilegível: texto normal precisa de contraste ≥ 4.5:1 com o fundo em todos os 16 temas.

## 3. Abordagens

- **A — Tema Material + tokens próprios (ESCOLHIDA pelo usuário).** Cada estilo é um conjunto de tokens
  que gera um `ThemeData` completo (todos os component themes) + um `ThemeExtension`. Widgets padrão
  seguem o estilo sozinhos; poucos componentes próprios leem os tokens. Migração = remover estilo fixo.
- **B — Biblioteca própria completa (descartada).** Controle total da forma dos componentes, mas muito
  mais código e reescrita de todas as telas; mais risco para o objetivo, que é uniformizar.

## 4. Decisões técnicas

### 4.1 Tokens (`lib/theme/`)
Estender `ChronosStyleTokens` com:
- **Cores semânticas:** as atuais + `warning`, `onDanger`, `info`, `focusRing`. Proibido usar cor fora dos tokens.
- **Tipografia:** `fontBody`, `fontDisplay` (títulos), `fontMono` (números/tempos). Escala fixa mapeada no
  `TextTheme`: `displaySmall 32`, `headlineSmall 24`, `titleLarge 20`, `titleMedium 16`, `bodyLarge 14`,
  `bodyMedium 13`, `bodySmall 12`, `labelSmall 11`. Nenhum `fontSize` literal fora do tema.
- **Raio:** `radiusSm/Md/Lg` (controles / cards / diálogos), derivados de um raio base por estilo.
- **Espaçamento:** escala 4-pontos `space1..space8` = 4, 8, 12, 16, 20, 24, 32, 48, multiplicada por
  `density` do estilo (0.9–1.1).
- **Forma:** `borderWidth`, `shadow` (`none` | `soft` | `hardOffset`), `controlHeight` (40 desktop/48 compacto).
- Helper de acesso curto: `context.tokens`, `context.space(n)`, `context.text` (TextTheme).

`toThemeData` passa a configurar **todos** os component themes usados no app: filled/outlined/text/icon
buttons, input decoration, switch, checkbox, radio, slider, chip, card, dialog, bottom sheet, snackbar,
tooltip, list tile, navigation bar/rail, tab bar, segmented button, progress indicator, divider, popup menu.

### 4.2 Os 8 estilos (paletas finais ficam com o implementador, respeitando contraste)
| # | Estilo | Fontes (body / display / mono) | Estética |
|---|---|---|---|
| 1 | Minimalista (revisado) | Inter / Inter / GeistMono | neutro, borda hairline, sem sombra, raio 8 |
| 2 | Estilo iOS (revisado) | Manrope / Manrope / GeistMono | listas agrupadas, raio 16, azul sistema |
| 3 | Tecnológico (revisado) | Geist / JetBrainsMono / JetBrainsMono | painel de operações, raio 4, verde/ciano sobre grafite |
| 4 | Warm Studio (revisado) | Nunito / Sora / GeistMono | tons terrosos, papel quente, raio 12, sombra suave |
| 5 | **Brutalista** (novo) | SpaceGrotesk / SpaceGrotesk / JetBrainsMono | raio 0, borda 2px, sombra deslocada dura, amarelo/preto |
| 6 | **Lúdico** (novo) | Fredoka / Fredoka / GeistMono (Caveat só em destaques decorativos) | pastéis, raio 20, densidade folgada |
| 7 | **Aurora** (novo) | Geist / Sora / GeistMono | azul-noite profundo e violeta, superfícies em camadas, raio 12 |
| 8 | **Alto Contraste** (novo) | AtkinsonHyperlegible / AtkinsonHyperlegible / JetBrainsMono | contraste ≥ 7:1, borda 2px, foco bem visível, alvos maiores |

Todas as 11 famílias já registradas passam a ser usadas. Nomes e descrições dos estilos vão para o l10n
(pt, en, zh, zh_Hant).

### 4.3 Escolha do estilo pelo usuário
- A vitrine temporária sai da navegação principal e vira a seção **Aparência** em Configurações: grade com
  os 8 estilos (miniatura light/dark) + modo claro/escuro/sistema (já existe `themeModeNotifier`).
- O estilo escolhido persiste pelo mesmo mecanismo do modo de tema: hoje é `get_theme_mode`/`set_theme_mode`
  em `rust/src/api/simple.rs` → `db.rs` (chave em `app_config`). Criar `get_ui_style`/`set_ui_style` espelhando
  esse par (valor = nome do `ChronosStyleId`; desconhecido/vazio → padrão), rodar `flutter_rust_bridge_codegen`
  e carregar no `_loadTheme` de `main.dart`. `activeStyleOverride` deixa de ser "override" e vira o estilo ativo.
- **Padrão:** Minimalista (decisão do Claude: é o mais neutro e próximo do app atual).
- Trocar de estilo aplica na hora, sem reiniciar.

### 4.4 Layout responsivo
Faixas por **largura da janela** (não por dispositivo):
| Faixa | Largura | Navegação | Conteúdo | Diálogos |
|---|---|---|---|---|
| Compacta | < 600 | `NavigationBar` inferior | 1 coluna, margem `space4` | tela cheia |
| Média | 600–1024 | `NavigationRail` só ícones | 1–2 colunas | centralizados, largura máx. 560 |
| Expandida | > 1024 | barra lateral completa (a atual, tokenizada) | grade de até 3 colunas, largura máx. 1200 centralizada | centralizados |

Regras anti-overflow: textos em `Row` sempre em `Flexible/Expanded` com `overflow: ellipsis` ou quebra;
grupos de botões usam `Wrap` (ou `OverflowBar`); nada de largura/altura fixa em contêiner de texto;
telas roláveis; suportar escala de texto do sistema até 1.3×.

Helper: `ChronosBreakpoint.of(context)` e um `ChronosScaffold` que monta a navegação certa por faixa.

### 4.5 Testes que impedem regressão
1. **`test/style_lint_test.dart`:** varre `lib/` (exceto `lib/theme/`, `lib/src/rust/`, `lib/l10n/`) e
   falha se encontrar `Colors.` (exceto `Colors.transparent`), `Color(0x`, `fontSize:` literal,
   `BorderRadius.circular(<número>)`. Durante a migração, uma lista `pendingFiles` diz quais arquivos ainda
   não foram migrados; cada lote remove seus arquivos dela; no fim ela fica vazia.
2. **`test/responsive_overflow_test.dart`:** renderiza cada tela principal (Início, Regras, Analytics,
   Configurações, Onboarding, diálogo de adicionar bloqueio) nos tamanhos 360×780, 780×360, 768×1024,
   1024×768 (4:3), 1366×768 e 1920×1080 (16:9), 2560×1080 (ultrawide), nos 8 estilos × light/dark, e com
   escala de texto 1.0 e 1.3. Falha em qualquer exceção de overflow de layout.
   Os testes atuais **não** mockam o Rust, e as telas chamam FFI no `initState`. Usar o mock nativo do
   flutter_rust_bridge: `RustLib.initMock(api: FakeRustLibApi())`, com um fake em `test/support/` que estende
   o `RustLibApi` gerado e devolve dados de exemplo (sessão ativa, algumas regras/grupos, filtros) — o
   suficiente para cada tela renderizar seu estado "cheio", que é o que mais estoura. Métodos não usados
   podem lançar `UnimplementedError`.
3. **Contraste:** teste unitário que calcula o contraste texto/fundo, `onPrimary`/`primary` e
   `mutedText`/`cardBg` dos 16 temas (≥ 4.5:1; Alto Contraste ≥ 7:1).

## 5. Fases (cada uma é uma entrega revisável)
1. **Fundação:** tokens estendidos, 8 estilos, `toThemeData` completo, helpers, `ChronosScaffold`
   responsivo, seção Aparência, os 3 testes (lint com todos os arquivos em `pendingFiles`).
2. **Migração em lotes** (cada lote tira seus arquivos de `pendingFiles` e passa no teste de overflow):
   a) `main.dart` + `onboarding_screen.dart`; b) `general_settings_view.dart`;
   c) `rules_view.dart` + `add_block_dialog.dart`; d) demais widgets.
3. **Pílula desktop** (`rust/src/desktop_pill.rs`): a pílula compacta e o painel seguem o estilo e o modo
   claro/escuro ativos. Espelhar em Rust (`rust/src/pill_theme.rs`) a tabela de cores/raio/borda dos 8 estilos
   × light/dark; ler `ui_style` e o modo de tema do banco e reaplicar quando mudarem (sem reiniciar a pílula);
   carregar as fontes do estilo a partir de `assets/fonts/` do bundle, com fallback para a fonte atual. Teste:
   cores do Rust == tokens do Dart (o teste Dart lê um JSON exportado pelo Rust ou vice-versa) e render da
   pílula nos 8 estilos sem buffer vazio.
4. Fora deste documento: Pomodoro e Exportar/Importar terão specs próprias depois do overhaul.

## 6. Verificação (toda fase)
`flutter analyze` sem issues, `flutter test` verde (incluindo os 3 testes novos) e o app recarregado para
inspeção visual do usuário.

## 7. Deixado para o implementador
Valores exatos das paletas (respeitando §2 e o teste de contraste), miniaturas da seção Aparência,
mapeamento fino dos component themes e a forma exata dos helpers.
