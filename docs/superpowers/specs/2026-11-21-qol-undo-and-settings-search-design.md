# Design: QoL — Desfazer exclusão + Busca nas Configurações

**Data:** 2026-11-21 · **Status:** decisões do Claude (usuário pediu para escolher e implementar)

## 1. Desfazer exclusão (Antigravity)
- Ao excluir uma **regra** ou um **grupo da whitelist**, o SnackBar de confirmação ganha a ação **"Desfazer"** por 10 s.
- **Restaura tudo, inclusive o histórico:** hoje `engine::delete_rule` apaga também os `usage_intervals` da regra.
  Restaurar só a regra zeraria o consumo do dia (excluir+desfazer = burla da cota). Por isso, antes de apagar, guardar um
  snapshot (linha de `rules` + seus `usage_intervals`; para grupo, a linha de `whitelist_groups`) numa tabela nova
  `deleted_trash (kind, id, payload_json, deleted_at_utc)`; `restore_deleted(kind, id)` reinsere tudo numa transação.
- Janela: o restore só vale até 10 s depois da exclusão (`trusted_time`); depois disso, recusa. Entradas da lixeira com
  mais de 1 h são limpas na próxima exclusão.
- Anti-Burla: excluir regra já é recusado com Anti-Burla ativo (não muda). Restaurar é sempre permitido (só aperta).
  Se a regra foi recriada com o mesmo ID no meio tempo, o restore é recusado (não sobrescreve).
- API: `restore_deleted_rule(entity_id) -> ActionFeedback`, `restore_deleted_whitelist_group(group_id) -> ActionFeedback`.
- UI: `lib/widgets/rules_view.dart` — `SnackBarAction(label: tr.desfazer, ...)` nos dois fluxos de exclusão; após restaurar,
  recarregar a lista e chamar `widget.onRulesUpdated()`.
- Testes Rust: excluir→restaurar devolve regra **e** consumo (mesmo total de segundos); restore após 10 s falha;
  restore com ID recriado falha; grupo da whitelist ida e volta. Teste de widget: o SnackBar tem "Desfazer" e chama o restore.

## 2. Busca nas Configurações (Claude)
- Campo de busca no topo de `GeneralSettingsView`; filtra as seções pelo título e por palavras-chave (sem acento,
  minúsculas); campo vazio mostra tudo; sem resultado mostra `tr.configBuscarNenhum(q)`; botão limpar.
