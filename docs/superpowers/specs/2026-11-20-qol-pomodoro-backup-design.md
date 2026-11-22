# Design: QoL — Modo Pomodoro + Exportar/Importar configurações

**Data:** 2026-11-20 · **Status:** decisões do Claude (usuário pediu para terminar sem rodada de perguntas)

## 1. Pomodoro (implementação: Claude)
- Ciclos configuráveis: foco (padrão 25 min), pausa (5 min), nº de ciclos (4). Fim após o último foco (sem pausa final).
- **Estado derivado do relógio:** guarda `pomodoro_started_utc` + parâmetros em `app_config`; fase/ciclo/tempo restante
  são função pura de `(início, agora, parâmetros)` — sobrevive a reinício, sem thread de timer. Usa `trusted_time`.
- **Bloqueio:** durante FOCO, toda regra fica bloqueada (mesma semântica do bloqueio de lazer: whitelist e dia inativo
  isentos); motivo de bloqueio `"pomodoro"`. Na PAUSA, liberação automática.
- **Parar:** permitido, exceto com Anti-Burla ativo (retorna erro traduzido).
- **UI:** card "Modo Foco (Pomodoro)" no Início: escolher durações, iniciar, contagem regressiva da fase, ciclo X/N, parar.
  Notificação ao trocar de fase. Tela de bloqueio mostra o motivo Pomodoro.
- Testes: função pura de fases (bordas: início, troca exata, fim, relógio para trás), bloqueio no foco/pausa, parar com Anti-Burla.

## 2. Exportar/Importar (implementação: Antigravity)
- **Exportar:** arquivo `~/Documents/chronos-backup-AAAAMMDD-HHMM.json` (sem dependência nova de seletor de arquivo).
  JSON `{format: "chronos-backup", version: 1, exported_at_utc, rules: [...], whitelist_groups: [...], config: {k: v}}`.
- **Conteúdo:** todas as `rules` e `whitelist_groups`; de `app_config`, **somente uma allowlist explícita** de chaves de
  preferência (aparência, idioma, filtros de foco/YouTube, textos do desafio, feriados personalizados, pílula, notificações).
  **Nunca:** `usage_intervals`, fichas de emergência, estado do Anti-Burla (`anti_cheat_*`), onboarding/dispositivo/
  pareamento, cofre, logs de burla, `app_bundle_dir`, caches.
- **Importar:** lista backups `chronos-backup-*.json` em `~/Documents` e `~/Downloads` + campo para caminho manual.
  Valida `format`/`version`; **recusado inteiro se o Anti-Burla estiver ativo**; mescla (upsert por ID, mantém o resto);
  chaves fora da allowlist no arquivo são ignoradas. Retorna resumo (regras/grupos/config importados).
- **UI:** card "Backup das configurações" nas Configurações (Exportar / Importar), seguindo o design system.
- Testes Rust: ida-e-volta export→import em banco temporário; arquivo com chave proibida não altera essa chave;
  versão desconhecida → erro; Anti-Burla ativo → recusa sem alterar nada.
