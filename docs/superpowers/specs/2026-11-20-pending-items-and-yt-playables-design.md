# Design: Pendências da v1.2.x + Bloqueio de YouTube Playables

**Data:** 2026-11-20  
**Status:** Proposto para aprovação  
**Escopo:** Fechar as pendências técnicas antes do commit/release da v1.2.x e adicionar a opção dedicada de bloqueio dos **YouTube Playables**.

## 1. Intenção e Escopo

1. Garantir cobertura automatizada da trava contra downgrade de extensão (`olderRelease`) e do comportamento de scroll/render da pílula desktop.
2. Corrigir a ausência de repetição de tecla ao segurar teclas nos campos de texto da pílula Wayland (`BackSpace` e caracteres UTF-8).
3. Atualizar as GitHub Actions do workflow de release para versões compatíveis com Node 24 (`v5`).
4. Adicionar o filtro **Bloquear Playables** (`yt_block_playables` / `ytBlockPlayables`) no YouTube com paridade total entre daemon/proxy, pílula desktop, app Flutter, traduções e extensões Chrome/Firefox.

**Fora de escopo:** itens do bloco 5 não solicitados (portal XDG para atalhos, botão "Instalar esta versão", Pomodoro/QoL, commit/push/tag).

---

## 2. Abordagens Consideradas (YouTube Playables)

- **Abordagem A (Escolhida) — Filtro dedicado `yt_block_playables` (`ytBlockPlayables`), padrão `true`:**
  Adiciona a flag em toda a pilha (`db.rs`, `api/simple.rs` + `frb_codegen`, `local_api.rs`, `proxy.rs`, `desktop_pill.rs`, `general_settings_view.dart`, `app_*.arb`, e ambas as extensões `chronos_extension/` e `chronos_extension_firefox/`). Mantém paridade entre app, popup, pílula, Anti-Burla e Firefox.
- **Abordagem B (Descartada) — Acoplar ao `ytBlockShorts` ou apenas CSS nas extensões:**
  Toca menos arquivos, mas mistura dois recursos distintos e remove controle independente do usuário no app e na pílula.

---

## 3. Decisões Técnicas

### 3.1 Bloqueio de YouTube Playables (`yt_block_playables`)
- **Padrão:** `true` (alinhado com `yt_block_shorts`, serializado com `#[serde(default = "default_true")]` para preservar retrocompatibilidade de bancos existentes).
- **Redirecionamento URL (Proxy + Extensões):**
  - `rust/src/proxy.rs` (`check_focus_redirect`) e `focus_filters_core.js` (`getRedirectTarget`): quando `ytBlockPlayables` estiver ativo e `host` for `youtube.com`/`youtu.be`, redirecionar `/playables` e `/playables/...` para `/` (`https://{host}/`).
- **Ocultação DOM/CSS (Extensões Chrome e Firefox):**
  - Em `focus_filters_core.js`, quando `filters.ytBlockPlayables` estiver ativo em `youtube.com` / `youtu.be`:
    - Ocultar entradas de menu/links: `ytd-guide-entry-renderer:has(a[href^="/playables"])`, `ytd-mini-guide-entry-renderer:has(a[href^="/playables"])`, `a[href^="/playables"]`.
    - Ocultar prateleiras e seções na Home/Busca/Feeds: `ytd-rich-section-renderer:has(a[href*="/playables"])`, `ytd-rich-shelf-renderer:has(a[href*="/playables"])`, `grid-shelf-view-model:has(a[href*="/playables"])`, `ytd-shelf-renderer:has(a[href*="/playables"])`.
    - Ocultar cards individuais de mini-games: `ytd-mini-game-card-view-model`, `yt-mini-game-card-view-model`, `ytd-rich-item-renderer:has(a[href*="/playables"])`, `ytd-video-renderer:has(a[href*="/playables"])`.
- **UI & Sync:**
  - `rust/src/api/simple.rs` (`FocusFiltersDto` + `frb_codegen`), `rust/src/local_api.rs` (`/api/focus-filters`), `rust/src/desktop_pill.rs` (seção `YOUTUBE` + `filter_flag` + `set_filter_flag` + tradução `t`), `lib/widgets/general_settings_view.dart` (switch em YouTube + incluir no toggle "todos"), `lib/l10n/app_{pt,en,zh,zh_Hant}.arb` (`flutter gen-l10n`), `chronos_extension/{background.js,focus_hud_panel.js,popup.html,popup.js}` e espelho idêntico em `chronos_extension_firefox/`.

### 3.2 Repetição de tecla na pílula (`rust/src/desktop_pill.rs`)
- Armazenar no `Pill` o estado da tecla repetível atual (`key_repeat: Option<KeyRepeat>` contendo `keysym`/`utf8`, `repeat_delay_ms`/`repeat_rate_hz` vindos de `KeyboardHandler::update_repeat_info` com fallback `450 ms` / `25 Hz` e `next_at: Instant`).
- Em `press_key`: aplicar a tecla imediatamente e, se for repetível (`BackSpace` ou texto UTF-8 com `focus.is_some()`), iniciar `key_repeat`. Não repetir `Return`/`Escape`/`Up`/`Down`.
- No loop principal (`run_session_with`): enquanto `key_repeat` estiver ativo e `Instant::now() >= next_at`, reaplicar a edição no input em foco, agendar `next_at += interval` e marcar `needs_update = true`. Ajustar timeout do `poll` para acordar no prazo da repetição quando ativa.
- Em `release_key` (se a `raw_code` bater) e `leave` (e ao perder `focus`): limpar `key_repeat`.

### 3.3 Cobertura de scroll na pílula (`rust/src/desktop_pill.rs`)
- Validar em teste unitário que rolar `Tab::Filtros` além de `content_h` mantém `scroll` limitado em `[0.0, max_scroll]`, produz hits clicáveis válidos e gera buffer RGBA não-vazio; e que múltiplos eventos de scroll com `frame_pending` ativo preservam `needs_update = true` até o próximo quadro.

### 3.4 Teste da trava de downgrade de extensão (`test/extension_and_proxy_reformation_test.dart`)
- Parametrizar ou usar `appVersionOverride` opcional em `ExtensionPackager.packageAll(...)` (default `appVersion`) para testar deterministicamente em `flutter test` que:
  1. Um build release mais antigo (`1.1.1`) diante de `.ext_build_meta.json` com `appVersion: "1.2.1"` e `lastDigest` válido **não** republica nem altera o pacote/versão da extensão.
  2. Um build `0.0.0-dev` continua empacotando normalmente mesmo se `meta.appVersion` for release.

### 3.5 Workflow de release (`.github/workflows/release.yml`)
- Atualizar `actions/checkout@v4` → `actions/checkout@v5` e `actions/setup-node@v4` → `actions/setup-node@v5` (Node 24 ready).

---

## 4. Verificação
- `cargo test --lib --bins` (em `rust/`)
- `flutter analyze` e `flutter test` (na raiz)
